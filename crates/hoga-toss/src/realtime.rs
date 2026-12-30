//! Realtime trades, order books and order events (`docs/spec/toss-realtime.md`).
//!
//! A test named `toss_rt_N` refers to requirement `TOSS-RT-N` of the spec.

mod connection;
mod wire;

use std::fmt;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use hoga_core::realtime::{Publisher, channel};
use hoga_core::{
    Error, ErrorKind, LiveMode, OrderBook, OrderUpdate, QuoteSource, Result, Symbol, Trade,
};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

pub use hoga_core::realtime::{Gap, Subscription, Update, WhenFull};

use self::connection::{Address, Command, Item, Refused, Sink, Status, Task, Timing};
use self::wire::{Kind, Topic};
use crate::account::AccountSeq;
use crate::client::Toss;
use crate::http::TokenSource;
use crate::quote::consolidated;
use crate::wire::korean_code;

/// The official address of the realtime connection (TOSS-RT-2).
const OFFICIAL_URL: &str = "wss://openapi-ws.tossinvest.com/ws/v1";

const DEFAULT_BUFFER: NonZeroUsize = NonZeroUsize::new(1024).unwrap();

/// What the realtime connection needs from the client that opens it.
pub(crate) struct Seed {
    pub(crate) connect_timeout: Duration,
    pub(crate) tokens: Arc<dyn TokenSource>,
}

/// Sets up the realtime connection. [`Toss::realtime`] creates it.
///
/// ```no_run
/// use std::num::NonZeroUsize;
///
/// use hoga_toss::{Toss, WhenFull};
///
/// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
/// let realtime = toss
///     .realtime()
///     .buffer(NonZeroUsize::MIN.saturating_add(255))
///     .when_full(WhenFull::DropOldest)
///     .connect()
///     .await?;
/// # Ok(())
/// # }
/// ```
#[must_use = "a builder does nothing until `connect` is called"]
pub struct RealtimeBuilder {
    seed: Arc<Seed>,
    url: Option<String>,
    buffer: NonZeroUsize,
    when_full: WhenFull,
    timing: Timing,
}

impl<M: LiveMode> Toss<M> {
    /// Starts setting up the realtime connection. It is available in both modes: listening
    /// to the order events of an account does not need the order permission.
    ///
    /// ```no_run
    /// use hoga_toss::{Symbol, Toss, Update};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let realtime = toss.realtime().connect().await?;
    /// let mut trades = realtime.trades(&[Symbol::kr("005930")?]).await?;
    /// while let Some(update) = trades.next().await {
    ///     match update? {
    ///         Update::Data(trade) => println!("{} x {}", trade.price, trade.quantity),
    ///         Update::Gap(gap) => println!("missed something: {gap:?}"),
    ///         _ => {}
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn realtime(&self) -> RealtimeBuilder {
        RealtimeBuilder {
            seed: self.realtime_seed(),
            url: None,
            buffer: DEFAULT_BUFFER,
            when_full: WhenFull::default(),
            timing: Timing::default(),
        }
    }
}

impl RealtimeBuilder {
    /// Uses another address than the official one. It must be a `wss` address; `ws` is
    /// accepted only for a loopback address, for tests.
    ///
    /// ```no_run
    /// # async fn example(toss: &hoga_toss::Toss) -> hoga_toss::Result<()> {
    /// let realtime = toss
    ///     .realtime()
    ///     .url("ws://127.0.0.1:8080/ws/v1")
    ///     .connect()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// Sets how many updates each subscription buffers. The default is 1024.
    ///
    /// ```no_run
    /// # use std::num::NonZeroUsize;
    /// # fn example(toss: &hoga_toss::Toss) {
    /// let builder = toss.realtime().buffer(NonZeroUsize::MIN.saturating_add(63));
    /// # }
    /// ```
    pub fn buffer(mut self, capacity: NonZeroUsize) -> Self {
        self.buffer = capacity;
        self
    }

    /// Sets what happens when the buffer of a subscription is full. The default is
    /// [`WhenFull::DropOldest`].
    ///
    /// With [`WhenFull::Wait`], a consumer that stops reading stops the reading of the
    /// socket, and Toss Securities closes a connection whose reader is blocked for two
    /// seconds.
    ///
    /// ```no_run
    /// # use hoga_toss::WhenFull;
    /// # fn example(toss: &hoga_toss::Toss) {
    /// let builder = toss.realtime().when_full(WhenFull::Wait);
    /// # }
    /// ```
    pub fn when_full(mut self, mode: WhenFull) -> Self {
        self.when_full = mode;
        self
    }

    #[cfg(test)]
    pub(crate) fn timing(mut self, timing: Timing) -> Self {
        self.timing = timing;
        self
    }

    #[cfg(test)]
    pub(crate) fn tokens(mut self, tokens: Arc<dyn TokenSource>) -> Self {
        self.seed = Arc::new(Seed {
            connect_timeout: self.seed.connect_timeout,
            tokens,
        });
        self
    }

    /// Opens the connection with the client's current access token. It subscribes to
    /// nothing yet.
    ///
    /// The connection is kept by a background task: it sends the keepalive, and when the
    /// connection is lost it reconnects and subscribes again, after which every
    /// subscription receives [`Gap::Reconnected`]. Toss Securities closes the connection
    /// when the access token it was opened with stops being valid, which includes the
    /// client replacing it with a new one about once a day; hoga then reconnects with the
    /// new token. When every [`Realtime`] and every subscription has been dropped, the
    /// connection is closed.
    ///
    /// ```no_run
    /// # async fn example(toss: &hoga_toss::Toss) -> hoga_toss::Result<()> {
    /// let realtime = toss.realtime().connect().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Configuration`]: the address is not a `wss` address, or the call is
    ///   made outside a tokio runtime.
    /// - [`ErrorKind::Auth`]: the server did not accept the token (after one more attempt
    ///   with a new one), or the address of this machine is not allowed.
    /// - [`ErrorKind::Transport`]: the connection could not be made.
    /// - Any reason a token could not be issued.
    pub async fn connect(self) -> Result<Realtime> {
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| {
            Error::new(
                ErrorKind::Configuration,
                "must be called from within a tokio runtime",
            )
        })?;
        let seed = self.seed;
        let address = address(self.url.as_deref().unwrap_or(OFFICIAL_URL))?;

        let tokens = seed.tokens.as_ref();
        let opened = match connection::open(&address, tokens, seed.connect_timeout).await {
            // The rejected token has been reported, so this takes a new one (TOSS-RT-5).
            Err(Refused::Unauthorized) => {
                connection::open(&address, tokens, seed.connect_timeout).await
            }
            opened => opened,
        };
        let (socket, authorization) = match opened {
            Ok(opened) => opened,
            Err(Refused::Unauthorized) => return Err(connection::unauthorized()),
            Err(Refused::Forbidden(error) | Refused::Failed(error)) => return Err(error),
        };

        let (commands, receiver) = mpsc::unbounded_channel();
        let status = Arc::new(Status::default());
        let scheme = if address.tls.is_some() { "wss" } else { "ws" };
        let shown = format!("{scheme}://{}:{}", address.host, address.port);
        let task = Task::new(
            address,
            seed.connect_timeout,
            self.timing,
            Arc::clone(&seed.tokens),
            Arc::clone(&status),
            authorization,
        );
        let task = runtime.spawn(task.run(socket, receiver)).abort_handle();
        tracing::info!(address = %shown, "the realtime connection is open");
        Ok(Realtime {
            shared: Arc::new(Shared {
                commands,
                task,
                status,
                next_id: AtomicU64::new(0),
                address: shown,
                buffer: self.buffer,
                when_full: self.when_full,
            }),
        })
    }
}

impl fmt::Debug for RealtimeBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealtimeBuilder")
            .field("url", &self.url.as_ref().map(|_| "<custom>"))
            .field("buffer", &self.buffer)
            .field("when_full", &self.when_full)
            .finish()
    }
}

/// Checks a realtime address and splits it into its parts (TOSS-RT-2).
fn address(text: &str) -> Result<Address> {
    let invalid = |reason: &'static str| {
        Error::new(
            ErrorKind::Configuration,
            format!("invalid realtime address: {reason}"),
        )
    };
    let url = url::Url::parse(text).map_err(|_| invalid("it is not a URL"))?;
    let loopback = match url.host() {
        Some(url::Host::Domain(domain)) => domain == "localhost",
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => return Err(invalid("it has no host")),
    };
    let tls = match url.scheme() {
        "wss" => Some(Arc::new(hoga_transport::http::tls_config()?)),
        "ws" if loopback => None,
        "ws" => {
            return Err(invalid(
                "ws is allowed only for loopback addresses; use a wss address",
            ));
        }
        _ => return Err(invalid("it must be a wss address")),
    };
    // The token goes in a header, never in the address (TOSS-RT-3).
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("it must not contain a user name or a password"));
    }
    let host = url.host_str().ok_or_else(|| invalid("it has no host"))?;
    Ok(Address {
        host: host.trim_matches(['[', ']']).to_owned(),
        port: url
            .port_or_known_default()
            .unwrap_or(if tls.is_some() { 443 } else { 80 }),
        url: url.as_str().to_owned(),
        tls,
    })
}

struct Shared {
    commands: mpsc::UnboundedSender<Command>,
    task: AbortHandle,
    status: Arc<Status>,
    next_id: AtomicU64,
    address: String,
    buffer: NonZeroUsize,
    when_full: WhenFull,
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The realtime connection of Toss Securities: trades and order books of Korean symbols on
/// the consolidated feed of KRX and NXT, and the order events of an account.
///
/// Clones share the connection. It is closed when every clone and every subscription has
/// been dropped; there is no function to call for that.
///
/// The server sends nothing when a subscription starts: the first update is the next trade
/// or the next change of the book. Ask [`Toss::quote`] or [`Toss::order_book`] for the
/// state at the start. A connection carries at most 100 items, an item being one symbol of
/// trades, one symbol of order books or one account of order events.
///
/// ```no_run
/// use hoga_toss::{Symbol, Toss, Update};
///
/// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
/// let realtime = toss.realtime().connect().await?;
/// let symbols = [Symbol::kr("005930")?, Symbol::kr("000660")?];
/// let mut books = realtime.order_books(&symbols).await?;
/// while let Some(update) = books.next().await {
///     if let Update::Data(book) = update? {
///         println!("{} best ask {:?}", book.symbol, book.asks.first());
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Realtime {
    shared: Arc<Shared>,
}

impl Realtime {
    /// Subscribes to the trades of the symbols on the consolidated feed.
    ///
    /// A [`Trade`] holds the time, the price and the quantity. Its `venue`, `side`,
    /// `change`, `change_rate`, `volume` and `turnover` are `None`: the server sends no
    /// running totals, and it may drop trades, so they cannot be summed.
    ///
    /// ```no_run
    /// # use hoga_toss::{Realtime, Symbol};
    /// # async fn example(realtime: &Realtime) -> hoga_toss::Result<()> {
    /// let mut trades = realtime.trades(&[Symbol::kr("005930")?]).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The same as [`trades_on`](Self::trades_on).
    pub async fn trades(&self, symbols: &[Symbol]) -> Result<Subscription<Trade>> {
        self.trades_on(symbols, QuoteSource::Consolidated).await
    }

    /// Subscribes to trades, naming the source. Only [`QuoteSource::Consolidated`] is
    /// supported.
    ///
    /// ```no_run
    /// # use hoga_toss::{QuoteSource, Realtime, Symbol};
    /// # async fn example(realtime: &Realtime) -> hoga_toss::Result<()> {
    /// let mut trades = realtime
    ///     .trades_on(&[Symbol::kr("005930")?], QuoteSource::Consolidated)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`]: the source is not the consolidated feed, or a symbol is
    ///   not on the Korean market. Nothing is sent.
    /// - [`ErrorKind::InvalidRequest`]: no symbol or a repeated symbol was given, the
    ///   connection would carry more than 100 items, or the server found a symbol to be of
    ///   another market.
    /// - [`ErrorKind::NotFound`]: the server has no such symbol. [`Error::broker`] holds its
    ///   code.
    /// - [`ErrorKind::Transport`]: the connection is down or was lost before the server
    ///   answered. hoga is reconnecting; subscribe again later.
    /// - The error that ended the connection for good, if it has ended.
    pub async fn trades_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource>,
    ) -> Result<Subscription<Trade>> {
        consolidated(source.into())?;
        let items = items(Kind::Trades, symbols)?;
        self.register(items, |queue| Sink::Trades(Arc::new(queue)))
            .await
    }

    /// Subscribes to the order books of the symbols on the consolidated feed. Each update is
    /// a whole book, not a change.
    ///
    /// ```no_run
    /// # use hoga_toss::{Realtime, Symbol};
    /// # async fn example(realtime: &Realtime) -> hoga_toss::Result<()> {
    /// let mut books = realtime.order_books(&[Symbol::kr("005930")?]).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The same as [`trades_on`](Self::trades_on).
    pub async fn order_books(&self, symbols: &[Symbol]) -> Result<Subscription<OrderBook>> {
        self.order_books_on(symbols, QuoteSource::Consolidated)
            .await
    }

    /// Subscribes to order books, naming the source. Only [`QuoteSource::Consolidated`] is
    /// supported.
    ///
    /// ```no_run
    /// # use hoga_toss::{QuoteSource, Realtime, Symbol};
    /// # async fn example(realtime: &Realtime) -> hoga_toss::Result<()> {
    /// let mut books = realtime
    ///     .order_books_on(&[Symbol::kr("005930")?], QuoteSource::Consolidated)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The same as [`trades_on`](Self::trades_on).
    pub async fn order_books_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource>,
    ) -> Result<Subscription<OrderBook>> {
        consolidated(source.into())?;
        let items = items(Kind::OrderBooks, symbols)?;
        self.register(items, |queue| Sink::OrderBooks(Arc::new(queue)))
            .await
    }

    /// The order events of one account. Nothing is sent until
    /// [`TossOrders::order_updates`] is called.
    ///
    /// ```no_run
    /// # use hoga_toss::{AccountSeq, Realtime};
    /// # async fn example(realtime: &Realtime) -> hoga_toss::Result<()> {
    /// let orders = realtime.orders(AccountSeq::new(1)?);
    /// let mut updates = orders.order_updates().await?;
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn orders(&self, account: AccountSeq) -> TossOrders {
        TossOrders {
            realtime: self.clone(),
            account,
        }
    }

    async fn register<T>(
        &self,
        items: Vec<Item>,
        sink: impl FnOnce(Publisher<T>) -> Sink,
    ) -> Result<Subscription<T>> {
        let shared = &self.shared;
        let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
        let (publisher, subscription) = channel(shared.buffer, shared.when_full);
        // From here on, dropping this value (including when this future is dropped) takes
        // the subscription back (TOSS-RT-19, 20). If the task is gone there is nothing to
        // remove.
        let subscription = subscription.on_drop({
            let shared = Arc::clone(shared);
            move || {
                let _ = shared.commands.send(Command::Unsubscribe { id });
            }
        });
        let (reply, answer) = oneshot::channel();
        let command = Command::Subscribe {
            id,
            items,
            sink: sink(publisher),
            reply,
        };
        if shared.commands.send(command).is_err() {
            return Err(self.ended());
        }
        match answer.await {
            Ok(Ok(())) => Ok(subscription),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(self.ended()),
        }
    }

    fn ended(&self) -> Error {
        self.shared
            .status
            .fatal
            .get()
            .cloned()
            .unwrap_or_else(|| Error::new(ErrorKind::Other, "the realtime connection has ended"))
    }
}

/// The items of a market data subscription (TOSS-RT-10).
fn items(kind: Kind, symbols: &[Symbol]) -> Result<Vec<Item>> {
    let mut items: Vec<Item> = Vec::with_capacity(symbols.len());
    for symbol in symbols {
        let code = korean_code(symbol)?;
        if items.iter().any(|item| item.symbol == Some(*symbol)) {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "a subscription names each symbol once",
            ));
        }
        items.push(Item {
            topic: Topic {
                kind,
                code: code.to_owned(),
            },
            symbol: Some(*symbol),
        });
    }
    if items.is_empty() {
        return Err(Error::new(
            ErrorKind::InvalidRequest,
            "a subscription needs at least one symbol",
        ));
    }
    Ok(items)
}

impl fmt::Debug for Realtime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let status = &self.shared.status;
        f.debug_struct("Realtime")
            .field("address", &self.shared.address)
            .field("items", &status.subscribed.load(Ordering::Relaxed))
            .field("skipped_frames", &status.skipped.load(Ordering::Relaxed))
            .field("when_full", &self.shared.when_full)
            .finish()
    }
}

/// The order events of one account on a realtime connection. [`Realtime::orders`] creates
/// it.
///
/// An event of Toss Securities is the order as it stands, not a fill. hoga works a fill out
/// as the difference between two events of the same order, so
/// [`OrderEvent::Filled`](hoga_core::OrderEvent::Filled) holds the quantity filled since
/// the event before and its price, and [`OrderUpdate::filled_quantity`] the total. The
/// events are the account's: orders placed through the Toss Securities app are reported
/// too.
///
/// Events of the time a connection was down are not sent again. After
/// [`Gap::Reconnected`], read the orders with
/// [`TossAccount::orders`](crate::TossAccount::orders); the first fill reported for an
/// order after that gap counts from zero.
///
/// ```no_run
/// use hoga_toss::{AccountSeq, OrderEvent, Toss, Update};
///
/// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
/// let realtime = toss.realtime().connect().await?;
/// let mut updates = realtime.orders(AccountSeq::new(1)?).order_updates().await?;
/// while let Some(update) = updates.next().await {
///     match update? {
///         Update::Data(update) => {
///             if let OrderEvent::Filled { quantity, price } = update.event {
///                 println!("{} filled {quantity} at {price}", update.symbol);
///             }
///         }
///         Update::Gap(_) => println!("read the orders again"),
///         _ => {}
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct TossOrders {
    realtime: Realtime,
    account: AccountSeq,
}

impl TossOrders {
    /// Subscribes to the order events of the account.
    ///
    /// [`OrderUpdate::time`], `account`, `branch` and `original` are `None`: an event has
    /// no time of its own and does not name the order it replaced.
    ///
    /// ```no_run
    /// # use hoga_toss::TossOrders;
    /// # async fn example(orders: &TossOrders) -> hoga_toss::Result<()> {
    /// let mut updates = orders.order_updates().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::NotFound`]: the sequence is not an account of this client that can be
    ///   subscribed to. [`Error::broker`] holds the server's code.
    /// - [`ErrorKind::InvalidRequest`]: the connection would carry more than 100 items.
    /// - [`ErrorKind::Transport`]: the connection is down or was lost before the server
    ///   answered.
    /// - The error that ended the connection for good, if it has ended.
    pub async fn order_updates(&self) -> Result<Subscription<OrderUpdate>> {
        let item = Item {
            topic: Topic {
                kind: Kind::Orders,
                code: self.account.get().to_string(),
            },
            symbol: None,
        };
        self.realtime
            .register(vec![item], |queue| Sink::Orders(Arc::new(queue)))
            .await
    }
}

impl fmt::Debug for TossOrders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The account sequence is not shown (TOSS-RT-7).
        f.debug_struct("TossOrders")
            .field("realtime", &self.realtime)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
