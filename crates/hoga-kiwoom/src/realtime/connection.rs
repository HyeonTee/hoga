//! The task that owns the realtime connection (KIWOOM-RT-4, 13 to 29, 40 to 48, 54, 60, 66, 68).
//!
//! One task reads the socket, answers the keepalive, sends registrations one at a time and
//! hands entries to the buffers of the subscriptions. When the connection is lost it
//! reconnects, logs in and registers again. Everything it shares with the handles goes through
//! the command channel, the buffers and [`Status`], so no lock is held across an await.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use hoga_core::jiff::civil::Date;
use hoga_core::realtime::Publisher;
use hoga_core::{Error, ErrorKind, QuoteSource, Result, RetryPolicy, Symbol};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use super::wire::{self, Asked, Kind, Notice, Values};
use super::{Gap, OrderUpdate, Trade};
use crate::http::{TokenSource, duration_millis};
use crate::kst;
use crate::order_book::OrderBook;
use hoga_transport::tokens::Clock;

/// The most items one connection carries (KIWOOM-RT-16).
pub(crate) const MAX_ITEMS: usize = 200;

/// The `return_code` of a registration refused for too many requests in a second.
const TOO_MANY_REQUESTS: i64 = 105_110;
/// The `return_code`s of a registration refused because the group is full.
const LIMIT_REACHED: [i64; 2] = [105_115, 105_118];

/// The waits of the connection. Tests shorten them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timing {
    /// How long an answer to the login or to a registration is waited for (KIWOOM-RT-4,
    /// KIWOOM-RT-14).
    pub(crate) answer: Duration,
    /// With no frame for this long, the connection counts as lost (KIWOOM-RT-40). Kiwoom
    /// Securities sends a keepalive every 10 seconds.
    pub(crate) idle: Duration,
    /// The wait after the first failed reconnect attempt; it doubles up to `backoff_max`
    /// (KIWOOM-RT-41).
    pub(crate) backoff: Duration,
    pub(crate) backoff_max: Duration,
    /// The least time between two registrations and between two unregistrations
    /// (KIWOOM-RT-54).
    pub(crate) pace: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            answer: Duration::from_secs(10),
            idle: Duration::from_secs(30),
            backoff: Duration::from_secs(1),
            backoff_max: Duration::from_secs(30),
            pace: Duration::from_millis(250),
        }
    }
}

/// The byte stream under the WebSocket: TLS, or plain TCP to a loopback address
/// (KIWOOM-RT-3).
pub(crate) enum Stream {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl AsyncRead for Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_read(context, buffer),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_read(context, buffer),
        }
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_write(context, buffer),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_write(context, buffer),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_flush(context),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_flush(context),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(context),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_shutdown(context),
        }
    }
}

type Socket = WebSocketStream<Stream>;

/// Where the connection goes: a WebSocket address split into its parts.
#[derive(Clone)]
pub(crate) struct Address {
    pub(crate) host: String,
    pub(crate) port: u16,
    /// The address as a URL, for the WebSocket handshake.
    pub(crate) url: String,
    /// The TLS settings, or `None` for a plain connection to a loopback address.
    pub(crate) tls: Option<Arc<rustls::ClientConfig>>,
}

/// What the handles and the task both see.
#[derive(Default)]
pub(crate) struct Status {
    /// The number of items registered.
    pub(crate) subscribed: AtomicUsize,
    /// The error that ended the connection for good (KIWOOM-RT-45).
    pub(crate) fatal: OnceLock<Error>,
}

/// One item of a subscription: a symbol and the code Kiwoom knows it by, venue suffix
/// included.
#[derive(Clone)]
pub(crate) struct Item {
    /// `None` for order updates, which are about the account (KIWOOM-RT-60).
    pub(crate) symbol: Option<Symbol>,
    pub(crate) code: String,
}

/// The code of [`Item::ACCOUNT`]: Kiwoom takes an empty one for order updates.
const ACCOUNT_CODE: &str = "";

impl Item {
    /// The one item of order updates, with the code [`ACCOUNT_CODE`].
    pub(crate) const ACCOUNT: Self = Self {
        symbol: None,
        code: String::new(),
    };
}

/// Where the entries of a subscription go. The subscription and each of its routes hold the
/// same publisher.
#[derive(Clone)]
pub(crate) enum Sink {
    Trades(Arc<Publisher<Trade>>, QuoteSource),
    OrderBooks(Arc<Publisher<OrderBook>>, QuoteSource),
    OrderUpdates(Arc<Publisher<OrderUpdate>>),
}

impl Sink {
    const fn kind(&self) -> Kind {
        match self {
            Self::Trades(..) => Kind::Trades,
            Self::OrderBooks(..) => Kind::OrderBooks,
            Self::OrderUpdates(_) => Kind::OrderUpdates,
        }
    }

    /// Hands over one entry. Returns false if the entry could not be read.
    async fn deliver(&self, values: &Values<'_>, symbol: Option<Symbol>, today: Date) -> bool {
        match self {
            Self::Trades(queue, source) => {
                match symbol.and_then(|symbol| wire::trade(values, symbol, *source, today)) {
                    Some(trade) => queue.send(trade).await,
                    None => return false,
                }
            }
            Self::OrderBooks(queue, source) => {
                match symbol.and_then(|symbol| wire::order_book(values, symbol, *source)) {
                    Some(book) => queue.send(book).await,
                    None => return false,
                }
            }
            Self::OrderUpdates(queue) => match wire::order_update(values, today) {
                Some(update) => queue.send(update).await,
                None => return false,
            },
        }
        true
    }

    fn gap(&self, gap: Gap) {
        match self {
            Self::Trades(queue, _) => queue.gap(gap),
            Self::OrderBooks(queue, _) => queue.gap(gap),
            Self::OrderUpdates(queue) => queue.gap(gap),
        }
    }

    fn fail(&self, error: Error) {
        match self {
            Self::Trades(queue, _) => queue.fail(error),
            Self::OrderBooks(queue, _) => queue.fail(error),
            Self::OrderUpdates(queue) => queue.fail(error),
        }
    }

    fn end(&self) {
        match self {
            Self::Trades(queue, _) => queue.end(),
            Self::OrderBooks(queue, _) => queue.end(),
            Self::OrderUpdates(queue) => queue.end(),
        }
    }
}

/// What a handle asks the task to do.
pub(crate) enum Command {
    Subscribe {
        id: u64,
        items: Vec<Item>,
        sink: Sink,
        reply: oneshot::Sender<Result<()>>,
    },
    /// Sent when a `Subscription` is dropped. An id the task does not know is ignored.
    Unsubscribe { id: u64 },
}

/// An alive subscription.
struct Held {
    id: u64,
    items: Vec<Item>,
    sink: Sink,
}

impl Held {
    fn codes(&self) -> impl Iterator<Item = &str> {
        self.items.iter().map(|item| item.code.as_str())
    }
}

/// Where the entries of one item go.
struct Route {
    symbol: Option<Symbol>,
    sink: Sink,
}

/// Which subscription the entries of a kind and item go to.
#[derive(Default)]
struct Routes {
    trades: HashMap<String, Route>,
    books: HashMap<String, Route>,
    /// At most one, under [`ACCOUNT_CODE`].
    updates: HashMap<String, Route>,
}

impl Routes {
    const fn of(&self, kind: Kind) -> &HashMap<String, Route> {
        match kind {
            Kind::Trades => &self.trades,
            Kind::OrderBooks => &self.books,
            Kind::OrderUpdates => &self.updates,
        }
    }

    const fn of_mut(&mut self, kind: Kind) -> &mut HashMap<String, Route> {
        match kind {
            Kind::Trades => &mut self.trades,
            Kind::OrderBooks => &mut self.books,
            Kind::OrderUpdates => &mut self.updates,
        }
    }

    /// Whether the item is already counted in [`items`](Self::items).
    fn counted(&self, code: &str) -> bool {
        self.trades.contains_key(code) || self.books.contains_key(code)
    }

    /// The number of items registered, each counted once whatever its kinds (KIWOOM-RT-16).
    /// Order updates take no place (KIWOOM-RT-60).
    fn items(&self) -> usize {
        let only_books = self
            .books
            .keys()
            .filter(|code| !self.trades.contains_key(code.as_str()))
            .count();
        self.trades.len().saturating_add(only_books)
    }

    fn clear(&mut self) {
        self.trades.clear();
        self.books.clear();
        self.updates.clear();
    }
}

/// How waiting for the answer to a registration ended.
enum Answer {
    Accepted,
    /// Refused with this `return_code`. The connection is still usable.
    Refused(Option<i64>),
    /// The connection was lost or did not answer in time.
    Lost,
    /// The connection must not be used any more.
    Fatal(Error),
}

/// Why serving a connection stopped.
enum Stop {
    /// The connection was lost; reconnect.
    Lost,
    /// Every handle has been dropped.
    Finished,
    /// The connection must not be used any more.
    Fatal(Error),
}

/// What an incoming frame turned out to be.
enum Incoming {
    /// The answer to a registration or unregistration.
    Answer { to: Asked, code: Option<i64> },
    /// Anything that needs nothing further.
    Handled,
}

/// Why a login did not succeed (KIWOOM-RT-4).
pub(crate) enum LoginFailure {
    /// Kiwoom did not accept the access token. It has been reported as rejected.
    TokenRejected,
    Failed(Error),
}

pub(crate) struct Task {
    address: Address,
    connect_timeout: Duration,
    timing: Timing,
    tokens: Arc<dyn TokenSource>,
    clock: Arc<dyn Clock>,
    commands: mpsc::UnboundedReceiver<Command>,
    status: Arc<Status>,
    /// The alive subscriptions, in the order they were made.
    held: Vec<Held>,
    routes: Routes,
    /// Unregistrations waiting for their turn (KIWOOM-RT-54).
    removals: VecDeque<(Kind, Vec<String>)>,
    /// The earliest moment the next registration may be sent.
    register_at: Instant,
    /// The earliest moment the next unregistration may be sent.
    remove_at: Instant,
}

fn transport(what: &'static str) -> Error {
    Error::new(ErrorKind::Transport, what)
}

/// Opens the WebSocket connection (KIWOOM-RT-5).
pub(crate) async fn open(address: &Address, timeout: Duration) -> Result<Socket> {
    let connect = async {
        let tcp = TcpStream::connect((address.host.as_str(), address.port))
            .await
            .map_err(|_| transport("could not connect to the realtime address"))?;
        // Entries are small and should not wait to be batched.
        let _ = tcp.set_nodelay(true);
        let stream = match &address.tls {
            None => Stream::Plain(tcp),
            Some(config) => {
                let name = ServerName::try_from(address.host.clone())
                    .map_err(|_| transport("the realtime address has no usable host name"))?;
                let stream = TlsConnector::from(Arc::clone(config))
                    .connect(name, tcp)
                    .await
                    .map_err(|_| transport("the TLS handshake with the realtime address failed"))?;
                Stream::Tls(Box::new(stream))
            }
        };
        let (socket, _) = tokio_tungstenite::client_async(address.url.as_str(), stream)
            .await
            .map_err(|_| transport("the realtime address did not accept a WebSocket connection"))?;
        Ok(socket)
    };
    tokio::time::timeout(timeout, connect)
        .await
        .unwrap_or_else(|_| Err(transport("connecting to the realtime address timed out")))
}

/// Logs in on a connection that has just been opened (KIWOOM-RT-4).
pub(crate) async fn login(
    socket: &mut Socket,
    tokens: &dyn TokenSource,
    answer: Duration,
) -> Result<(), LoginFailure> {
    let failed = |what: &'static str| LoginFailure::Failed(transport(what));
    let authorization = tokens.authorization().await.map_err(LoginFailure::Failed)?;
    let text = authorization
        .to_str()
        .ok()
        .and_then(|value| value.strip_prefix("Bearer "))
        .and_then(wire::login)
        .ok_or_else(|| {
            LoginFailure::Failed(Error::new(
                ErrorKind::Other,
                "the access token cannot be written into the realtime login",
            ))
        })?;
    socket
        .send(Message::text(text))
        .await
        .map_err(|_| failed("the realtime connection was lost before the login was sent"))?;

    let deadline = Instant::now() + answer;
    loop {
        let frame = tokio::time::timeout_at(deadline, socket.next())
            .await
            .map_err(|_| failed("the realtime login was not answered in time"))?;
        let text = match frame {
            Some(Ok(Message::Text(text))) => text,
            Some(Ok(Message::Close(_)) | Err(_)) | None => {
                return Err(failed(
                    "the realtime connection was lost before the login was answered",
                ));
            }
            Some(Ok(_)) => continue,
        };
        match wire::Message::parse(text.as_str()) {
            Some(wire::Message::Answer {
                to: Asked::Login,
                code: Some(0),
                ..
            }) => return Ok(()),
            Some(wire::Message::Answer {
                to: Asked::Login,
                token_rejected: true,
                ..
            }) => {
                tokens.rejected(&authorization).await;
                return Err(LoginFailure::TokenRejected);
            }
            Some(wire::Message::Answer {
                to: Asked::Login,
                code,
                ..
            }) => {
                // The message is left out: errors carry the code only (KIWOOM-RT-7).
                return Err(LoginFailure::Failed(Error::new(
                    ErrorKind::Other,
                    match code {
                        Some(code) => {
                            format!("the broker refused the realtime login (code {code})")
                        }
                        None => "the broker refused the realtime login".to_owned(),
                    },
                )));
            }
            Some(wire::Message::Ping) => {
                socket
                    .send(Message::text(text.as_str()))
                    .await
                    .map_err(|_| failed("the realtime connection was lost during the login"))?;
            }
            _ => {}
        }
    }
}

impl Task {
    pub(crate) fn new(
        address: Address,
        connect_timeout: Duration,
        timing: Timing,
        tokens: Arc<dyn TokenSource>,
        clock: Arc<dyn Clock>,
        commands: mpsc::UnboundedReceiver<Command>,
        status: Arc<Status>,
    ) -> Self {
        let now = Instant::now();
        Self {
            address,
            connect_timeout,
            timing,
            tokens,
            clock,
            commands,
            status,
            held: Vec::new(),
            routes: Routes::default(),
            removals: VecDeque::new(),
            register_at: now,
            remove_at: now,
        }
    }

    /// Runs until every handle is dropped or the connection ends for good.
    pub(crate) async fn run(mut self, socket: Socket) {
        let mut socket = Some(socket);
        loop {
            let mut current = match socket.take() {
                Some(socket) => socket,
                None => match self.reconnect().await {
                    Ok(socket) => socket,
                    Err(stop) => return self.finish(stop),
                },
            };
            match self.serve(&mut current).await {
                Stop::Lost => {
                    tracing::warn!(
                        items = self.routes.items(),
                        "the realtime connection was lost; reconnecting"
                    );
                }
                stop @ (Stop::Finished | Stop::Fatal(_)) => return self.finish(stop),
            }
        }
    }

    /// Ends every subscription (KIWOOM-RT-45, KIWOOM-RT-57).
    fn finish(mut self, stop: Stop) {
        if let Stop::Fatal(error) = &stop {
            tracing::error!(kind = ?error.kind(), "the realtime connection ended");
            let _ = self.status.fatal.set(error.clone());
        }
        // Calls that are waiting to subscribe fail with the same error.
        self.commands.close();
        while let Ok(command) = self.commands.try_recv() {
            if let (Command::Subscribe { reply, .. }, Stop::Fatal(error)) = (command, &stop) {
                let _ = reply.send(Err(error.clone()));
            }
        }
        for held in self.held.drain(..) {
            match &stop {
                Stop::Fatal(error) => held.sink.fail(error.clone()),
                Stop::Lost | Stop::Finished => held.sink.end(),
            }
        }
        self.routes.clear();
        self.status.subscribed.store(0, Ordering::Relaxed);
    }

    /// Serves one connection until it is lost.
    async fn serve(&mut self, socket: &mut Socket) -> Stop {
        loop {
            tokio::select! {
                biased;
                command = self.commands.recv() => match command {
                    None => return Stop::Finished,
                    Some(Command::Unsubscribe { id }) => self.unsubscribe(true, id),
                    Some(Command::Subscribe { id, items, sink, reply }) => {
                        let held = Held { id, items, sink };
                        if let Err(stop) = self.subscribe(socket, held, reply).await {
                            return stop;
                        }
                    }
                },
                () = tokio::time::sleep_until(self.remove_at), if !self.removals.is_empty() => {
                    if !self.remove_next(socket).await {
                        return Stop::Lost;
                    }
                }
                frame = tokio::time::timeout(self.timing.idle, socket.next()) => {
                    let Ok(frame) = frame else {
                        tracing::warn!(
                            idle_ms = duration_millis(self.timing.idle),
                            "nothing arrived on the realtime connection"
                        );
                        return Stop::Lost;
                    };
                    match self.incoming(socket, frame).await {
                        Ok(Incoming::Answer { to, code }) => {
                            // The answer to an unregistration, or to nothing we are waiting for.
                            if code == Some(0) {
                                tracing::debug!(?to, "realtime control answer");
                            } else {
                                tracing::warn!(?to, code, "a realtime request was refused");
                            }
                        }
                        Ok(Incoming::Handled) => {}
                        Err(stop) => return stop,
                    }
                }
            }
        }
    }

    /// Handles a new subscription (KIWOOM-RT-13 to 17).
    async fn subscribe(
        &mut self,
        socket: &mut Socket,
        held: Held,
        reply: oneshot::Sender<Result<()>>,
    ) -> Result<(), Stop> {
        if let Err(error) = self.admit(&held) {
            let _ = reply.send(Err(error));
            return Ok(());
        }
        let (id, kind) = (held.id, held.sink.kind());
        // An unregistration still waiting for its turn must not undo this registration.
        for (_, codes) in self
            .removals
            .iter_mut()
            .filter(|(removed, _)| *removed == kind)
        {
            codes.retain(|code| !held.items.iter().any(|item| item.code == *code));
        }
        self.removals.retain(|(_, codes)| !codes.is_empty());
        // Route first: entries may arrive right after the answer.
        for item in &held.items {
            self.routes.of_mut(kind).insert(
                item.code.clone(),
                Route {
                    symbol: item.symbol,
                    sink: held.sink.clone(),
                },
            );
        }
        let text = wire::register([(kind, held.codes())]);
        self.held.push(held);
        self.count();

        let (error, stop) = match self.request(socket, text).await {
            Answer::Accepted => {
                // If the caller has gone, its `Subscription` was dropped and the
                // unregistration is already on its way through the command channel.
                let _ = reply.send(Ok(()));
                return Ok(());
            }
            Answer::Refused(code) => (refused(code), None),
            Answer::Lost => (
                transport("the realtime connection was lost before the registration was answered"),
                Some(Stop::Lost),
            ),
            Answer::Fatal(error) => (error.clone(), Some(Stop::Fatal(error))),
        };
        // Kiwoom registers all of a message or none of it, so there is nothing to take back
        // on the server (KIWOOM-RT-15).
        self.forget(id);
        let _ = reply.send(Err(error));
        stop.map_or(Ok(()), Err)
    }

    /// Checks a subscription against the limit and against what is already subscribed.
    fn admit(&self, held: &Held) -> Result<()> {
        let routes = self.routes.of(held.sink.kind());
        if held.codes().any(|code| routes.contains_key(code)) {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "a subscription of this connection already covers this",
            ));
        }
        let new = match held.sink.kind() {
            Kind::Trades | Kind::OrderBooks => held
                .codes()
                .filter(|code| !self.routes.counted(code))
                .count(),
            Kind::OrderUpdates => 0,
        };
        if self.routes.items().saturating_add(new) > MAX_ITEMS {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                format!("one realtime connection carries at most {MAX_ITEMS} items"),
            ));
        }
        Ok(())
    }

    /// Drops a subscription and, if there is a connection to tell, queues its unregistration
    /// (KIWOOM-RT-19).
    fn unsubscribe(&mut self, connected: bool, id: u64) {
        let Some(held) = self.forget(id) else {
            return;
        };
        if connected {
            let codes = held.items.into_iter().map(|item| item.code).collect();
            self.removals.push_back((held.sink.kind(), codes));
        }
    }

    /// Sends the unregistration that has waited longest. Returns false if the connection is
    /// lost.
    async fn remove_next(&mut self, socket: &mut Socket) -> bool {
        let Some((kind, codes)) = self.removals.pop_front() else {
            return true;
        };
        self.remove_at = Instant::now() + self.timing.pace;
        let Some(text) = wire::remove([(kind, codes.iter().map(String::as_str))]) else {
            return true;
        };
        socket.send(Message::text(text)).await.is_ok()
    }

    /// Removes a subscription from the books.
    fn forget(&mut self, id: u64) -> Option<Held> {
        let index = self.held.iter().position(|held| held.id == id)?;
        let held = self.held.remove(index);
        let routes = self.routes.of_mut(held.sink.kind());
        for item in &held.items {
            routes.remove(item.code.as_str());
        }
        self.count();
        Some(held)
    }

    fn count(&self) {
        self.status
            .subscribed
            .store(self.routes.items(), Ordering::Relaxed);
    }

    /// Sends a registration and waits for its answer (KIWOOM-RT-14, KIWOOM-RT-54).
    async fn request(&mut self, socket: &mut Socket, text: Option<String>) -> Answer {
        let Some(text) = text else {
            return Answer::Refused(None);
        };
        // Wait until the previous registration is far enough behind, still reading the
        // socket. The clock is checked first, so a backlog of data cannot hold the message
        // back.
        while Instant::now() < self.register_at {
            let Ok(frame) = tokio::time::timeout_at(self.register_at, socket.next()).await else {
                break;
            };
            match self.incoming(socket, frame).await {
                Ok(_) => {}
                Err(Stop::Fatal(error)) => return Answer::Fatal(error),
                Err(Stop::Lost | Stop::Finished) => return Answer::Lost,
            }
        }
        if socket.send(Message::text(text)).await.is_err() {
            return Answer::Lost;
        }
        let sent = Instant::now();
        self.register_at = sent + self.timing.pace;
        let deadline = sent + self.timing.answer;
        loop {
            let Ok(frame) = tokio::time::timeout_at(deadline, socket.next()).await else {
                return Answer::Lost;
            };
            match self.incoming(socket, frame).await {
                Ok(Incoming::Answer {
                    to: Asked::Register,
                    code: Some(0),
                }) => return Answer::Accepted,
                Ok(Incoming::Answer {
                    to: Asked::Register,
                    code,
                }) => return Answer::Refused(code),
                // The answer to an earlier unregistration, a keepalive or data.
                Ok(Incoming::Answer { .. } | Incoming::Handled) => {}
                Err(Stop::Fatal(error)) => return Answer::Fatal(error),
                Err(Stop::Lost | Stop::Finished) => return Answer::Lost,
            }
        }
    }

    /// Handles one frame: answers keepalives, hands entries on, and returns the answers to
    /// requests to the caller (KIWOOM-RT-20, KIWOOM-RT-28, KIWOOM-RT-29).
    async fn incoming(
        &mut self,
        socket: &mut Socket,
        frame: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>,
    ) -> Result<Incoming, Stop> {
        let message = match frame {
            Some(Ok(message)) => message,
            Some(Err(_)) | None => return Err(Stop::Lost),
        };
        let text = match message {
            Message::Text(text) => text,
            Message::Close(_) => return Err(Stop::Lost),
            // The WebSocket library answers a ping by itself. Flush so the pong goes out now.
            Message::Ping(_) => {
                return match socket.flush().await {
                    Ok(()) => Ok(Incoming::Handled),
                    Err(_) => Err(Stop::Lost),
                };
            }
            Message::Binary(_) | Message::Pong(_) | Message::Frame(_) => {
                return Ok(Incoming::Handled);
            }
        };
        let text = text.as_str();
        match wire::Message::parse(text) {
            None => {
                tracing::warn!("a realtime message does not have the expected shape");
                self.unreadable();
            }
            Some(wire::Message::Data(entries)) => self.entries(&entries).await,
            Some(wire::Message::Ping) => {
                // The keepalive is answered with the same text.
                if socket.send(Message::text(text)).await.is_err() {
                    return Err(Stop::Lost);
                }
            }
            Some(wire::Message::Answer { to, code, .. }) => {
                return Ok(Incoming::Answer { to, code });
            }
            Some(wire::Message::Notice(Notice::Replaced)) => return Err(Stop::Fatal(replaced())),
            Some(wire::Message::Notice(Notice::Other(code))) => {
                tracing::warn!(code = code.as_deref(), "the realtime server sent a notice");
            }
            Some(wire::Message::Unknown) => {
                tracing::warn!("a realtime control message was not understood");
            }
        }
        Ok(Incoming::Handled)
    }

    /// Hands the entries of a data message to their subscriptions (KIWOOM-RT-20 to 26).
    async fn entries(&self, entries: &[wire::Entry<'_>]) {
        let today = kst::today(self.clock.now());
        for entry in entries {
            let kind = entry.kind();
            // An order update names the symbol of the order, but the subscription is for the
            // account (KIWOOM-RT-63).
            let item = match kind.and_then(Kind::of) {
                Some(Kind::OrderUpdates) => Some(ACCOUNT_CODE),
                Some(Kind::Trades | Kind::OrderBooks) | None => entry.item(),
            };
            let (Some(kind), Some(item)) = (kind, item) else {
                tracing::warn!("a realtime entry names no type or no item");
                self.unreadable();
                continue;
            };
            // An entry of a type hoga does not read, or one nobody subscribes to any more,
            // is discarded (KIWOOM-RT-24).
            let Some(route) = Kind::of(kind).and_then(|kind| self.routes.of(kind).get(item)) else {
                continue;
            };
            let delivered = match entry.values() {
                Some(values) => route.sink.deliver(values, route.symbol, today).await,
                None => false,
            };
            if !delivered {
                tracing::warn!(kind, "a realtime entry could not be read");
                route.sink.gap(Gap::Unreadable { count: 1 });
            }
        }
    }

    /// Tells every subscription that something arrived which could not be attributed to one of
    /// them (KIWOOM-RT-20).
    fn unreadable(&self) {
        for held in &self.held {
            held.sink.gap(Gap::Unreadable { count: 1 });
        }
    }

    /// Connects again, logs in and registers again, for as long as it takes (KIWOOM-RT-41 to
    /// 44).
    async fn reconnect(&mut self) -> Result<Socket, Stop> {
        // The registrations of the old connection went with it.
        self.removals.clear();
        let backoff = RetryPolicy::default()
            .with_base_delay(self.timing.backoff)
            .with_max_delay(self.timing.backoff_max);
        let mut failures = 0_u32;
        loop {
            if failures > 0 {
                let delay = backoff.delay(failures);
                tracing::warn!(
                    failures,
                    delay_ms = duration_millis(delay),
                    "could not restore the realtime connection; trying again"
                );
                self.idle(delay).await?;
            }
            failures = failures.saturating_add(1);
            let Ok(mut socket) = open(&self.address, self.connect_timeout).await else {
                continue;
            };
            match login(&mut socket, self.tokens.as_ref(), self.timing.answer).await {
                Ok(()) => {}
                Err(LoginFailure::TokenRejected) => {
                    // The next attempt takes whatever token the client holds then
                    // (KIWOOM-RT-44).
                    tracing::warn!("the access token was rejected at the realtime login");
                    continue;
                }
                Err(LoginFailure::Failed(error)) => {
                    tracing::warn!(kind = ?error.kind(), "the realtime login failed");
                    continue;
                }
            }
            match self.resubscribe(&mut socket).await {
                Ok(()) => {
                    tracing::info!(
                        items = self.routes.items(),
                        "the realtime connection is restored"
                    );
                    return Ok(socket);
                }
                Err(Some(stop)) => return Err(stop),
                Err(None) => {}
            }
        }
    }

    /// Waits between reconnect attempts while still answering the handles.
    async fn idle(&mut self, delay: Duration) -> Result<(), Stop> {
        let wake = tokio::time::sleep(delay);
        tokio::pin!(wake);
        loop {
            tokio::select! {
                biased;
                command = self.commands.recv() => match command {
                    None => return Err(Stop::Finished),
                    Some(Command::Unsubscribe { id }) => self.unsubscribe(false, id),
                    // A new subscription is not queued behind a connection that is down
                    // (KIWOOM-RT-46).
                    Some(Command::Subscribe { reply, .. }) => {
                        let _ = reply.send(Err(transport(
                            "the realtime connection is down; hoga is reconnecting",
                        )));
                    }
                },
                () = &mut wake => return Ok(()),
            }
        }
    }

    /// Registers every alive subscription again on a new connection, in one message
    /// (KIWOOM-RT-42). `Err(None)` means this attempt failed and another should be made.
    async fn resubscribe(&mut self, socket: &mut Socket) -> Result<(), Option<Stop>> {
        if self.held.is_empty() {
            return Ok(());
        }
        let text = wire::register(
            self.held
                .iter()
                .map(|held| (held.sink.kind(), held.codes())),
        );
        match self.request(socket, text).await {
            Answer::Accepted => {
                for held in &self.held {
                    held.sink.gap(Gap::Reconnected);
                }
                Ok(())
            }
            Answer::Refused(Some(TOO_MANY_REQUESTS)) | Answer::Lost => Err(None),
            // Subscriptions Kiwoom no longer accepts end; the connection goes on
            // (KIWOOM-RT-43).
            Answer::Refused(code) => {
                let error = refused(code);
                tracing::warn!(kind = ?error.kind(), "the registration was refused after reconnecting");
                for held in self.held.drain(..) {
                    held.sink.fail(error.clone());
                }
                self.routes.clear();
                self.count();
                Ok(())
            }
            Answer::Fatal(error) => Err(Some(Stop::Fatal(error))),
        }
    }
}

/// The error for a registration Kiwoom refused. The broker's message is left out
/// (KIWOOM-RT-7).
fn refused(code: Option<i64>) -> Error {
    match code {
        Some(code) if LIMIT_REACHED.contains(&code) => Error::new(
            ErrorKind::InvalidRequest,
            "the broker refused the registration: the item limit of the connection is reached",
        ),
        Some(TOO_MANY_REQUESTS) => Error::new(
            ErrorKind::RateLimited,
            "the broker refused the registration: too many requests in one second",
        ),
        Some(code) => Error::new(
            ErrorKind::Other,
            format!("the broker refused the registration (code {code})"),
        ),
        None => Error::new(ErrorKind::Other, "the broker refused the registration"),
    }
}

fn replaced() -> Error {
    Error::new(
        ErrorKind::Configuration,
        "another connection logged in with this app key and Kiwoom closed this one; Kiwoom allows one realtime connection per app key",
    )
}
