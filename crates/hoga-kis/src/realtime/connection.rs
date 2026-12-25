//! The task that owns the realtime connection (KIS-RT-13 to 29, 40 to 47).
//!
//! One task reads the socket, answers the keepalive, sends subscriptions one at a time and hands
//! records to the buffers of the subscriptions. When the connection is lost it reconnects and
//! subscribes again. Everything it shares with the handles goes through the command channel,
//! the buffers and [`Status`], so no lock is held across an await.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use hoga_core::realtime::Publisher;
use hoga_core::{Error, ErrorKind, QuoteSource, Result, RetryPolicy, Secret, Symbol};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use super::approval::Approver;
use super::wire::{self, Action, Cipher, Control, Frame, Records};
use super::{Gap, OrderUpdate, Trade};
use crate::http::duration_millis;
use crate::kst;
use crate::order_book::OrderBook;

/// The most subscriptions one connection carries (KIS-RT-16).
pub(crate) const MAX_SUBSCRIPTIONS: usize = 41;

/// The waits of the connection. Tests shorten them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timing {
    /// How long an answer to a subscription message is waited for (KIS-RT-14).
    pub(crate) answer: Duration,
    /// With no frame for this long, the connection counts as lost (KIS-RT-40). Korea
    /// Investment & Securities (KIS) sends a keepalive about every 10 seconds on a quiet
    /// connection.
    pub(crate) idle: Duration,
    /// The wait after the first failed reconnect attempt; it doubles up to `backoff_max`
    /// (KIS-RT-41).
    pub(crate) backoff: Duration,
    pub(crate) backoff_max: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            answer: Duration::from_secs(10),
            idle: Duration::from_secs(30),
            backoff: Duration::from_secs(1),
            backoff_max: Duration::from_secs(30),
        }
    }
}

const SUBSCRIBED: &str = "OPSP0000";
const UNSUBSCRIBED: &str = "OPSP0001";
const NOT_SUBSCRIBED: &str = "OPSP0003";
const LIMIT_REACHED: &str = "OPSP0008";
const KEY_REJECTED: &str = "OPSP0011";
const KEY_IN_USE: &str = "OPSP8996";
const WRONG_ID: &str = "OPSP0017";

type Socket = WebSocketStream<TcpStream>;

/// Where the connection goes: a `ws://` address split into its parts.
#[derive(Clone)]
pub(crate) struct Address {
    pub(crate) host: String,
    pub(crate) port: u16,
    /// The address as a URL, for the WebSocket handshake.
    pub(crate) url: String,
}

/// What the handles and the task both see.
#[derive(Default)]
pub(crate) struct Status {
    /// The number of `tr_id` and symbol pairs subscribed.
    pub(crate) subscribed: AtomicUsize,
    /// The error that ended the connection for good (KIS-RT-45).
    pub(crate) fatal: OnceLock<Error>,
}

/// What a subscription message asks for: its `tr_key`.
#[derive(Clone)]
pub(crate) enum Key {
    /// Market data of one symbol.
    Symbol(Symbol),
    /// The order updates of one HTS ID. The ID is a login name, so it is kept as a secret
    /// (ADR-0011).
    Owner(Secret),
}

impl Key {
    fn text(&self) -> &str {
        match self {
            Self::Symbol(symbol) => symbol.code(),
            Self::Owner(id) => id.expose(),
        }
    }

    const fn route(&self) -> Route {
        match self {
            Self::Symbol(symbol) => Route::Symbol(*symbol),
            Self::Owner(_) => Route::All,
        }
    }
}

/// Which records of a `tr_id` a subscription receives.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Route {
    /// Those of one symbol.
    Symbol(Symbol),
    /// All of them: order updates are not divided by symbol.
    All,
}

/// Where the records of a subscription go.
pub(crate) enum Sink {
    Trades(Publisher<Trade>, QuoteSource),
    OrderBooks(Publisher<OrderBook>, QuoteSource),
    OrderUpdates(Publisher<OrderUpdate>),
}

impl Sink {
    /// Hands over one record. Returns false if the record could not be read.
    async fn deliver(&self, record: &[&str], symbol: Option<Symbol>) -> bool {
        match self {
            Self::Trades(queue, source) => {
                match symbol.and_then(|symbol| wire::trade(record, symbol, *source)) {
                    Some(trade) => queue.send(trade).await,
                    None => return false,
                }
            }
            Self::OrderBooks(queue, source) => {
                match symbol.and_then(|symbol| wire::order_book(record, symbol, *source)) {
                    Some(book) => queue.send(book).await,
                    None => return false,
                }
            }
            Self::OrderUpdates(queue) => match wire::order_update(record, kst::today()) {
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
        tr_id: &'static str,
        keys: Vec<Key>,
        sink: Sink,
        reply: oneshot::Sender<Result<()>>,
    },
    /// Sent when a `Subscription` is dropped. An id the task does not know is ignored.
    Unsubscribe { id: u64 },
}

struct Entry {
    id: u64,
    tr_id: &'static str,
    keys: Vec<Key>,
    sink: Sink,
    /// The key the records of this subscription are encrypted with, if they are. It comes with
    /// the answer to the subscription and changes on every connection (KIS-RT-62).
    cipher: Option<Cipher>,
}

/// How waiting for the answer to a subscription message ended.
enum Answer {
    /// Accepted, with the key of the records if the answer carried one.
    Accepted(Option<Cipher>),
    /// Refused with this code. The connection is still usable.
    Refused(String),
    /// The connection key is not accepted (KIS-RT-44).
    KeyRejected,
    /// Another program holds the connection of this app key (KIS-RT-45).
    KeyInUse,
    /// The connection was lost or did not answer in time.
    Lost,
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
    /// A control message other than the keepalive.
    Control(Control),
    /// Anything that needs nothing further.
    Handled,
}

pub(crate) struct Task {
    address: Address,
    connect_timeout: Duration,
    timing: Timing,
    approver: Approver,
    key: Secret,
    commands: mpsc::UnboundedReceiver<Command>,
    status: Arc<Status>,
    /// The alive subscriptions, in the order they were made.
    entries: Vec<Entry>,
    /// Which subscription the records of a `tr_id` go to.
    routes: HashMap<(&'static str, Route), u64>,
}

/// Opens the WebSocket connection (KIS-RT-5).
pub(crate) async fn open(address: &Address, timeout: Duration) -> Result<Socket> {
    let failed = |what: &'static str| Error::new(ErrorKind::Transport, what);
    let connect = async {
        let stream = TcpStream::connect((address.host.as_str(), address.port))
            .await
            .map_err(|_| failed("could not connect to the realtime address"))?;
        // Records are small and should not wait to be batched.
        let _ = stream.set_nodelay(true);
        let (socket, _) = tokio_tungstenite::client_async(address.url.as_str(), stream)
            .await
            .map_err(|_| failed("the realtime address did not accept a WebSocket connection"))?;
        Ok(socket)
    };
    tokio::time::timeout(timeout, connect)
        .await
        .unwrap_or_else(|_| Err(failed("connecting to the realtime address timed out")))
}

impl Task {
    pub(crate) fn new(
        address: Address,
        connect_timeout: Duration,
        timing: Timing,
        approver: Approver,
        key: Secret,
        commands: mpsc::UnboundedReceiver<Command>,
        status: Arc<Status>,
    ) -> Self {
        Self {
            address,
            connect_timeout,
            timing,
            approver,
            key,
            commands,
            status,
            entries: Vec::new(),
            routes: HashMap::new(),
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
                        subscriptions = self.routes.len(),
                        "the realtime connection was lost; reconnecting"
                    );
                }
                stop @ (Stop::Finished | Stop::Fatal(_)) => return self.finish(stop),
            }
        }
    }

    /// Ends every subscription (KIS-RT-45, KIS-RT-57).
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
        for entry in self.entries.drain(..) {
            match &stop {
                Stop::Fatal(error) => entry.sink.fail(error.clone()),
                Stop::Lost | Stop::Finished => entry.sink.end(),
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
                    Some(Command::Unsubscribe { id }) => self.unsubscribe(Some(socket), id).await,
                    Some(Command::Subscribe { id, tr_id, keys, sink, reply }) => {
                        let entry = Entry { id, tr_id, keys, sink, cipher: None };
                        if let Err(stop) = self.subscribe(socket, entry, reply).await {
                            return stop;
                        }
                    }
                },
                frame = tokio::time::timeout(self.timing.idle, socket.next()) => {
                    let Ok(frame) = frame else {
                        tracing::warn!(
                            idle_ms = duration_millis(self.timing.idle),
                            "nothing arrived on the realtime connection"
                        );
                        return Stop::Lost;
                    };
                    match self.incoming(socket, frame).await {
                        Ok(Incoming::Control(control)) => {
                            if control.code() == Some(KEY_IN_USE) {
                                return Stop::Fatal(key_in_use());
                            }
                            // The answer to an unsubscription, or to nothing we are waiting for.
                            tracing::debug!(code = control.code(), "realtime control message");
                        }
                        Ok(Incoming::Handled) => {}
                        Err(stop) => return stop,
                    }
                }
            }
        }
    }

    /// Handles a new subscription (KIS-RT-14 to 17).
    async fn subscribe(
        &mut self,
        socket: &mut Socket,
        entry: Entry,
        reply: oneshot::Sender<Result<()>>,
    ) -> Result<(), Stop> {
        if let Err(error) = self.admit(&entry) {
            let _ = reply.send(Err(error));
            return Ok(());
        }
        // Route first: records may arrive right after the answer.
        for key in &entry.keys {
            self.routes.insert((entry.tr_id, key.route()), entry.id);
        }
        self.count();
        let (tr_id, id, keys) = (entry.tr_id, entry.id, entry.keys.clone());
        self.entries.push(entry);

        let mut accepted = 0_usize;
        let mut outcome = Ok(());
        for key in &keys {
            match self.request(socket, Action::Subscribe, tr_id, key).await {
                Answer::Accepted(cipher) => {
                    accepted = accepted.saturating_add(1);
                    self.keep(id, cipher);
                }
                Answer::Refused(code) => {
                    outcome = Err((refused(&code), None));
                    break;
                }
                Answer::KeyRejected | Answer::Lost => {
                    let error = Error::new(
                        ErrorKind::Transport,
                        "the realtime connection was lost before the subscription was answered",
                    );
                    outcome = Err((error, Some(Stop::Lost)));
                    break;
                }
                Answer::KeyInUse => {
                    outcome = Err((key_in_use(), Some(Stop::Fatal(key_in_use()))));
                    break;
                }
            }
        }
        match outcome {
            Ok(()) => {
                // If the caller has gone, its `Subscription` was dropped and the unsubscription
                // is already on its way through the command channel.
                let _ = reply.send(Ok(()));
                Ok(())
            }
            Err((error, stop)) => {
                // Take back what this call had subscribed (KIS-RT-15).
                self.forget(id);
                if stop.is_none() {
                    for key in keys.iter().take(accepted) {
                        self.send(socket, Action::Unsubscribe, tr_id, key).await;
                    }
                }
                let _ = reply.send(Err(error));
                stop.map_or(Ok(()), Err)
            }
        }
    }

    /// Checks a subscription against the limit and against what is already subscribed.
    fn admit(&self, entry: &Entry) -> Result<()> {
        if entry
            .keys
            .iter()
            .any(|key| self.routes.contains_key(&(entry.tr_id, key.route())))
        {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "a subscription of this connection already covers this",
            ));
        }
        if self.routes.len().saturating_add(entry.keys.len()) > MAX_SUBSCRIPTIONS {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                format!(
                    "one realtime connection carries at most {MAX_SUBSCRIPTIONS} subscriptions"
                ),
            ));
        }
        Ok(())
    }

    /// Drops a subscription and tells KIS, if there is a connection to tell (KIS-RT-19).
    async fn unsubscribe(&mut self, socket: Option<&mut Socket>, id: u64) {
        let Some(entry) = self.forget(id) else {
            return;
        };
        if let Some(socket) = socket {
            for key in &entry.keys {
                self.send(socket, Action::Unsubscribe, entry.tr_id, key)
                    .await;
            }
        }
    }

    /// Removes a subscription from the books.
    fn forget(&mut self, id: u64) -> Option<Entry> {
        let index = self.entries.iter().position(|entry| entry.id == id)?;
        let entry = self.entries.remove(index);
        for key in &entry.keys {
            self.routes.remove(&(entry.tr_id, key.route()));
        }
        self.count();
        Some(entry)
    }

    /// Keeps the key that came with the answer to a subscription.
    fn keep(&mut self, id: u64, cipher: Option<Cipher>) {
        if let (Some(cipher), Some(entry)) =
            (cipher, self.entries.iter_mut().find(|entry| entry.id == id))
        {
            entry.cipher = Some(cipher);
        }
    }

    fn count(&self) {
        self.status
            .subscribed
            .store(self.routes.len(), Ordering::Relaxed);
    }

    /// Sends a subscription message without waiting for its answer. A failure shows up as a
    /// lost connection on the next read.
    async fn send(&self, socket: &mut Socket, action: Action, tr_id: &str, key: &Key) -> bool {
        let Some(text) = wire::request(self.key.expose(), action, tr_id, key.text()) else {
            return false;
        };
        socket.send(Message::text(text)).await.is_ok()
    }

    /// Sends a subscription message and waits for its answer (KIS-RT-14, KIS-RT-54).
    async fn request(
        &mut self,
        socket: &mut Socket,
        action: Action,
        tr_id: &'static str,
        key: &Key,
    ) -> Answer {
        if !self.send(socket, action, tr_id, key).await {
            return Answer::Lost;
        }
        let deadline = Instant::now() + self.timing.answer;
        loop {
            let Ok(frame) = tokio::time::timeout_at(deadline, socket.next()).await else {
                return Answer::Lost;
            };
            let control = match self.incoming(socket, frame).await {
                Ok(Incoming::Control(control)) => control,
                Ok(Incoming::Handled) => continue,
                Err(_) => return Answer::Lost,
            };
            match control.code() {
                Some(KEY_IN_USE) => return Answer::KeyInUse,
                Some(KEY_REJECTED) => return Answer::KeyRejected,
                // This answer names neither the `tr_id` nor the key it refuses.
                Some(WRONG_ID) if matches!(key, Key::Owner(_)) => {
                    return Answer::Refused(WRONG_ID.to_owned());
                }
                _ => {}
            }
            if control.tr_id() != Some(tr_id) || control.tr_key() != Some(key.text()) {
                continue;
            }
            match control.code() {
                Some(SUBSCRIBED) => return Answer::Accepted(control.cipher()),
                // The answer to an earlier unsubscription of the same symbol.
                Some(UNSUBSCRIBED | NOT_SUBSCRIBED) => {}
                Some(code) => return Answer::Refused(code.to_owned()),
                None => return Answer::Refused(String::new()),
            }
        }
    }

    /// Handles one frame: answers keepalives, hands records on, and returns other control
    /// messages to the caller (KIS-RT-28, KIS-RT-29).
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
        if !text.starts_with('{') {
            self.records(text).await;
            return Ok(Incoming::Handled);
        }
        let Some(control) = Control::parse(text) else {
            tracing::warn!("a realtime control message could not be read");
            return Ok(Incoming::Handled);
        };
        if control.tr_id() == Some(wire::PINGPONG) {
            // The keepalive is answered with the same text.
            return match socket.send(Message::text(text)).await {
                Ok(()) => Ok(Incoming::Handled),
                Err(_) => Err(Stop::Lost),
            };
        }
        Ok(Incoming::Control(control))
    }

    /// Hands the records of a data message to their subscriptions (KIS-RT-20 to 27, 62).
    async fn records(&self, text: &str) {
        let frame = match Frame::parse(text) {
            Ok(frame) => frame,
            Err(tr_id) => {
                tracing::warn!(tr_id, "a realtime message does not have the expected shape");
                if let Some(tr_id) = tr_id {
                    self.unreadable(tr_id, 1);
                }
                return;
            }
        };
        let tr_id = frame.tr_id;
        // Order updates are not divided by symbol: one subscription takes them all.
        let whole = self.entry(tr_id, Route::All);
        let decrypted;
        let body = if frame.encrypted {
            let plain = whole
                .and_then(|entry| entry.cipher.as_ref())
                .and_then(|cipher| cipher.decrypt(frame.body));
            let Some(plain) = plain else {
                tracing::warn!(tr_id, "an encrypted realtime message could not be read");
                self.unreadable(tr_id, frame.count);
                return;
            };
            decrypted = plain;
            decrypted.as_str()
        } else {
            frame.body
        };
        let Some(records) = Records::split(body, frame.count) else {
            tracing::warn!(tr_id, "a realtime message does not divide into its records");
            self.unreadable(tr_id, 1);
            return;
        };
        for (position, record) in records.iter().enumerate() {
            let (entry, symbol) = match whole {
                Some(entry) => (entry, None),
                None => {
                    let Some(symbol) = wire::code(record).and_then(|code| Symbol::kr(code).ok())
                    else {
                        tracing::warn!(tr_id, position, "a realtime record has no symbol");
                        self.unreadable(tr_id, 1);
                        continue;
                    };
                    // A record nobody subscribes to any more is discarded (KIS-RT-24).
                    let Some(entry) = self.entry(tr_id, Route::Symbol(symbol)) else {
                        continue;
                    };
                    (entry, Some(symbol))
                }
            };
            if !entry.sink.deliver(record, symbol).await {
                tracing::warn!(tr_id, position, "a realtime record could not be read");
                entry.sink.gap(Gap::Unreadable { count: 1 });
            }
        }
    }

    /// The subscription that receives the records of a `tr_id` on a route.
    fn entry(&self, tr_id: &str, route: Route) -> Option<&Entry> {
        let routes: &HashMap<(&str, Route), u64> = &self.routes;
        let id = routes.get(&(tr_id, route))?;
        self.entries.iter().find(|entry| entry.id == *id)
    }

    /// Tells every subscription of a `tr_id` that records could not be read (KIS-RT-26).
    fn unreadable(&self, tr_id: &str, count: usize) {
        let count = u64::try_from(count).unwrap_or(u64::MAX);
        for entry in self.entries.iter().filter(|entry| entry.tr_id == tr_id) {
            entry.sink.gap(Gap::Unreadable { count });
        }
    }

    /// Connects again and subscribes again, for as long as it takes (KIS-RT-41 to 44).
    async fn reconnect(&mut self) -> Result<Socket, Stop> {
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
            match self.resubscribe(&mut socket).await {
                Ok(()) => {
                    tracing::info!(
                        subscriptions = self.routes.len(),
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
                    Some(Command::Unsubscribe { id }) => self.unsubscribe(None, id).await,
                    // A new subscription is not queued behind a connection that is down
                    // (KIS-RT-46).
                    Some(Command::Subscribe { reply, .. }) => {
                        let _ = reply.send(Err(Error::new(
                            ErrorKind::Transport,
                            "the realtime connection is down; hoga is reconnecting",
                        )));
                    }
                },
                () = &mut wake => return Ok(()),
            }
        }
    }

    /// Subscribes every alive subscription again on a new connection. `Err(None)` means this
    /// attempt failed and another should be made.
    async fn resubscribe(&mut self, socket: &mut Socket) -> Result<(), Option<Stop>> {
        let mut index = 0_usize;
        while let Some(entry) = self.entries.get(index) {
            let (id, tr_id, keys) = (entry.id, entry.tr_id, entry.keys.clone());
            let mut refusal = None;
            for key in &keys {
                match self.request(socket, Action::Subscribe, tr_id, key).await {
                    Answer::Accepted(cipher) => self.keep(id, cipher),
                    Answer::Refused(code) => {
                        refusal = Some(refused(&code));
                        break;
                    }
                    Answer::KeyRejected => {
                        // The key is issued anew at most once per attempt (KIS-RT-44).
                        tracing::warn!(
                            "the realtime connection key was rejected; issuing a new one"
                        );
                        match self.approver.issue().await {
                            Ok(key) => self.key = key,
                            Err(error) => {
                                tracing::warn!(kind = ?error.kind(), "could not issue a connection key");
                            }
                        }
                        return Err(None);
                    }
                    Answer::KeyInUse => return Err(Some(Stop::Fatal(key_in_use()))),
                    Answer::Lost => return Err(None),
                }
            }
            match refusal {
                // A subscription KIS no longer accepts ends; the others go on (KIS-RT-43).
                Some(error) => {
                    tracing::warn!(tr_id, kind = ?error.kind(), "a subscription was refused after reconnecting");
                    if let Some(entry) = self.forget(id) {
                        entry.sink.fail(error);
                    }
                }
                None => {
                    if let Some(entry) = self.entries.get(index) {
                        entry.sink.gap(Gap::Reconnected);
                    }
                    index = index.saturating_add(1);
                }
            }
        }
        Ok(())
    }
}

/// The error for a subscription KIS refused. The broker's message is left out because it can
/// repeat the connection key (KIS-RT-7).
fn refused(code: &str) -> Error {
    if code == WRONG_ID {
        return Error::new(
            ErrorKind::InvalidRequest,
            "the broker refused the subscription: it does not know the HTS ID",
        );
    }
    if code == LIMIT_REACHED {
        return Error::new(
            ErrorKind::InvalidRequest,
            "the broker refused the subscription: the subscription limit of the connection is reached",
        );
    }
    Error::new(
        ErrorKind::Other,
        format!("the broker refused the subscription (code {code})"),
    )
}

fn key_in_use() -> Error {
    Error::new(
        ErrorKind::Configuration,
        "another program holds the realtime connection of this app key; KIS allows one per app key",
    )
}
