//! Realtime trades, order books and order updates (the `kiwoom-realtime` spec).

mod connection;
mod queue;
mod wire;

use std::fmt;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::task::{Context, Poll};
use std::time::Duration;

use futures_core::Stream;
use hoga_core::broker::{Registered, SharedKey, SharedRegistry};
use hoga_core::jiff::Timestamp;
use hoga_core::{
    Amount, Error, ErrorKind, Mode, Percent, Price, PriceChange, Quantity, QuoteSource, Result,
    Symbol, TokenKey, Venue,
};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

use self::connection::{Address, Command, Item, LoginFailure, Sink, Status, Task, Timing};
use self::queue::Queue;
use crate::client::Kiwoom;
use crate::environment::Site;
use crate::http::TokenSource;
use crate::order::{OrderKind, Side};
use crate::order_book::OrderBook;
use crate::quote::wire_code;
use hoga_transport::tokens::Clock;

/// The default number of items a subscription buffers (KIWOOM-RT-30).
const DEFAULT_BUFFER: NonZeroUsize = NonZeroUsize::new(1024).unwrap();

/// The realtime connections alive in this process, by app key and address (KIWOOM-RT-6).
static CONNECTIONS: LazyLock<SharedRegistry<()>> = LazyLock::new(SharedRegistry::new);

/// What a client hands to the realtime connection.
pub(crate) struct Seed {
    pub(crate) connect_timeout: Duration,
    /// Where the access token of the login comes from: the client's own tokens.
    pub(crate) tokens: Arc<dyn TokenSource>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) site: Site,
    pub(crate) token_key: TokenKey,
}

/// What a subscription does with an entry that arrives while its buffer is full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum WhenFull {
    /// Drop the oldest buffered entry and tell the consumer with [`Gap::Dropped`]. The other
    /// subscriptions and the connection are not affected.
    #[default]
    DropOldest,
    /// Wait for the consumer. Nothing is dropped, but the connection is shared: while it waits,
    /// no other subscription receives anything and the keepalive is not answered, so the broker
    /// closes the connection after a while.
    Wait,
}

/// Sets up the realtime connection. Create one with [`Kiwoom::realtime`].
///
/// The realtime connection of Kiwoom Securities is a WebSocket over TLS, checked like the REST
/// connection, so nothing has to be allowed before [`connect`](RealtimeBuilder::connect).
#[must_use = "a builder does nothing until `connect` is called"]
pub struct RealtimeBuilder {
    seed: Arc<Seed>,
    url: Option<String>,
    buffer: NonZeroUsize,
    when_full: WhenFull,
    timing: Timing,
}

impl<M: Mode> Kiwoom<M> {
    /// Starts setting up the realtime connection. Nothing is sent until
    /// [`connect`](RealtimeBuilder::connect).
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, Symbol, Update};
    ///
    /// # async fn example() -> hoga_kiwoom::Result<()> {
    /// let kiwoom = Kiwoom::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    /// let realtime = kiwoom.realtime().connect().await?;
    ///
    /// let mut trades = realtime.trades(&[Symbol::kr("005930")?]).await?;
    /// while let Some(update) = trades.next().await {
    ///     match update? {
    ///         Update::Data(trade) => println!("{} x {}", trade.price, trade.quantity),
    ///         Update::Gap(gap) => println!("entries may be missing: {gap:?}"),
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
    /// Replaces the address of the realtime connection. The default follows the client's mode.
    /// It must be a `wss://` URL; `ws://` is accepted only for a loopback address.
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// Sets how many entries each subscription buffers. The default is 1024.
    pub fn buffer(mut self, capacity: NonZeroUsize) -> Self {
        self.buffer = capacity;
        self
    }

    /// Chooses what happens to an entry that arrives while a subscription's buffer is full.
    /// The default is [`WhenFull::DropOldest`].
    pub fn when_full(mut self, mode: WhenFull) -> Self {
        self.when_full = mode;
        self
    }

    /// Shortens the waits of the connection.
    #[cfg(test)]
    pub(crate) fn timing(mut self, timing: Timing) -> Self {
        self.timing = timing;
        self
    }

    /// Takes the access token from another source than the client.
    #[cfg(test)]
    pub(crate) fn tokens(mut self, tokens: Arc<dyn TokenSource>) -> Self {
        self.seed = Arc::new(Seed {
            connect_timeout: self.seed.connect_timeout,
            tokens,
            clock: Arc::clone(&self.seed.clock),
            site: self.seed.site,
            token_key: self.seed.token_key.clone(),
        });
        self
    }

    /// Opens the connection and logs in with the client's access token. No subscription is
    /// sent yet.
    ///
    /// Kiwoom allows one realtime connection per app key: when another program, or another
    /// process of this one, logs in with the same key, Kiwoom closes the older connection.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Configuration`] if the address is not a `wss://` URL (or a loopback
    ///   `ws://` one), if it belongs to the other environment, if this process already has a
    ///   realtime connection for the same app key and address (share that one by cloning it),
    ///   or if this is called outside a tokio runtime
    /// - [`ErrorKind::Auth`] if the credentials are rejected, or the access token is rejected
    ///   at the login twice in a row
    /// - [`ErrorKind::Transport`] if the connection failed or the login was not answered within
    ///   10 seconds
    /// - [`ErrorKind::Other`] if Kiwoom refuses the login for another reason
    pub async fn connect(self) -> Result<Realtime> {
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| {
            Error::new(
                ErrorKind::Configuration,
                "must be called from within a tokio runtime",
            )
        })?;
        let seed = self.seed;
        let address = match &self.url {
            Some(url) => address(url, seed.site)?,
            None => address(seed.site.realtime_url(), seed.site)?,
        };

        let name = SharedKey::new(&seed.token_key, &address.url);
        let mut created = false;
        let slot = CONNECTIONS.get_or_insert_with(&name, || created = true);
        if !created {
            return Err(Error::new(
                ErrorKind::Configuration,
                "this process already has a realtime connection for this app key; clone it instead of connecting again",
            ));
        }

        let tokens = seed.tokens.as_ref();
        let mut socket = connection::open(&address, seed.connect_timeout).await?;
        match connection::login(&mut socket, tokens, self.timing.answer).await {
            Ok(()) => {}
            Err(LoginFailure::Failed(error)) => return Err(error),
            // The rejected token has been reported, so this takes a new one (KIWOOM-RT-4).
            Err(LoginFailure::TokenRejected) => {
                socket = connection::open(&address, seed.connect_timeout).await?;
                match connection::login(&mut socket, tokens, self.timing.answer).await {
                    Ok(()) => {}
                    Err(LoginFailure::Failed(error)) => return Err(error),
                    Err(LoginFailure::TokenRejected) => {
                        return Err(Error::new(
                            ErrorKind::Auth,
                            "the broker rejected the access token at the realtime login, twice in a row",
                        ));
                    }
                }
            }
        }

        let (commands, receiver) = mpsc::unbounded_channel();
        let status = Arc::new(Status::default());
        let scheme = if address.tls.is_some() { "wss" } else { "ws" };
        let shown = format!("{scheme}://{}:{}", address.host, address.port);
        let task = Task::new(
            address,
            seed.connect_timeout,
            self.timing,
            Arc::clone(&seed.tokens),
            Arc::clone(&seed.clock),
            receiver,
            Arc::clone(&status),
        );
        let task = runtime.spawn(task.run(socket)).abort_handle();
        tracing::info!(address = %shown, "the realtime connection is open");
        Ok(Realtime {
            shared: Arc::new(Shared {
                commands,
                task,
                status,
                next_id: AtomicU64::new(0),
                address: shown,
                buffer: self.buffer.get(),
                when_full: self.when_full,
                _slot: slot,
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

/// Splits a WebSocket URL into the parts needed to connect (KIWOOM-RT-3). The error does not
/// repeat the address, which could hold a secret.
fn address(text: &str, site: Site) -> Result<Address> {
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
        "wss" => Some(Arc::new(crate::http::tls_config()?)),
        "ws" if loopback => None,
        "ws" => {
            return Err(invalid(
                "ws is allowed only for loopback addresses; use a wss address",
            ));
        }
        _ => return Err(invalid("it must be a wss address")),
    };
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("it must not contain a user name or a password"));
    }
    let host = url.host_str().ok_or_else(|| invalid("it has no host"))?;
    // Keep the login from going to the server of the other environment (KIWOOM-RT-3).
    if host == site.other().realtime_host() {
        return Err(invalid(
            "it is the official address of an environment other than the mode's",
        ));
    }
    Ok(Address {
        host: host.trim_matches(['[', ']']).to_owned(),
        port: url
            .port_or_known_default()
            .unwrap_or(if tls.is_some() { 443 } else { 80 }),
        url: url.as_str().to_owned(),
        tls,
    })
}

/// What the handles of one connection share. When the last handle is dropped, the task that
/// owns the connection is stopped (KIWOOM-RT-8).
struct Shared {
    commands: mpsc::UnboundedSender<Command>,
    task: AbortHandle,
    status: Arc<Status>,
    next_id: AtomicU64,
    address: String,
    buffer: usize,
    when_full: WhenFull,
    /// Keeps this process from opening a second connection for the same key (KIWOOM-RT-6).
    _slot: Arc<Registered<()>>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// An open realtime connection. Create one with [`Kiwoom::realtime`].
///
/// Clones share the connection. It closes when every clone and every [`Subscription`] made from
/// it has been dropped; there is nothing to call. If the connection is lost, hoga reconnects,
/// logs in and registers again, and each subscription receives [`Gap::Reconnected`].
///
/// One connection carries at most 200 items, counted per symbol and quote source, and Kiwoom
/// allows one connection per app key.
#[derive(Clone)]
pub struct Realtime {
    shared: Arc<Shared>,
}

impl Realtime {
    /// Subscribes to the trades of the given symbols on KRX.
    ///
    /// # Errors
    ///
    /// See [`trades_on`](Self::trades_on).
    pub async fn trades(&self, symbols: &[Symbol]) -> Result<Subscription<Trade>> {
        self.trades_on(symbols, Venue::Krx).await
    }

    /// Subscribes to the trades of the given symbols from the chosen quote source.
    ///
    /// The subscription yields one item per trade. A consolidated subscription yields the
    /// trades of every venue, each naming its own in [`Trade::venue`]. Kiwoom accepts a symbol
    /// that does not exist and simply sends nothing for it.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`] if `symbols` is empty, if a subscription of this
    ///   connection already covers one of the symbols, or if the connection would carry more
    ///   than 200 items
    /// - [`ErrorKind::Unsupported`] if a symbol is not on the Korean market or the quote source
    ///   is not known to this version
    /// - [`ErrorKind::Transport`] if the connection is down or does not answer within 10 seconds
    /// - [`ErrorKind::Configuration`] if another connection logged in with this app key
    /// - [`ErrorKind::RateLimited`] if Kiwoom refuses the registration for too many requests in
    ///   one second
    /// - [`ErrorKind::Other`] if Kiwoom refuses the registration for another reason
    pub async fn trades_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource>,
    ) -> Result<Subscription<Trade>> {
        let source = source.into();
        self.subscribe(symbols, source, |queue| Sink::Trades(queue, source))
            .await
    }

    /// Subscribes to the order books of the given symbols on KRX.
    ///
    /// # Errors
    ///
    /// See [`trades_on`](Self::trades_on).
    pub async fn order_books(&self, symbols: &[Symbol]) -> Result<Subscription<OrderBook>> {
        self.order_books_on(symbols, Venue::Krx).await
    }

    /// Subscribes to the order books of the given symbols from the chosen quote source.
    ///
    /// The subscription yields the whole order book, 10 levels a side, every time it changes.
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, QuoteSource, Symbol, Update};
    ///
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let realtime = kiwoom.realtime().connect().await?;
    /// let mut books = realtime
    ///     .order_books_on(&[Symbol::kr("005930")?], QuoteSource::Consolidated)
    ///     .await?;
    /// if let Some(Ok(Update::Data(book))) = books.next().await {
    ///     println!("{} asks, {} bids", book.asks.len(), book.bids.len());
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// See [`trades_on`](Self::trades_on).
    pub async fn order_books_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource>,
    ) -> Result<Subscription<OrderBook>> {
        let source = source.into();
        self.subscribe(symbols, source, |queue| Sink::OrderBooks(queue, source))
            .await
    }

    /// Subscribes to the order updates of the account the key belongs to: the acceptance,
    /// confirmation, fill and rejection of its orders, whatever program placed them.
    ///
    /// Kiwoom sends an update for each step. An amend or a cancel is first
    /// [`Accepted`](OrderEvent::Accepted), then [`Confirmed`](OrderEvent::Confirmed), and then
    /// the order it targeted arrives once more with an
    /// [`open_quantity`](OrderUpdate::open_quantity) of 0.
    ///
    /// The update of an order can arrive before [`Kiwoom::place`] returns its number. Updates
    /// sent while the connection was down are lost: after [`Gap::Reconnected`] or
    /// [`Gap::Unreadable`], check the state of open orders with [`Kiwoom::orders`].
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, OrderEvent, Update};
    ///
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let realtime = kiwoom.realtime().connect().await?;
    /// let mut updates = realtime.order_updates().await?;
    /// while let Some(update) = updates.next().await {
    ///     match update? {
    ///         Update::Data(update) => match update.event {
    ///             OrderEvent::Filled { quantity, price } => println!(
    ///                 "{} filled {quantity} at {price}, {} open",
    ///                 update.order_number, update.open_quantity
    ///             ),
    ///             _ => println!("{} {:?}", update.order_number, update.event),
    ///         },
    ///         Update::Gap(gap) => println!("updates may be missing: {gap:?}"),
    ///         _ => {}
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`] if this connection already has a subscription to order
    ///   updates
    /// - Otherwise as for [`trades_on`](Self::trades_on). Order updates take none of the 200
    ///   places of the connection
    pub async fn order_updates(&self) -> Result<Subscription<OrderUpdate>> {
        self.register(vec![Item::ACCOUNT], Sink::OrderUpdates).await
    }

    async fn subscribe<T>(
        &self,
        symbols: &[Symbol],
        source: QuoteSource,
        sink: impl FnOnce(Arc<Queue<T>>) -> Sink,
    ) -> Result<Subscription<T>> {
        let mut items: Vec<Item> = Vec::with_capacity(symbols.len());
        for symbol in symbols {
            // The same check as the REST queries: the Korean market and a known source.
            let code = wire_code(*symbol, source)?;
            if !items.iter().any(|item| item.symbol == Some(*symbol)) {
                items.push(Item {
                    symbol: Some(*symbol),
                    code,
                });
            }
        }
        if items.is_empty() {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "a subscription needs at least one symbol",
            ));
        }
        self.register(items, sink).await
    }

    async fn register<T>(
        &self,
        items: Vec<Item>,
        sink: impl FnOnce(Arc<Queue<T>>) -> Sink,
    ) -> Result<Subscription<T>> {
        let shared = &self.shared;
        let queue = Arc::new(Queue::new(shared.buffer, shared.when_full));
        // From here on, dropping this value (including when this future is dropped) takes the
        // subscription back (KIWOOM-RT-15).
        let subscription = Subscription {
            id: shared.next_id.fetch_add(1, Ordering::Relaxed),
            queue: Arc::clone(&queue),
            shared: Arc::clone(shared),
        };
        let (reply, answer) = oneshot::channel();
        let command = Command::Subscribe {
            id: subscription.id,
            items,
            sink: sink(queue),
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

    /// The error for a connection that has ended for good (KIWOOM-RT-45).
    fn ended(&self) -> Error {
        self.shared
            .status
            .fatal
            .get()
            .cloned()
            .unwrap_or_else(|| Error::new(ErrorKind::Other, "the realtime connection has ended"))
    }
}

impl fmt::Debug for Realtime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Realtime")
            .field("address", &self.shared.address)
            .field(
                "items",
                &self.shared.status.subscribed.load(Ordering::Relaxed),
            )
            .field("when_full", &self.shared.when_full)
            .finish()
    }
}

/// The entries of one subscription, as a stream.
///
/// Each item is an entry ([`Update::Data`]) or a note that entries may be missing
/// ([`Update::Gap`]). An `Err` item means the subscription has ended, and `None` follows it.
/// Dropping the subscription unsubscribes.
///
/// It implements [`Stream`]; [`next`](Self::next) gives the same items without a stream
/// extension trait.
#[must_use = "dropping a subscription unsubscribes"]
pub struct Subscription<T> {
    id: u64,
    queue: Arc<Queue<T>>,
    shared: Arc<Shared>,
}

impl<T> Subscription<T> {
    /// Waits for the next item. Returns `None` once the subscription has ended.
    pub async fn next(&mut self) -> Option<Result<Update<T>>> {
        std::future::poll_fn(|context| self.queue.poll_next(context)).await
    }
}

impl<T> Stream for Subscription<T> {
    type Item = Result<Update<T>>;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.queue.poll_next(context)
    }
}

impl<T> Drop for Subscription<T> {
    fn drop(&mut self) {
        // Release a connection that is waiting for room in this buffer (KIWOOM-RT-36), then
        // have the subscription removed (KIWOOM-RT-19). If the task is gone there is nothing to
        // remove.
        self.queue.abandon();
        let _ = self
            .shared
            .commands
            .send(Command::Unsubscribe { id: self.id });
    }
}

impl<T> fmt::Debug for Subscription<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subscription")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// One item of a [`Subscription`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Update<T> {
    /// An entry.
    Data(T),
    /// Entries may be missing between the items before and after this one.
    Gap(Gap),
}

/// Why entries may be missing from a [`Subscription`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Gap {
    /// The connection was lost and has been restored. What the broker sent in between is lost;
    /// hoga does not fetch it. A consumer that keeps state should query the current values.
    Reconnected,
    /// The consumer was too slow and the buffer was full, so this many of the oldest entries
    /// were dropped ([`WhenFull::DropOldest`]).
    Dropped {
        /// The number of entries dropped.
        count: u64,
    },
    /// This many entries arrived in a shape hoga could not read.
    Unreadable {
        /// The number of entries that could not be read.
        count: u64,
    },
}

/// One trade, as it happened.
///
/// The values are what Kiwoom Securities sent, with the direction prefix of the price dropped
/// and the sign of the quantity turned into [`side`](Self::side). `time` has the date on which
/// hoga received the trade: Kiwoom sends only the time of day.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Trade {
    /// The symbol.
    pub symbol: Symbol,
    /// The quote source of the subscription: one venue, or consolidated.
    pub source: QuoteSource,
    /// The venue on which this trade happened. For a consolidated subscription it differs
    /// from trade to trade.
    pub venue: Venue,
    /// When the trade happened, to the second.
    pub time: Timestamp,
    /// The price of the trade.
    pub price: Price,
    /// The quantity of the trade.
    pub quantity: Quantity,
    /// The side that took the trade: [`Side::Buy`] when a buyer met a waiting sell order,
    /// [`Side::Sell`] when a seller met a waiting buy order. `None` when Kiwoom sent the
    /// quantity without a sign.
    pub side: Option<Side>,
    /// Change from the previous close. Negative when the price fell.
    pub change: PriceChange,
    /// Change rate. `3.91` means 3.91%.
    pub change_rate: Percent,
    /// Cumulative volume of the day, including this trade. For a consolidated subscription it
    /// is the sum over the venues.
    pub volume: Quantity,
    /// Cumulative turnover of the day. Kiwoom reports it in millions of won, so the last six
    /// digits are always zero.
    pub turnover: Amount,
}

/// A realtime notice about one of the account's own orders.
///
/// The values are what Kiwoom Securities sent, except `time`, whose date hoga adds.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct OrderUpdate {
    /// The order number, padded with leading zeros as the broker wrote it. An amend and a
    /// cancel have a number of their own.
    pub order_number: String,
    /// The number of the order that an amend or a cancel targets.
    pub original: Option<String>,
    /// Whether this is about a new order, an amend or a cancel.
    pub kind: OrderKind,
    /// The symbol.
    pub symbol: Symbol,
    /// Buy or sell.
    pub side: Side,
    /// The quantity of the order.
    pub order_quantity: Quantity,
    /// The quantity still unfilled. 0 means nothing is left of the order: it was filled, or
    /// an amend or a cancel took what remained.
    pub open_quantity: Quantity,
    /// The time Kiwoom gives, to the second. When an order is sent again because an amend or a
    /// cancel took it, this is still the time of the order itself. Kiwoom sends the time of
    /// day only; the date is the one on which the update arrived, in Korean time.
    pub time: Timestamp,
    /// What happened.
    pub event: OrderEvent,
}

/// What an [`OrderUpdate`] reports.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum OrderEvent {
    /// The order, amend or cancel was accepted. This is not a fill, and an amend or a cancel
    /// has not taken effect yet.
    ///
    /// Kiwoom repeats this for an order that an amend or a cancel has just taken. The
    /// [`open_quantity`](OrderUpdate::open_quantity) is then 0.
    Accepted {
        /// The quantity of the order.
        quantity: Quantity,
        /// The price of a limit order or of an amend. `None` for a market order and for a
        /// cancel.
        price: Option<Price>,
    },
    /// The amend or cancel took effect.
    ///
    /// Kiwoom repeats this for an amend that a later amend or cancel has taken. The
    /// [`open_quantity`](OrderUpdate::open_quantity) is then 0.
    Confirmed {
        /// The quantity of the amend or cancel.
        quantity: Quantity,
        /// The new price of an amend. `None` for a cancel.
        price: Option<Price>,
    },
    /// Part or all of the order was filled. One order can be filled in several steps, each
    /// with an update of its own.
    Filled {
        /// The quantity of this fill.
        quantity: Quantity,
        /// The price of this fill.
        price: Price,
    },
    /// The order, amend or cancel was rejected.
    Rejected,
}

#[cfg(test)]
mod tests;
