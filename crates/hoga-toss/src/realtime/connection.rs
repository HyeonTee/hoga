//! The task that owns the realtime connection (`docs/spec/toss-realtime.md`).
//!
//! One task reads the socket, keeps the set of subscriptions, declares it to the server one
//! declaration at a time and hands data to the buffers of the subscriptions. The loop that
//! serves the connection and reconnects is `hoga_transport::realtime`; this is what it asks
//! of Toss Securities' protocol. Everything shared with the handles goes through the command
//! channel, the buffers and [`Status`], so no lock is held across an await.

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use hoga_core::broker::ErrorExt;
use hoga_core::realtime::Publisher;
use hoga_core::{BrokerError, Error, ErrorKind, OrderBook, OrderUpdate, Result, Symbol, Trade};
use hoga_transport::realtime::{self, Break, Session};
use reqwest::header::{AUTHORIZATION, HeaderValue, USER_AGENT};
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use super::Gap;
use super::wire::{self, Event, Fills, Frame, Kind, Rejected, Topic};
use crate::http::{BROKER, TokenSource};

/// The most items one connection carries (TOSS-RT-16).
pub(crate) const MAX_ITEMS: usize = 100;

/// The keepalive hoga sends (TOSS-RT-40).
const PING: &str = "PING";

/// The waits of the connection. Tests shorten them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timing {
    /// How long the answer to a declaration is waited for (TOSS-RT-18).
    pub(crate) answer: Duration,
    /// With no frame for this long, the connection counts as lost (TOSS-RT-41).
    pub(crate) idle: Duration,
    /// The wait after the first failed reconnect attempt; it doubles up to `backoff_max`
    /// (TOSS-RT-43).
    pub(crate) backoff: Duration,
    pub(crate) backoff_max: Duration,
    /// The least time between two declarations (TOSS-RT-17).
    pub(crate) pace: Duration,
    /// How long after the last frame hoga sent the keepalive goes out (TOSS-RT-40).
    pub(crate) ping: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            answer: Duration::from_secs(10),
            idle: Duration::from_secs(150),
            backoff: Duration::from_secs(1),
            backoff_max: Duration::from_secs(30),
            pace: Duration::from_millis(200),
            ping: Duration::from_secs(60),
        }
    }
}

/// The byte stream under the WebSocket: TLS, or plain TCP to a loopback address
/// (TOSS-RT-2).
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

pub(crate) type Socket = WebSocketStream<Stream>;
/// What the socket yields.
type Received = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>;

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
    /// The number of items in the set.
    pub(crate) subscribed: AtomicUsize,
    /// The frames that were skipped because hoga does not know them (TOSS-RT-30).
    pub(crate) skipped: AtomicU64,
    /// The error that ended the connection for good (TOSS-RT-46).
    pub(crate) fatal: OnceLock<Error>,
}

/// One item of a subscription.
#[derive(Clone)]
pub(crate) struct Item {
    pub(crate) topic: Topic,
    /// `None` for order events, which are about an account.
    pub(crate) symbol: Option<Symbol>,
}

/// Where the data of a subscription goes. The subscription and each of its routes hold the
/// same publisher.
#[derive(Clone)]
pub(crate) enum Sink {
    Trades(Arc<Publisher<Trade>>),
    OrderBooks(Arc<Publisher<OrderBook>>),
    Orders(Arc<Publisher<OrderUpdate>>),
}

impl Sink {
    fn gap(&self, gap: Gap) {
        match self {
            Self::Trades(queue) => queue.gap(gap),
            Self::OrderBooks(queue) => queue.gap(gap),
            Self::Orders(queue) => queue.gap(gap),
        }
    }

    fn fail(&self, error: Error) {
        match self {
            Self::Trades(queue) => queue.fail(error),
            Self::OrderBooks(queue) => queue.fail(error),
            Self::Orders(queue) => queue.fail(error),
        }
    }

    fn end(&self) {
        match self {
            Self::Trades(queue) => queue.end(),
            Self::OrderBooks(queue) => queue.end(),
            Self::Orders(queue) => queue.end(),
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
    /// The caller, while it waits for the server to take the items (TOSS-RT-13).
    reply: Option<oneshot::Sender<Result<()>>>,
}

impl Held {
    fn has(&self, topic: &Topic) -> bool {
        self.items.iter().any(|item| item.topic == *topic)
    }

    /// Ends the subscription with an error: the caller gets it if it still waits, the
    /// consumer otherwise.
    fn fail(mut self, error: Error) {
        match self.reply.take() {
            Some(reply) => {
                let _ = reply.send(Err(error));
            }
            None => self.sink.fail(error),
        }
    }
}

/// Where the data of one topic goes.
struct Route {
    symbol: Option<Symbol>,
    sink: Sink,
}

/// A declaration the server has not answered yet.
struct Flight {
    id: String,
    deadline: Instant,
    /// The set that was declared.
    declared: BTreeSet<Topic>,
}

/// Why the socket could not be opened (TOSS-RT-5).
pub(crate) enum Refused {
    /// HTTP 401. The token that was sent has been reported as rejected.
    Unauthorized,
    /// HTTP 403: the address of this machine is not allowed.
    Forbidden(Error),
    Failed(Error),
}

fn transport(what: &'static str) -> Error {
    Error::new(ErrorKind::Transport, what)
}

/// Opens the WebSocket connection with the client's current token (TOSS-RT-3, 5). Returns
/// the socket and the `authorization` value it was opened with.
pub(crate) async fn open(
    address: &Address,
    tokens: &dyn TokenSource,
    timeout: Duration,
) -> std::result::Result<(Socket, HeaderValue), Refused> {
    let authorization = tokens.authorization().await.map_err(Refused::Failed)?;
    let mut request = address.url.as_str().into_client_request().map_err(|_| {
        Refused::Failed(Error::new(
            ErrorKind::Configuration,
            "the realtime address cannot be used for a WebSocket connection",
        ))
    })?;
    request
        .headers_mut()
        .insert(AUTHORIZATION, authorization.clone());
    request.headers_mut().insert(
        USER_AGENT,
        HeaderValue::from_static(crate::http::USER_AGENT),
    );

    let connect = async {
        let tcp = TcpStream::connect((address.host.as_str(), address.port))
            .await
            .map_err(|_| transport("could not connect to the realtime address"))?;
        // Frames are small and should not wait to be batched.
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
        Ok::<_, Error>(tokio_tungstenite::client_async(request, stream).await)
    };
    let opened = tokio::time::timeout(timeout, connect)
        .await
        .unwrap_or_else(|_| Err(transport("connecting to the realtime address timed out")))
        .map_err(Refused::Failed)?;
    match opened {
        Ok((socket, _)) => Ok((socket, authorization)),
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => {
            let status = response.status().as_u16();
            Err(match status {
                401 => {
                    tokens.rejected(&authorization).await;
                    Refused::Unauthorized
                }
                403 => Refused::Forbidden(forbidden()),
                503 => Refused::Failed(
                    transport("the realtime server is not available").with_http_status(status),
                ),
                _ => Refused::Failed(
                    Error::new(
                        ErrorKind::Other,
                        "the realtime server refused the connection",
                    )
                    .with_http_status(status),
                ),
            })
        }
        Err(_) => Err(Refused::Failed(transport(
            "the realtime address did not accept a WebSocket connection",
        ))),
    }
}

pub(crate) fn unauthorized() -> Error {
    Error::new(
        ErrorKind::Auth,
        "the realtime server did not accept the access token, twice in a row",
    )
    .with_http_status(401)
}

fn forbidden() -> Error {
    Error::new(
        ErrorKind::Auth,
        "the realtime server refused the connection; the address of this machine may not be \
         registered as allowed for the Open API",
    )
    .with_http_status(403)
}

pub(crate) struct Task {
    address: Address,
    connect_timeout: Duration,
    timing: Timing,
    tokens: Arc<dyn TokenSource>,
    status: Arc<Status>,
    /// The alive subscriptions, in the order they were made. Their items are the set
    /// (TOSS-RT-11).
    held: Vec<Held>,
    /// Which subscriptions the data of a topic goes to.
    routes: HashMap<Topic, Vec<Route>>,
    /// The set the server holds, as far as its answers say.
    server: BTreeSet<Topic>,
    flight: Option<Flight>,
    /// Whether the set differs from the server's and a declaration waits for its turn.
    due: bool,
    /// The earliest moment the next declaration may be sent (TOSS-RT-17).
    declare_at: Instant,
    /// When hoga last sent a frame (TOSS-RT-40).
    last_sent: Instant,
    /// The `authorization` value the connection was opened with (TOSS-RT-50).
    authorization: HeaderValue,
    declarations: u64,
    /// How many declarations the server refused as a whole.
    refusals: u64,
    fills: Fills,
}

impl Task {
    pub(crate) fn new(
        address: Address,
        connect_timeout: Duration,
        timing: Timing,
        tokens: Arc<dyn TokenSource>,
        status: Arc<Status>,
        authorization: HeaderValue,
    ) -> Self {
        let now = Instant::now();
        Self {
            address,
            connect_timeout,
            timing,
            tokens,
            status,
            held: Vec::new(),
            routes: HashMap::new(),
            server: BTreeSet::new(),
            flight: None,
            due: false,
            declare_at: now,
            last_sent: now,
            authorization,
            declarations: 0,
            refusals: 0,
            fills: Fills::default(),
        }
    }

    /// Runs until every handle is dropped or the connection ends for good.
    pub(crate) fn run(
        self,
        socket: Socket,
        commands: mpsc::UnboundedReceiver<Command>,
    ) -> impl Future<Output = ()> + Send {
        let timing = realtime::Timing {
            idle: self.timing.idle,
            backoff: self.timing.backoff,
            backoff_max: self.timing.backoff_max,
        };
        realtime::run(self, socket, commands, timing)
    }

    /// The set: every item of every alive subscription, each once.
    fn wanted(&self) -> BTreeSet<Topic> {
        self.held
            .iter()
            .flat_map(|held| held.items.iter().map(|item| item.topic.clone()))
            .collect()
    }

    /// Brings the routes and the count in line with the subscriptions.
    fn reroute(&mut self) {
        self.routes.clear();
        for held in &self.held {
            for item in &held.items {
                self.routes
                    .entry(item.topic.clone())
                    .or_default()
                    .push(Route {
                        symbol: item.symbol,
                        sink: held.sink.clone(),
                    });
            }
        }
        self.status
            .subscribed
            .store(self.routes.len(), Ordering::Relaxed);
    }

    /// Removes the subscriptions for which `gone` holds and returns them.
    fn take(&mut self, mut gone: impl FnMut(&Held) -> bool) -> Vec<Held> {
        let (taken, kept) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|held| gone(held));
        self.held = kept;
        self.reroute();
        taken
    }

    /// Answers the callers whose items the server holds (TOSS-RT-13).
    fn settle(&mut self) {
        // While a declaration is unanswered, the server's set is about to become the
        // declared one, which may lack an item it holds now.
        if self.flight.is_some() {
            return;
        }
        for held in &mut self.held {
            if held.reply.is_some()
                && held
                    .items
                    .iter()
                    .all(|item| self.server.contains(&item.topic))
                && let Some(reply) = held.reply.take()
            {
                // If the caller has gone, its `Subscription` was dropped and its removal is
                // already on its way through the command channel.
                let _ = reply.send(Ok(()));
            }
        }
    }

    /// Declares the set if it differs from the server's, no declaration is unanswered and
    /// the pace allows it (TOSS-RT-17).
    async fn declare(&mut self, socket: &mut Socket) -> Result<(), Break> {
        self.settle();
        if self.flight.is_some() {
            return Ok(());
        }
        let wanted = self.wanted();
        self.due = wanted != self.server;
        if !self.due || Instant::now() < self.declare_at {
            return Ok(());
        }
        self.send_declaration(socket, wanted).await
    }

    async fn send_declaration(
        &mut self,
        socket: &mut Socket,
        wanted: BTreeSet<Topic>,
    ) -> Result<(), Break> {
        self.declarations = self.declarations.wrapping_add(1);
        let id = format!("hoga-{}", self.declarations);
        let text = wire::declaration(&id, wanted.iter());
        if socket.send(Message::text(text)).await.is_err() {
            return Err(Break::Lost);
        }
        let now = Instant::now();
        self.last_sent = now;
        self.declare_at = now + self.timing.pace;
        self.due = false;
        if wanted.is_empty() {
            // An empty array has no `id`, so its answer cannot be told apart; the server
            // holds nothing after it.
            self.server.clear();
        } else {
            self.flight = Some(Flight {
                id,
                deadline: now + self.timing.answer,
                declared: wanted,
            });
        }
        Ok(())
    }

    /// Takes in the answer to the declaration in flight (TOSS-RT-13, 14).
    fn acknowledged(&mut self, flight: Flight, rejected: &[Rejected]) {
        self.server = flight.declared;
        for item in rejected {
            let Some(topic) = &item.topic else {
                tracing::warn!(code = %item.code, "the server rejected an item hoga cannot name");
                continue;
            };
            self.server.remove(topic);
            let error = rejection(item);
            // The item is taken out of the set, so that later declarations do not repeat it.
            for held in self.take(|held| held.has(topic)) {
                held.fail(error.clone());
            }
        }
        self.settle();
    }

    /// Takes in the refusal of the declaration in flight as a whole. The server kept its
    /// previous set (TOSS-RT-15).
    fn refused(&mut self, code: &str, message: &str) {
        self.refusals = self.refusals.wrapping_add(1);
        let error = refusal(code, message);
        let server = &self.server;
        let waiting = |held: &Held| {
            held.reply.is_some() && !held.items.iter().all(|item| server.contains(&item.topic))
        };
        let (failed, kept): (Vec<Held>, Vec<Held>) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(waiting);
        self.held = kept;
        self.reroute();
        for held in failed {
            held.fail(error.clone());
        }
        // Whatever still differs is declared again, but not at once.
        self.declare_at = Instant::now() + self.timing.pace.saturating_mul(5);
    }

    /// Handles a new subscription (TOSS-RT-11 to 17).
    async fn subscribe(&mut self, socket: &mut Socket, held: Held) -> Result<(), Break> {
        let mut wanted = self.wanted();
        wanted.extend(held.items.iter().map(|item| item.topic.clone()));
        if wanted.len() > MAX_ITEMS {
            held.fail(Error::new(
                ErrorKind::InvalidRequest,
                format!("one realtime connection carries at most {MAX_ITEMS} items"),
            ));
            return Ok(());
        }
        self.held.push(held);
        self.reroute();
        self.declare(socket).await
    }

    /// Handles one frame (TOSS-RT-30 to 38, 42).
    async fn incoming(
        &mut self,
        socket: &mut Socket,
        frame: Option<Received>,
    ) -> Result<(), Break> {
        let message = match frame {
            Some(Ok(message)) => message,
            Some(Err(_)) | None => return Err(Break::Lost),
        };
        let text = match message {
            Message::Text(text) => text,
            Message::Close(_) => return Err(Break::Lost),
            // The WebSocket library answers a ping by itself. Flush so the pong goes out now.
            Message::Ping(_) => {
                return match socket.flush().await {
                    Ok(()) => Ok(()),
                    Err(_) => Err(Break::Lost),
                };
            }
            Message::Binary(_) => {
                self.skip();
                return Ok(());
            }
            Message::Pong(_) | Message::Frame(_) => return Ok(()),
        };
        match Frame::parse(text.as_str()) {
            None => self.skip(),
            Some(Frame::Pong | Frame::OtherTopic) => {}
            Some(Frame::Message { topic, data }) => self.deliver(&topic, &data).await,
            Some(Frame::Subscriptions { id, rejected }) => {
                // An answer hoga is not waiting for is skipped (TOSS-RT-37).
                if let Some(flight) = self
                    .flight
                    .take_if(|flight| Some(&flight.id) == id.as_ref())
                {
                    self.acknowledged(flight, &rejected);
                    self.declare(socket).await?;
                }
            }
            Some(Frame::Error {
                id: Some(id),
                code,
                message,
            }) => {
                if self.flight.take_if(|flight| flight.id == id).is_some() {
                    self.refused(&code, &message);
                    self.declare(socket).await?;
                }
            }
            Some(Frame::Error { id: None, code, .. }) => match code.as_str() {
                // The token the connection was opened with is no longer valid. A newer
                // token, if the client has one, is left in place (TOSS-RT-50).
                "auth-revoked" => {
                    tracing::warn!("the realtime server no longer accepts the access token");
                    self.tokens.rejected(&self.authorization).await;
                    return Err(Break::Lost);
                }
                "server-shutdown" => {
                    tracing::info!("the realtime server is shutting down");
                    return Err(Break::Lost);
                }
                // The message is the broker's text and is not logged (TOSS-RT-36).
                _ => tracing::warn!(code = %code, "the realtime server reported an error"),
            },
        }
        Ok(())
    }

    /// Counts a frame hoga does not know (TOSS-RT-30).
    fn skip(&self) {
        self.status.skipped.fetch_add(1, Ordering::Relaxed);
        tracing::debug!("a realtime frame was skipped");
    }

    /// Hands the data of a topic to its subscriptions (TOSS-RT-31 to 35, 60 to 69).
    async fn deliver(&mut self, topic: &Topic, data: &serde_json::Value) {
        let Some(routes) = self.routes.get(topic) else {
            return;
        };
        let mut unreadable = false;
        match topic.kind {
            Kind::Trades => {
                for route in routes {
                    let trade = route.symbol.and_then(|symbol| wire::trade(data, symbol));
                    match (&route.sink, trade) {
                        (Sink::Trades(queue), Some(trade)) => queue.send(trade).await,
                        _ => unreadable = true,
                    }
                }
            }
            Kind::OrderBooks => {
                for route in routes {
                    let book = route
                        .symbol
                        .and_then(|symbol| wire::order_book(data, symbol));
                    match (&route.sink, book) {
                        (Sink::OrderBooks(queue), Some(book)) => queue.send(book).await,
                        _ => unreadable = true,
                    }
                }
            }
            // The event is read once: reading it moves the filled totals on.
            Kind::Orders => match self.fills.event(data) {
                Event::Nothing => {}
                Event::Unreadable => unreadable = true,
                Event::Update(update) => {
                    for route in routes {
                        if let Sink::Orders(queue) = &route.sink {
                            queue.send((*update).clone()).await;
                        }
                    }
                }
            },
        }
        if unreadable {
            tracing::warn!(kind = topic.kind.name(), "realtime data could not be read");
            for route in routes {
                route.sink.gap(Gap::Unreadable { count: 1 });
            }
        }
    }

    /// Declares the whole set on a new connection and waits for the answer (TOSS-RT-44).
    /// [`Break::Lost`] means this attempt failed and another should be made.
    async fn redeclare(&mut self, socket: &mut Socket) -> Result<(), Break> {
        let wanted = self.wanted();
        if wanted.is_empty() {
            return Ok(());
        }
        self.send_declaration(socket, wanted).await?;
        while let Some(deadline) = self.flight.as_ref().map(|flight| flight.deadline) {
            let Ok(frame) = tokio::time::timeout_at(deadline, socket.next()).await else {
                return Err(Break::Lost);
            };
            let before = self.refusals;
            self.incoming(socket, frame).await?;
            // The set was refused as a whole, so nothing is subscribed: this attempt has
            // failed.
            if self.refusals != before {
                return Err(Break::Lost);
            }
        }
        Ok(())
    }
}

impl Session for Task {
    type Socket = Socket;
    type Frame = Received;
    type Command = Command;

    /// Connects again with the client's current token and declares the set (TOSS-RT-43 to
    /// 46).
    async fn connect(&mut self) -> Result<Socket, Break> {
        let opened = open(&self.address, self.tokens.as_ref(), self.connect_timeout).await;
        let (mut socket, authorization) = match opened {
            Ok(opened) => opened,
            Err(Refused::Unauthorized) => {
                // The next attempt takes whatever token the client holds then.
                tracing::warn!(
                    "the access token was rejected when opening the realtime connection"
                );
                return Err(Break::Lost);
            }
            // The address is not allowed; trying again does not change that (TOSS-RT-46).
            Err(Refused::Forbidden(error)) => return Err(Break::Fatal(error)),
            Err(Refused::Failed(error)) => {
                tracing::warn!(kind = ?error.kind(), "the realtime connection could not be opened");
                return Err(Break::Lost);
            }
        };
        self.authorization = authorization;
        let now = Instant::now();
        self.last_sent = now;
        self.declare_at = now;
        self.redeclare(&mut socket).await?;
        for held in &self.held {
            held.sink.gap(Gap::Reconnected);
        }
        Ok(socket)
    }

    async fn command(&mut self, socket: &mut Socket, command: Command) -> Result<(), Break> {
        match command {
            Command::Subscribe {
                id,
                items,
                sink,
                reply,
            } => {
                let held = Held {
                    id,
                    items,
                    sink,
                    reply: Some(reply),
                };
                self.subscribe(socket, held).await
            }
            // The items go out of the set with the next declaration, unless another
            // subscription uses them (TOSS-RT-19).
            Command::Unsubscribe { id } => {
                drop(self.take(|held| held.id == id));
                self.declare(socket).await
            }
        }
    }

    async fn frame(&mut self, socket: &mut Socket, frame: Option<Received>) -> Result<(), Break> {
        self.incoming(socket, frame).await
    }

    /// The next moment something is due: the answer to a declaration, the turn of the next
    /// declaration, or the keepalive.
    fn wake_at(&self) -> Option<Instant> {
        let keepalive = self.last_sent + self.timing.ping;
        let declaration = match &self.flight {
            Some(flight) => Some(flight.deadline),
            None => self.due.then_some(self.declare_at),
        };
        Some(declaration.map_or(keepalive, |at| at.min(keepalive)))
    }

    async fn wake(&mut self, socket: &mut Socket) -> Result<(), Break> {
        let now = Instant::now();
        if self
            .flight
            .as_ref()
            .is_some_and(|flight| now >= flight.deadline)
        {
            tracing::warn!("a declaration of the realtime subscriptions was not answered in time");
            return Err(Break::Lost);
        }
        self.declare(socket).await?;
        if Instant::now() >= self.last_sent + self.timing.ping {
            if socket.send(Message::text(PING)).await.is_err() {
                return Err(Break::Lost);
            }
            self.last_sent = Instant::now();
        }
        Ok(())
    }

    /// The server's set, the unanswered declaration and the filled totals went with the
    /// connection (TOSS-RT-18, 66).
    fn lost(&mut self) {
        self.flight = None;
        self.due = false;
        self.server.clear();
        self.fills.clear();
        let error =
            transport("the realtime connection was lost before the subscription was answered");
        for held in self.take(|held| held.reply.is_some()) {
            held.fail(error.clone());
        }
    }

    /// A new subscription is not queued behind a connection that is down (TOSS-RT-21), and
    /// fails with the error that ended the connection (TOSS-RT-46).
    fn refuse(&mut self, command: Command, reason: &Error) {
        match command {
            Command::Unsubscribe { id } => drop(self.take(|held| held.id == id)),
            Command::Subscribe { reply, .. } => {
                let _ = reply.send(Err(reason.clone()));
            }
        }
    }

    /// Ends every subscription (TOSS-RT-6, 46).
    fn end(&mut self, fatal: Option<&Error>) {
        if let Some(error) = fatal {
            let _ = self.status.fatal.set(error.clone());
        }
        for mut held in self.take(|_| true) {
            match fatal {
                Some(error) => held.fail(error.clone()),
                None => {
                    held.reply.take();
                    held.sink.end();
                }
            }
        }
    }

    fn subscribed(&self) -> usize {
        self.routes.len()
    }
}

/// The error for an item the server rejected (TOSS-RT-14). The broker's code and message
/// are kept.
fn rejection(item: &Rejected) -> Error {
    let (kind, what) = match item.code.as_str() {
        "stock-not-found" => (ErrorKind::NotFound, "the broker has no such symbol"),
        "account-not-found" => (
            ErrorKind::NotFound,
            "the broker has no such account to subscribe to",
        ),
        "symbol-market-mismatch" => (
            ErrorKind::InvalidRequest,
            "the symbol is not of the market of the subscription",
        ),
        _ => (ErrorKind::Other, "the broker rejected the subscription"),
    };
    Error::new(kind, what).with_broker(BrokerError::new(
        BROKER,
        item.code.as_str(),
        item.message.as_str(),
        None,
    ))
}

/// The error for a declaration the server refused as a whole (TOSS-RT-15).
fn refusal(code: &str, message: &str) -> Error {
    let (kind, what) = match code {
        "too-many-topics" | "too-many" => (
            ErrorKind::InvalidRequest,
            "the broker refused the subscriptions: too many items",
        ),
        "rate-limit-exceeded" => (
            ErrorKind::RateLimited,
            "the broker refused the subscriptions: too many declarations in one second",
        ),
        _ => (ErrorKind::Other, "the broker refused the subscriptions"),
    };
    Error::new(kind, what).with_broker(BrokerError::new(BROKER, code, message, None))
}
