//! Realtime trades and order books (the `kis-realtime` spec).

mod approval;
mod connection;
mod queue;
mod wire;

use std::fmt;
use std::marker::PhantomData;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::task::{Context, Poll};

use futures_core::Stream;
use hoga_core::broker::{Registered, SharedKey, SharedRegistry};
use hoga_core::jiff::Timestamp;
use hoga_core::{
    AccountId, Amount, Error, ErrorKind, Mode, Percent, Price, PriceChange, Quantity, QuoteSource,
    Result, Secret, Symbol, TokenKey, Venue,
};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

use self::approval::Approver;
use self::connection::{Address, Command, Key, Sink, Status, Task, Timing};
use self::queue::Queue;
use crate::client::Kis;
use crate::credentials::Keys;
use crate::environment::Site;
use crate::http::{HttpConfig, Limiter};
use crate::order::{OrderKind, Side};
use crate::order_book::OrderBook;
use crate::quote::division;

/// The default number of items a subscription buffers (KIS-RT-30).
const DEFAULT_BUFFER: NonZeroUsize = NonZeroUsize::new(1024).unwrap();

/// The realtime connections alive in this process, by app key and address (KIS-RT-6).
static CONNECTIONS: LazyLock<SharedRegistry<()>> = LazyLock::new(SharedRegistry::new);

/// What a client hands to the realtime connection.
pub(crate) struct Seed {
    pub(crate) config: HttpConfig,
    pub(crate) keys: Keys,
    pub(crate) site: Site,
    pub(crate) token_key: TokenKey,
    /// The rate limiter handle that waits for its turn, as token issuance uses.
    pub(crate) limiter: Arc<dyn Limiter>,
}

/// The state of a [`RealtimeBuilder`] on which an unencrypted connection has not been allowed.
#[derive(Debug, Clone, Copy)]
pub struct NoPlaintext;

/// The state of a [`RealtimeBuilder`] on which an unencrypted connection has been allowed.
#[derive(Debug, Clone, Copy)]
pub struct PlaintextAllowed;

/// What a subscription does with a record that arrives while its buffer is full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum WhenFull {
    /// Drop the oldest buffered record and tell the consumer with [`Gap::Dropped`]. The other
    /// subscriptions and the connection are not affected.
    #[default]
    DropOldest,
    /// Wait for the consumer. Nothing is dropped, but the connection is shared: while it waits,
    /// no other subscription receives anything and the keepalive is not answered, so the broker
    /// may close the connection.
    Wait,
}

/// Sets up the realtime connection. Create one with [`Kis::realtime`].
///
/// Korea Investment & Securities (KIS) offers its realtime connection only unencrypted
/// (`ws://`): the connection key and everything received travel in the clear. hoga does not
/// use such a connection unless it is told to, so [`connect`](RealtimeBuilder::connect) exists
/// only after [`allow_plaintext`](RealtimeBuilder::allow_plaintext) (ADR-0012, KIS-RT-2).
///
/// ```compile_fail
/// use hoga_kis::{Kis, Paper};
///
/// async fn example(kis: &Kis<Paper>) {
///     // KIS-RT-2: a connection that was not allowed to be unencrypted cannot be opened.
///     let _ = kis.realtime().connect().await;
/// }
/// ```
#[must_use = "a builder does nothing until `connect` is called"]
pub struct RealtimeBuilder<P> {
    seed: Arc<Seed>,
    url: Option<String>,
    buffer: NonZeroUsize,
    when_full: WhenFull,
    timing: Timing,
    plaintext: PhantomData<P>,
}

impl<M: Mode> Kis<M> {
    /// Starts setting up the realtime connection. Nothing is sent until
    /// [`connect`](RealtimeBuilder::connect).
    ///
    /// ```no_run
    /// use hoga_kis::{Kis, Symbol, Update};
    ///
    /// # async fn example() -> hoga_kis::Result<()> {
    /// let kis = Kis::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    /// // The realtime connection of KIS is not encrypted. Allow that explicitly.
    /// let realtime = kis.realtime().allow_plaintext().connect().await?;
    ///
    /// let mut trades = realtime.trades(&[Symbol::kr("005930")?]).await?;
    /// while let Some(update) = trades.next().await {
    ///     match update? {
    ///         Update::Data(trade) => println!("{} x {}", trade.price, trade.quantity),
    ///         Update::Gap(gap) => println!("records may be missing: {gap:?}"),
    ///         _ => {}
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn realtime(&self) -> RealtimeBuilder<NoPlaintext> {
        RealtimeBuilder {
            seed: self.realtime_seed(),
            url: None,
            buffer: DEFAULT_BUFFER,
            when_full: WhenFull::default(),
            timing: Timing::default(),
            plaintext: PhantomData,
        }
    }
}

impl RealtimeBuilder<NoPlaintext> {
    /// Allows the connection to be unencrypted.
    ///
    /// The connection key travels in every subscription message and the data in every record,
    /// all readable by anyone on the network path. Order updates are encrypted, but with a key
    /// that KIS sends over this same connection, so that protects them from nobody who can
    /// read it.
    pub fn allow_plaintext(self) -> RealtimeBuilder<PlaintextAllowed> {
        RealtimeBuilder {
            seed: self.seed,
            url: self.url,
            buffer: self.buffer,
            when_full: self.when_full,
            timing: self.timing,
            plaintext: PhantomData,
        }
    }
}

impl<P> RealtimeBuilder<P> {
    /// Replaces the address of the realtime connection. The default follows the client's mode.
    /// It must be a `ws://` URL.
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// Sets how many records each subscription buffers. The default is 1024.
    pub fn buffer(mut self, capacity: NonZeroUsize) -> Self {
        self.buffer = capacity;
        self
    }

    /// Chooses what happens to a record that arrives while a subscription's buffer is full.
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
}

impl RealtimeBuilder<PlaintextAllowed> {
    /// Issues a connection key and opens the connection. No subscription is sent yet.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Configuration`] if the address is not a `ws://` URL, if this process
    ///   already has a realtime connection for the same app key and address (share that one by
    ///   cloning it), or if this is called outside a tokio runtime
    /// - [`ErrorKind::Auth`] if the credentials are rejected
    /// - [`ErrorKind::Transport`] if the key request or the connection failed
    /// - [`ErrorKind::Decode`] if the key response cannot be read
    pub async fn connect(self) -> Result<Realtime> {
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| {
            Error::new(
                ErrorKind::Configuration,
                "must be called from within a tokio runtime",
            )
        })?;
        let seed = self.seed;
        let address = match &self.url {
            Some(url) => address(url)?,
            None => address(seed.site.realtime_url())?,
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

        let approver = Approver::new(&seed.config, seed.keys.clone(), Arc::clone(&seed.limiter))?;
        let key = approver.issue().await?;
        let socket = connection::open(&address, seed.config.connect_timeout).await?;

        let (commands, receiver) = mpsc::unbounded_channel();
        let status = Arc::new(Status::default());
        let shown = format!("ws://{}:{}", address.host, address.port);
        let task = Task::new(
            address,
            seed.config.connect_timeout,
            self.timing,
            approver,
            key,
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
                site: seed.site,
                buffer: self.buffer.get(),
                when_full: self.when_full,
                _slot: slot,
            }),
        })
    }
}

impl<P> fmt::Debug for RealtimeBuilder<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealtimeBuilder")
            .field("url", &self.url.as_ref().map(|_| "<custom>"))
            .field("buffer", &self.buffer)
            .field("when_full", &self.when_full)
            .finish()
    }
}

/// Splits a `ws://` URL into the parts needed to connect (KIS-RT-3). The error does not repeat
/// the address, which could hold a secret.
fn address(text: &str) -> Result<Address> {
    let invalid = |reason: &'static str| {
        Error::new(
            ErrorKind::Configuration,
            format!("invalid realtime address: {reason}"),
        )
    };
    let url = url::Url::parse(text).map_err(|_| invalid("it is not a URL"))?;
    if url.scheme() != "ws" {
        return Err(invalid("only ws:// addresses are supported"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("it must not contain a user name or a password"));
    }
    let host = url.host_str().ok_or_else(|| invalid("it has no host"))?;
    Ok(Address {
        host: host.trim_matches(['[', ']']).to_owned(),
        port: url.port_or_known_default().unwrap_or(80),
        url: url.as_str().to_owned(),
    })
}

/// What the handles of one connection share. When the last handle is dropped, the task that
/// owns the connection is stopped (KIS-RT-8).
struct Shared {
    commands: mpsc::UnboundedSender<Command>,
    task: AbortHandle,
    status: Arc<Status>,
    next_id: AtomicU64,
    address: String,
    site: Site,
    buffer: usize,
    when_full: WhenFull,
    /// Keeps this process from opening a second connection for the same key (KIS-RT-6).
    _slot: Arc<Registered<()>>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// An open realtime connection. Create one with [`Kis::realtime`].
///
/// Clones share the connection. It closes when every clone and every [`Subscription`] made from
/// it has been dropped; there is nothing to call. If the connection is lost, hoga reconnects and
/// subscribes again, and each subscription receives [`Gap::Reconnected`].
///
/// One connection carries at most 41 subscriptions, counted per symbol across trades and order
/// books, and KIS allows one connection per app key.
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
    /// The subscription yields one item per trade. KIS accepts a symbol that does not exist and
    /// simply sends nothing for it.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`] if `symbols` is empty, if a subscription of this
    ///   connection already covers one of the symbols, or if the connection would carry more
    ///   than 41 subscriptions
    /// - [`ErrorKind::Unsupported`] if a symbol is not on the Korean market or the quote source
    ///   is not known to this version
    /// - [`ErrorKind::Transport`] if the connection is down or does not answer within 10 seconds
    /// - [`ErrorKind::Configuration`] if another program holds the connection of this app key
    /// - [`ErrorKind::Other`] if KIS refuses the subscription for another reason
    pub async fn trades_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource>,
    ) -> Result<Subscription<Trade>> {
        let source = source.into();
        let tr_id = match source {
            QuoteSource::Venue(Venue::Krx) => "H0STCNT0",
            QuoteSource::Venue(Venue::Nxt) => "H0NXCNT0",
            QuoteSource::Consolidated => "H0UNCNT0",
            _ => return Err(unknown_source()),
        };
        self.subscribe_symbols(symbols, source, tr_id, |queue| Sink::Trades(queue, source))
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
    /// # Errors
    ///
    /// See [`trades_on`](Self::trades_on).
    pub async fn order_books_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource>,
    ) -> Result<Subscription<OrderBook>> {
        let source = source.into();
        let tr_id = match source {
            QuoteSource::Venue(Venue::Krx) => "H0STASP0",
            QuoteSource::Venue(Venue::Nxt) => "H0NXASP0",
            QuoteSource::Consolidated => "H0UNASP0",
            _ => return Err(unknown_source()),
        };
        self.subscribe_symbols(symbols, source, tr_id, |queue| {
            Sink::OrderBooks(queue, source)
        })
        .await
    }

    /// Subscribes to the order updates of an HTS ID: acceptances, fills and rejections of the
    /// orders placed under it, from any program.
    ///
    /// `hts_id` is the ID used to log in to KIS, exactly as KIS shows it, including a leading
    /// symbol if it has one. It is not the account number. One subscription covers every
    /// account of that ID, and it takes one of the 41 places of the connection.
    ///
    /// An update carries a time of day and no date; hoga adds the date on which it arrived, in
    /// Korean time. Updates sent while the connection was down are lost: after
    /// [`Gap::Reconnected`], check the state of open orders with [`Kis::orders`].
    ///
    /// ```no_run
    /// use hoga_kis::{Kis, OrderEvent, Update};
    ///
    /// # async fn example() -> hoga_kis::Result<()> {
    /// # let kis = Kis::builder().credentials_from_env()?.token_cache_dir(".hoga")?.build().await?;
    /// let realtime = kis.realtime().allow_plaintext().connect().await?;
    /// let mut updates = realtime.order_updates("my-hts-id").await?;
    /// while let Some(update) = updates.next().await {
    ///     match update? {
    ///         Update::Data(update) => match update.event {
    ///             OrderEvent::Filled { quantity, price } => {
    ///                 println!("{} filled {quantity} at {price}", update.order_number);
    ///             }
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
    /// - [`ErrorKind::InvalidRequest`] if `hts_id` is empty or is not printable ASCII of at most
    ///   32 characters, if KIS does not know it, if this connection already has a subscription
    ///   to order updates, or if the connection would carry more than 41 subscriptions
    /// - Otherwise as for [`trades_on`](Self::trades_on)
    pub async fn order_updates(&self, hts_id: &str) -> Result<Subscription<OrderUpdate>> {
        // The error does not repeat the ID (ADR-0011).
        if hts_id.is_empty() || hts_id.len() > 32 || !hts_id.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "an HTS ID is 1 to 32 printable ASCII characters",
            ));
        }
        let tr_id = self.shared.site.order_updates_tr_id();
        let keys = vec![Key::Owner(Secret::new(hts_id))];
        self.subscribe(tr_id, keys, Sink::OrderUpdates).await
    }

    async fn subscribe_symbols<T>(
        &self,
        symbols: &[Symbol],
        source: QuoteSource,
        tr_id: &'static str,
        sink: impl FnOnce(Arc<Queue<T>>) -> Sink,
    ) -> Result<Subscription<T>> {
        let mut keys: Vec<Key> = Vec::with_capacity(symbols.len());
        let mut seen: Vec<Symbol> = Vec::with_capacity(symbols.len());
        for symbol in symbols {
            // The same check as the REST queries: the Korean market and a known source.
            division(*symbol, source)?;
            if !seen.contains(symbol) {
                seen.push(*symbol);
                keys.push(Key::Symbol(*symbol));
            }
        }
        if keys.is_empty() {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "a subscription needs at least one symbol",
            ));
        }
        self.subscribe(tr_id, keys, sink).await
    }

    async fn subscribe<T>(
        &self,
        tr_id: &'static str,
        keys: Vec<Key>,
        sink: impl FnOnce(Arc<Queue<T>>) -> Sink,
    ) -> Result<Subscription<T>> {
        let shared = &self.shared;
        let queue = Arc::new(Queue::new(shared.buffer, shared.when_full));
        // From here on, dropping this value (including when this future is dropped) takes the
        // subscription back (KIS-RT-15).
        let subscription = Subscription {
            id: shared.next_id.fetch_add(1, Ordering::Relaxed),
            queue: Arc::clone(&queue),
            shared: Arc::clone(shared),
        };
        let (reply, answer) = oneshot::channel();
        let command = Command::Subscribe {
            id: subscription.id,
            tr_id,
            keys,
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

    /// The error for a connection that has ended for good (KIS-RT-45).
    fn ended(&self) -> Error {
        self.shared
            .status
            .fatal
            .get()
            .cloned()
            .unwrap_or_else(|| Error::new(ErrorKind::Other, "the realtime connection has ended"))
    }
}

fn unknown_source() -> Error {
    Error::new(
        ErrorKind::Unsupported,
        "this version does not know the quote source",
    )
}

impl fmt::Debug for Realtime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Realtime")
            .field("address", &self.shared.address)
            .field(
                "subscriptions",
                &self.shared.status.subscribed.load(Ordering::Relaxed),
            )
            .field("when_full", &self.shared.when_full)
            .finish()
    }
}

/// The records of one subscription, as a stream.
///
/// Each item is a record ([`Update::Data`]) or a note that records may be missing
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
        // Release a connection that is waiting for room in this buffer (KIS-RT-36), then have
        // the subscription removed (KIS-RT-19). If the task is gone there is nothing to remove.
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
    /// A record.
    Data(T),
    /// Records may be missing between the items before and after this one.
    Gap(Gap),
}

/// Why records may be missing from a [`Subscription`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Gap {
    /// The connection was lost and has been restored. What the broker sent in between is lost;
    /// hoga does not fetch it. A consumer that keeps state should query the current values.
    Reconnected,
    /// The consumer was too slow and the buffer was full, so this many of the oldest records
    /// were dropped ([`WhenFull::DropOldest`]).
    Dropped {
        /// The number of records dropped.
        count: u64,
    },
    /// This many records arrived in a shape hoga could not read.
    Unreadable {
        /// The number of records that could not be read.
        count: u64,
    },
}

/// One trade, as it happened.
///
/// The values are exactly what KIS sent.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Trade {
    /// The symbol.
    pub symbol: Symbol,
    /// The quote source of the subscription: one venue, or consolidated.
    pub source: QuoteSource,
    /// When the trade happened, to the second.
    pub time: Timestamp,
    /// The price of the trade.
    pub price: Price,
    /// The quantity of the trade.
    pub quantity: Quantity,
    /// Change from the previous close. Negative when the price fell.
    pub change: PriceChange,
    /// Change rate. `3.91` means 3.91%.
    pub change_rate: Percent,
    /// Cumulative volume of the day, including this trade.
    pub volume: Quantity,
    /// Cumulative turnover of the day, including this trade.
    pub turnover: Amount,
}

/// A realtime notice about one of the account's own orders.
///
/// The values are exactly what KIS sent, except `time`, whose date hoga adds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrderUpdate {
    /// The account the order belongs to. Only its last four digits are printed.
    pub account: AccountId,
    /// The branch number. Together with the order number it identifies the order, as in
    /// [`OrderRef`](crate::OrderRef).
    pub branch: String,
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
    /// The time of the event, to the second. KIS sends the time of day only; the date is the
    /// one on which the update arrived, in Korean time.
    pub time: Timestamp,
    /// What happened.
    pub event: OrderEvent,
}

/// What an [`OrderUpdate`] reports.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum OrderEvent {
    /// The order, amend or cancel was accepted. This is not a fill.
    Accepted {
        /// The quantity accepted.
        quantity: Quantity,
        /// The price of a limit order or of an amend. `None` for a market order and for a
        /// cancel.
        price: Option<Price>,
    },
    /// Part or all of the order was filled. One order can be filled in several steps, each
    /// with an update of its own.
    Filled {
        /// The quantity of this fill, not the total so far.
        quantity: Quantity,
        /// The price of this fill.
        price: Price,
    },
    /// The order, amend or cancel was rejected.
    Rejected,
}

#[cfg(test)]
mod tests;
