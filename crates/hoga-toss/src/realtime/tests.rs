//! Tests for the realtime connection. `toss_rt_N` in a test name refers to `TOSS-RT-N` in the
//! spec.
//!
//! A fake WebSocket server plays the broker's side, and each test drives it by hand. The
//! frames have the shape of the official AsyncAPI document; the values are made up. Nothing
//! here is sent to Toss Securities.

use std::collections::{BTreeSet, VecDeque};
use std::net::SocketAddr;
use std::sync::Mutex as StdMutex;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use hoga_core::rust_decimal::Decimal;
use hoga_core::{
    BoxFuture, Level, LiveReadOnly, OrderEvent, OrderKind, Price, Quantity, RateLimiter, Side,
    Venue,
};
use reqwest::header::HeaderValue;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};

use super::connection::{MAX_ITEMS, Timing};
use super::wire::{Event, Fills};
use super::*;
use crate::client::tests::{TOKEN, issued, trader, viewer};
use crate::http::test_server::FakeServer;
use crate::kst;
use crate::test_log::capture_log;

const SEQ: i64 = 7_654_321;
const ORDER_ID: &str = "an-order-id_that-is-made-up";
/// How long a test waits for something that should happen.
const SOON: Duration = Duration::from_secs(5);
/// How long a test waits to see that something does not happen.
const A_WHILE: Duration = Duration::from_millis(150);

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn hynix() -> Symbol {
    Symbol::kr("000660").unwrap()
}

fn seq() -> AccountSeq {
    AccountSeq::new(SEQ).unwrap()
}

/// Waits short enough for tests, no pacing, and no keepalive unless a test asks for one.
fn quick() -> Timing {
    Timing {
        answer: Duration::from_millis(300),
        idle: Duration::from_secs(30),
        backoff: Duration::from_millis(20),
        backoff_max: Duration::from_millis(40),
        pace: Duration::ZERO,
        ping: Duration::from_secs(30),
    }
}

/// What the client sent when it opened a connection.
#[derive(Clone)]
struct Opening {
    target: String,
    authorization: Option<String>,
    user_agent: Option<String>,
}

/// The broker's side of the WebSocket connection.
struct WsServer {
    address: SocketAddr,
    accepted: Mutex<tokio::sync::mpsc::UnboundedReceiver<Conn>>,
    openings: Arc<StdMutex<Vec<Opening>>>,
    /// The HTTP statuses the next openings are refused with.
    refusals: Arc<StdMutex<VecDeque<u16>>>,
}

struct Conn(WebSocketStream<TcpStream>);

/// A declaration as the server received it.
#[derive(Debug, PartialEq, Eq)]
struct Declared {
    id: Option<String>,
    /// The full keys, such as `trade:kr:005930`.
    topics: BTreeSet<String>,
}

fn topics(keys: &[&str]) -> BTreeSet<String> {
    keys.iter().map(|key| (*key).to_owned()).collect()
}

impl WsServer {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (sender, accepted) = tokio::sync::mpsc::unbounded_channel();
        let openings = Arc::new(StdMutex::new(Vec::new()));
        let refusals = Arc::new(StdMutex::new(VecDeque::new()));
        let (seen, refuse) = (Arc::clone(&openings), Arc::clone(&refusals));
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (seen, refuse) = (Arc::clone(&seen), Arc::clone(&refuse));
                let check = move |request: &Request, response: Response| {
                    let header = |name: &str| {
                        request
                            .headers()
                            .get(name)
                            .and_then(|value| value.to_str().ok())
                            .map(str::to_owned)
                    };
                    seen.lock().unwrap().push(Opening {
                        target: request.uri().to_string(),
                        authorization: header("authorization"),
                        user_agent: header("user-agent"),
                    });
                    match refuse.lock().unwrap().pop_front() {
                        None => Ok(response),
                        Some(status) => {
                            let mut refused = ErrorResponse::new(None);
                            *refused.status_mut() =
                                tokio_tungstenite::tungstenite::http::StatusCode::from_u16(status)
                                    .unwrap();
                            Err(refused)
                        }
                    }
                };
                if let Ok(socket) = tokio_tungstenite::accept_hdr_async(stream, check).await
                    && sender.send(Conn(socket)).is_err()
                {
                    return;
                }
            }
        });
        Self {
            address,
            accepted: Mutex::new(accepted),
            openings,
            refusals,
        }
    }

    fn url(&self) -> String {
        format!("ws://{}/ws/v1", self.address)
    }

    fn refuse(&self, statuses: &[u16]) {
        self.refusals.lock().unwrap().extend(statuses);
    }

    fn openings(&self) -> Vec<Opening> {
        self.openings.lock().unwrap().clone()
    }

    /// The tokens the openings carried.
    fn tokens(&self) -> Vec<String> {
        self.openings()
            .into_iter()
            .map(|opening| {
                opening
                    .authorization
                    .unwrap()
                    .strip_prefix("Bearer ")
                    .unwrap()
                    .to_owned()
            })
            .collect()
    }

    /// The next connection a client opens.
    async fn accept(&self) -> Conn {
        tokio::time::timeout(SOON, self.accepted.lock().await.recv())
            .await
            .expect("no connection arrived")
            .unwrap()
    }

    /// Whether a connection arrives within a short while.
    async fn anyone(&self) -> bool {
        tokio::time::timeout(A_WHILE, self.accepted.lock().await.recv())
            .await
            .is_ok()
    }
}

impl Conn {
    async fn send(&mut self, text: &str) {
        self.0.send(Message::text(text)).await.unwrap();
    }

    async fn json(&mut self, value: &Value) {
        self.send(&value.to_string()).await;
    }

    /// The next text frame.
    async fn text(&mut self) -> String {
        loop {
            let frame = tokio::time::timeout(SOON, self.0.next())
                .await
                .expect("no message arrived")
                .expect("the client closed the connection")
                .unwrap();
            if let Message::Text(text) = frame {
                return text.as_str().to_owned();
            }
        }
    }

    /// The next declaration.
    async fn declaration(&mut self) -> Declared {
        let text = self.text().await;
        let elements: Vec<Value> = serde_json::from_str(&text).unwrap_or_else(|_| panic!("{text}"));
        let mut declared = Declared {
            id: None,
            topics: BTreeSet::new(),
        };
        for element in &elements {
            if let Some(id) = element.get("id") {
                assert!(declared.id.is_none(), "two ids: {text}");
                assert_eq!(element.as_object().unwrap().len(), 1, "{text}");
                declared.id = Some(id.as_str().unwrap().to_owned());
                continue;
            }
            assert_eq!(element.as_object().unwrap().len(), 2, "{text}");
            let kind = element["type"].as_str().unwrap();
            let codes = element["codes"].as_array().unwrap();
            assert!(!codes.is_empty(), "{text}");
            for code in codes {
                let new = declared
                    .topics
                    .insert(format!("{kind}:{}", code.as_str().unwrap()));
                assert!(new, "a repeated item: {text}");
            }
        }
        declared
    }

    /// Answers a declaration: everything is subscribed, apart from `rejected`.
    async fn answer(&mut self, declared: &Declared, rejected: &[(&str, &str)]) {
        let subscribed: Vec<&String> = declared
            .topics
            .iter()
            .filter(|topic| !rejected.iter().any(|(target, _)| target == topic))
            .collect();
        let rejected: Vec<Value> = rejected
            .iter()
            .map(|(target, code)| json!({"target": target, "code": code, "message": "거부된 항목입니다"}))
            .collect();
        self.json(&json!({
            "type": "subscriptions", "id": declared.id, "subscribed": subscribed, "rejected": rejected
        }))
        .await;
    }

    /// Receives a declaration of exactly these topics and accepts it.
    async fn accept(&mut self, expected: &[&str]) -> Declared {
        let declared = self.declaration().await;
        assert_eq!(declared.topics, topics(expected));
        assert!(declared.id.is_some());
        self.answer(&declared, &[]).await;
        declared
    }

    /// Whether nothing arrives within a short while.
    async fn quiet(&mut self) -> bool {
        tokio::time::timeout(A_WHILE, self.0.next()).await.is_err()
    }

    /// Makes sure the client has taken in everything sent so far: the pong comes back only
    /// after it. Returns the text frames that arrived meanwhile.
    async fn flush(&mut self) -> Vec<String> {
        self.0.send(Message::Ping(Vec::new().into())).await.unwrap();
        let mut texts = Vec::new();
        loop {
            let frame = tokio::time::timeout(SOON, self.0.next())
                .await
                .expect("no pong arrived")
                .expect("the client closed the connection")
                .unwrap();
            match frame {
                Message::Pong(_) => return texts,
                Message::Text(text) => texts.push(text.as_str().to_owned()),
                _ => {}
            }
        }
    }

    /// Waits until the client has closed the connection.
    async fn closed(&mut self) {
        tokio::time::timeout(SOON, async {
            while let Some(Ok(_)) = self.0.next().await {}
        })
        .await
        .expect("the connection stayed open");
    }
}

fn trade_frame(code: &str, price: &str, volume: &str) -> Value {
    json!({
        "type": "message", "topic": format!("trade:kr:{code}"),
        "data": {"price": price, "volume": volume, "timestamp": "2026-12-30T09:30:00.123+09:00", "currency": "KRW"}
    })
}

fn book_frame(code: &str, best_ask: u32) -> Value {
    json!({
        "type": "message", "topic": format!("orderbook:kr:{code}"),
        "data": {
            "timestamp": "2026-12-30T09:30:00.000+09:00", "currency": "KRW",
            "asks": [{"price": best_ask.to_string(), "volume": "5"}, {"price": (best_ask + 100).to_string(), "volume": "7"}],
            "bids": [{"price": (best_ask - 100).to_string(), "volume": "10"}]
        }
    })
}

/// The `data` of an order event: a limit buy of `quantity` shares at 70,000 won.
fn order_data(event: &str, status: &str, quantity: u32, filled: u32, amount: Option<u64>) -> Value {
    json!({
        "event": event, "accountSeq": SEQ.to_string(),
        "order": {
            "orderId": ORDER_ID, "symbol": "005930", "side": "BUY", "orderType": "LIMIT",
            "timeInForce": "DAY", "status": status, "price": "70000",
            "quantity": quantity.to_string(), "orderAmount": null, "currency": "KRW",
            "orderedAt": "2026-12-30T09:30:00.000+09:00", "canceledAt": null,
            "execution": {
                "filledQuantity": filled.to_string(),
                "averageFilledPrice": if filled == 0 { Value::Null } else { json!("69950") },
                "filledAmount": amount.map(|amount| amount.to_string()),
                "commission": null, "tax": null, "settlementDate": null
            }
        }
    })
}

fn order_frame(data: &Value) -> Value {
    json!({"type": "message", "topic": format!("personal:order:{SEQ}"), "data": data})
}

fn error_frame(code: &str, id: Option<&str>) -> Value {
    let mut frame =
        json!({"type": "error", "error": {"code": code, "message": "서버가 보낸 문장입니다"}});
    if let Some(id) = id {
        frame["id"] = id.into();
    }
    frame
}

async fn client(rest: &FakeServer) -> Toss<LiveReadOnly> {
    rest.script([issued()]);
    viewer(rest)
        .rate_limiter(RateLimiter::unlimited())
        .token_in_memory()
        .build()
        .await
        .unwrap()
}

/// A source of tokens a test controls: the first of the list is the current one, and a
/// rejected token is taken off it.
struct FakeTokens {
    usable: StdMutex<VecDeque<String>>,
    rejected: StdMutex<Vec<String>>,
}

impl FakeTokens {
    fn new(tokens: &[&str]) -> Arc<Self> {
        Arc::new(Self {
            usable: StdMutex::new(tokens.iter().map(|token| (*token).to_owned()).collect()),
            rejected: StdMutex::new(Vec::new()),
        })
    }

    fn rejected(&self) -> Vec<String> {
        self.rejected.lock().unwrap().clone()
    }
}

impl TokenSource for FakeTokens {
    fn authorization(&self) -> BoxFuture<'_, Result<HeaderValue>> {
        Box::pin(async {
            let token = self.usable.lock().unwrap().front().cloned();
            match token {
                Some(token) => hoga_transport::tokens::bearer(&token),
                None => Err(Error::new(ErrorKind::Auth, "no token can be issued")),
            }
        })
    }

    fn rejected<'a>(&'a self, authorization: &'a HeaderValue) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let token = authorization
                .to_str()
                .unwrap()
                .strip_prefix("Bearer ")
                .unwrap()
                .to_owned();
            let mut usable = self.usable.lock().unwrap();
            if usable.front() == Some(&token) {
                usable.pop_front();
            }
            self.rejected.lock().unwrap().push(token);
        })
    }
}

/// A connected client and the server's end of its connection.
struct Fixture {
    _rest: FakeServer,
    ws: WsServer,
    toss: Toss<LiveReadOnly>,
    realtime: Realtime,
    conn: Conn,
}

async fn connected_with(configure: impl FnOnce(RealtimeBuilder) -> RealtimeBuilder) -> Fixture {
    let rest = FakeServer::start().await;
    let ws = WsServer::start().await;
    let toss = client(&rest).await;
    let builder = configure(toss.realtime().url(ws.url()).timing(quick()));
    let (realtime, conn) = tokio::join!(builder.connect(), ws.accept());
    Fixture {
        _rest: rest,
        ws,
        toss,
        realtime: realtime.unwrap(),
        conn,
    }
}

async fn connected() -> Fixture {
    connected_with(|builder| builder).await
}

impl Fixture {
    /// Subscribes to the trades of the symbols; the server accepts a declaration of
    /// `expected`.
    async fn trades(&mut self, symbols: &[Symbol], expected: &[&str]) -> Subscription<Trade> {
        let (subscription, _) =
            tokio::join!(self.realtime.trades(symbols), self.conn.accept(expected));
        subscription.unwrap()
    }

    async fn order_books(
        &mut self,
        symbols: &[Symbol],
        expected: &[&str],
    ) -> Subscription<OrderBook> {
        let (subscription, _) = tokio::join!(
            self.realtime.order_books(symbols),
            self.conn.accept(expected)
        );
        subscription.unwrap()
    }

    async fn order_updates(&mut self) -> Subscription<OrderUpdate> {
        let orders = self.realtime.orders(seq());
        let (subscription, ()) = tokio::join!(orders.order_updates(), async {
            let declared = self.conn.declaration().await;
            assert!(declared.topics.contains("personal:order:7654321"));
            self.conn.answer(&declared, &[]).await;
        });
        subscription.unwrap()
    }
}

/// The next update of a subscription.
async fn next<T>(subscription: &mut Subscription<T>) -> Result<Update<T>> {
    tokio::time::timeout(SOON, subscription.next())
        .await
        .expect("no update arrived")
        .expect("the subscription ended")
}

async fn data<T>(subscription: &mut Subscription<T>) -> T {
    match next(subscription).await.unwrap() {
        Update::Data(value) => value,
        Update::Gap(gap) => panic!("a gap arrived: {gap:?}"),
        _ => panic!("an unknown update arrived"),
    }
}

async fn gap<T>(subscription: &mut Subscription<T>) -> Gap {
    match next(subscription).await.unwrap() {
        Update::Gap(gap) => gap,
        _ => panic!("data arrived where a gap was expected"),
    }
}

fn won(price: u32) -> Price {
    Price::from(price)
}

fn shares(quantity: u32) -> Quantity {
    Quantity::from(quantity)
}

// ---- Setting up and connecting ----

#[tokio::test]
async fn toss_rt_1_both_modes_can_listen_to_order_events() {
    let mut fixture = connected().await;
    let _updates = fixture.order_updates().await;

    let rest = FakeServer::start().await;
    rest.script([issued()]);
    let trading = trader(&rest).token_in_memory().build().await.unwrap();
    let builder = trading.realtime().url(fixture.ws.url()).timing(quick());
    let (realtime, _conn) = tokio::join!(builder.connect(), fixture.ws.accept());
    realtime.unwrap();
}

#[tokio::test]
async fn toss_rt_2_the_address_must_be_wss_or_loopback_ws() {
    assert_eq!(OFFICIAL_URL, "wss://openapi-ws.tossinvest.com/ws/v1");
    let rest = FakeServer::start().await;
    let toss = client(&rest).await;

    for bad in [
        "ws://example.com/ws/v1",
        "http://127.0.0.1:1/ws/v1",
        "https://openapi-ws.tossinvest.com/ws/v1",
        "wss://user:secret@127.0.0.1:1/ws/v1",
        "not a url",
        "wss://",
    ] {
        let error = toss.realtime().url(bad).connect().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Configuration, "{bad}");
        assert!(!error.to_string().contains("secret"), "{error}");
    }

    let ws = WsServer::start().await;
    let (realtime, _conn) = tokio::join!(toss.realtime().url(ws.url()).connect(), ws.accept());
    realtime.unwrap();
}

#[tokio::test]
async fn toss_rt_3_the_opening_carries_the_token_in_a_header() {
    let fixture = connected().await;

    let openings = fixture.ws.openings();
    let opening = openings.first().unwrap();
    assert_eq!(opening.authorization, Some(format!("Bearer {TOKEN}")));
    assert_eq!(
        opening.user_agent.as_deref(),
        Some(concat!("hoga-toss/", env!("CARGO_PKG_VERSION")))
    );
    assert_eq!(opening.target, "/ws/v1");
}

#[tokio::test]
async fn toss_rt_4_connecting_declares_nothing() {
    let mut fixture = connected().await;

    assert!(fixture.conn.quiet().await);
}

#[tokio::test]
async fn toss_rt_5_a_refused_opening_is_classified_by_its_status() {
    let rest = FakeServer::start().await;
    let toss = client(&rest).await;

    // A rejected token is reported, and the opening is tried once more with a new one.
    let ws = WsServer::start().await;
    ws.refuse(&[401]);
    let tokens = FakeTokens::new(&["old-token", "new-token"]);
    let builder = toss.realtime().url(ws.url()).tokens(tokens.clone());
    let (realtime, _conn) = tokio::join!(builder.connect(), ws.accept());
    realtime.unwrap();
    assert_eq!(tokens.rejected(), ["old-token"]);
    assert_eq!(ws.tokens(), ["old-token", "new-token"]);

    for (statuses, kind, status) in [
        (&[401_u16, 401][..], ErrorKind::Auth, Some(401)),
        (&[403][..], ErrorKind::Auth, Some(403)),
        (&[503][..], ErrorKind::Transport, Some(503)),
        (&[500][..], ErrorKind::Other, Some(500)),
    ] {
        let ws = WsServer::start().await;
        ws.refuse(statuses);
        let tokens = FakeTokens::new(&["first", "second", "third"]);
        let builder = toss.realtime().url(ws.url()).tokens(tokens);

        let error = builder.connect().await.unwrap_err();

        assert_eq!(error.kind(), kind, "{statuses:?}");
        assert_eq!(error.http_status(), status);
        assert_eq!(ws.openings().len(), statuses.len());
    }

    // Nothing listens at the address.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let error = toss
        .realtime()
        .url(format!("ws://{address}/ws/v1"))
        .connect()
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Transport);
}

#[tokio::test]
async fn toss_rt_6_the_connection_closes_when_every_handle_is_dropped() {
    let mut fixture = connected().await;
    let clone = fixture.realtime.clone();
    let trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    drop(fixture.realtime);
    drop(clone);
    // A subscription keeps the connection.
    fixture.conn.flush().await;

    drop(trades);
    fixture.conn.closed().await;
}

#[tokio::test]
async fn toss_rt_7_debug_shows_no_token_and_no_account() {
    let mut fixture = connected().await;
    let orders = fixture.realtime.orders(seq());
    let _updates = fixture.order_updates().await;

    let shown = format!(
        "{:?} {:?} {:?}",
        fixture.toss.realtime().url("wss://example.com/secret-path"),
        fixture.realtime,
        orders
    );

    assert!(shown.contains("items: 1"), "{shown}");
    for hidden in [TOKEN, "7654321", "secret-path", "Bearer"] {
        assert!(!shown.contains(hidden), "{hidden} was shown: {shown}");
    }
}

#[tokio::test]
async fn toss_rt_8_a_realtime_opens_one_connection() {
    let mut fixture = connected().await;
    let clone = fixture.realtime.clone();
    let _trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;
    let _updates = clone.orders(seq());

    assert!(!fixture.ws.anyone().await);
    assert_eq!(fixture.ws.openings().len(), 1);
}

// ---- Subscribing ----

#[tokio::test]
async fn toss_rt_10_a_subscription_outside_the_scope_sends_nothing() {
    let mut fixture = connected().await;
    let realtime = &fixture.realtime;

    let unsupported = [
        realtime.trades_on(&[samsung()], Venue::Krx).await.err(),
        realtime.trades_on(&[samsung()], Venue::Nxt).await.err(),
        realtime
            .order_books_on(&[samsung()], Venue::Krx)
            .await
            .err(),
    ];
    for error in unsupported {
        assert_eq!(error.unwrap().kind(), ErrorKind::Unsupported);
    }
    let invalid = [
        realtime.trades(&[]).await.err(),
        realtime.order_books(&[]).await.err(),
        realtime
            .trades(&[samsung(), hynix(), samsung()])
            .await
            .err(),
    ];
    for error in invalid {
        assert_eq!(error.unwrap().kind(), ErrorKind::InvalidRequest);
    }

    assert!(fixture.conn.quiet().await);
}

#[tokio::test]
async fn toss_rt_11_two_subscriptions_share_one_item() {
    let mut fixture = connected().await;
    let mut first = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    // The item is already subscribed, so nothing is declared.
    let mut second = fixture.realtime.trades(&[samsung()]).await.unwrap();
    assert!(fixture.conn.flush().await.is_empty());

    fixture
        .conn
        .json(&trade_frame("005930", "72000", "3"))
        .await;
    assert_eq!(data(&mut first).await.price, won(72_000));
    assert_eq!(data(&mut second).await.price, won(72_000));
}

#[tokio::test]
async fn toss_rt_12_a_declaration_is_the_whole_set() {
    let mut fixture = connected().await;
    let _trades = fixture
        .trades(
            &[samsung(), hynix()],
            &["trade:kr:000660", "trade:kr:005930"],
        )
        .await;
    let _books = fixture
        .order_books(
            &[samsung()],
            &["orderbook:kr:005930", "trade:kr:000660", "trade:kr:005930"],
        )
        .await;

    let orders = fixture.realtime.orders(seq());
    let (updates, text) = tokio::join!(orders.order_updates(), async {
        let text = fixture.conn.text().await;
        let declared: Value = serde_json::from_str(&text).unwrap();
        let id = declared[0]["id"].as_str().unwrap().to_owned();
        fixture
            .conn
            .json(&json!({"type": "subscriptions", "id": id, "subscribed": [], "rejected": []}))
            .await;
        text
    });
    let _updates = updates.unwrap();

    let declared: Value = serde_json::from_str(&text).unwrap();
    let id = declared[0]["id"].clone();
    assert!(id.is_string());
    assert_eq!(
        declared,
        json!([
            {"id": id},
            {"type": "trade:kr", "codes": ["000660", "005930"]},
            {"type": "orderbook:kr", "codes": ["005930"]},
            // An account sequence, written as a string.
            {"type": "personal:order", "codes": ["7654321"]}
        ])
    );
}

#[tokio::test]
async fn toss_rt_13_a_subscription_returns_with_the_answer_to_its_declaration() {
    let mut fixture = connected().await;
    let realtime = fixture.realtime.clone();
    let symbols = [samsung()];
    let mut subscribing = std::pin::pin!(realtime.trades(&symbols));

    let declared = tokio::select! {
        _ = &mut subscribing => panic!("returned before the declaration was answered"),
        declared = fixture.conn.declaration() => declared,
    };
    // The answer to another declaration is not this one's.
    fixture
        .conn
        .json(&json!({"type": "subscriptions", "id": "someone-else", "subscribed": ["trade:kr:005930"], "rejected": []}))
        .await;
    tokio::select! {
        _ = &mut subscribing => panic!("returned on the answer to another declaration"),
        _ = fixture.conn.flush() => {}
    }

    fixture.conn.answer(&declared, &[]).await;
    let _trades = tokio::time::timeout(SOON, subscribing)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn toss_rt_14_a_rejected_item_fails_the_call_and_leaves_the_set() {
    let mut fixture = connected().await;
    let _kept = fixture.trades(&[hynix()], &["trade:kr:000660"]).await;
    let missing = Symbol::kr("999999").unwrap();

    // One of the two new items is rejected: the call fails, and the other goes out again.
    let symbols = [samsung(), missing];
    let (result, _) = tokio::join!(fixture.realtime.trades(&symbols), async {
        let declared = fixture.conn.declaration().await;
        assert_eq!(
            declared.topics,
            topics(&["trade:kr:000660", "trade:kr:005930", "trade:kr:999999"])
        );
        fixture
            .conn
            .answer(&declared, &[("trade:kr:999999", "stock-not-found")])
            .await;
    });
    let error = result.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    let broker = error.broker().unwrap();
    assert_eq!(broker.code(), "stock-not-found");
    assert_eq!(broker.message(), "거부된 항목입니다");
    fixture.conn.accept(&["trade:kr:000660"]).await;

    for (code, kind) in [
        ("account-not-found", ErrorKind::NotFound),
        ("symbol-market-mismatch", ErrorKind::InvalidRequest),
        ("a-code-added-later", ErrorKind::Other),
    ] {
        let symbols = [samsung()];
        let (result, _) = tokio::join!(fixture.realtime.trades(&symbols), async {
            let declared = fixture.conn.declaration().await;
            fixture
                .conn
                .answer(&declared, &[("trade:kr:005930", code)])
                .await;
        });
        let error = result.unwrap_err();
        assert_eq!(error.kind(), kind, "{code}");
        assert_eq!(error.broker().unwrap().code(), code);
        // The set is back to what the server holds, so nothing more is declared.
        assert!(fixture.conn.flush().await.is_empty());
    }
}

#[tokio::test]
async fn toss_rt_15_a_refused_declaration_leaves_the_previous_set() {
    let mut fixture = connected().await;
    let mut kept = fixture.trades(&[hynix()], &["trade:kr:000660"]).await;

    for (code, kind) in [
        ("too-many-topics", ErrorKind::InvalidRequest),
        ("too-many", ErrorKind::InvalidRequest),
        ("rate-limit-exceeded", ErrorKind::RateLimited),
        ("internal-error", ErrorKind::Other),
    ] {
        let symbols = [samsung()];
        let (result, _) = tokio::join!(fixture.realtime.trades(&symbols), async {
            let declared = fixture.conn.declaration().await;
            fixture
                .conn
                .json(&error_frame(code, declared.id.as_deref()))
                .await;
        });
        let error = result.unwrap_err();
        assert_eq!(error.kind(), kind, "{code}");
        assert_eq!(error.broker().unwrap().code(), code);
        // hoga's set matches the server's again: nothing is declared.
        assert!(fixture.conn.flush().await.is_empty());
    }

    fixture
        .conn
        .json(&trade_frame("000660", "180000", "1"))
        .await;
    assert_eq!(data(&mut kept).await.price, won(180_000));
    // The next declaration holds what is alive, without the refused item.
    let _books = fixture
        .order_books(&[hynix()], &["orderbook:kr:000660", "trade:kr:000660"])
        .await;
}

#[tokio::test]
async fn toss_rt_16_a_set_of_more_than_100_items_is_not_declared() {
    let mut fixture = connected().await;
    let symbols: Vec<Symbol> = (1..=MAX_ITEMS)
        .map(|n| Symbol::kr(&format!("{n:06}")).unwrap())
        .collect();
    let expected: Vec<String> = symbols
        .iter()
        .map(|symbol| format!("trade:kr:{}", symbol.code()))
        .collect();
    let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
    let _full = fixture.trades(&symbols, &expected).await;

    let trades = fixture.realtime.trades(&[samsung()]).await.unwrap_err();
    let books = fixture
        .realtime
        .order_books(&[samsung()])
        .await
        .unwrap_err();
    let orders = fixture.realtime.orders(seq());
    let updates = orders.order_updates().await.unwrap_err();

    for error in [trades, books, updates] {
        assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    }
    assert!(fixture.conn.quiet().await);
    // An item that is already in the set takes no new place.
    let _shared = fixture
        .realtime
        .trades(&[Symbol::kr("000001").unwrap()])
        .await
        .unwrap();
}

#[tokio::test]
async fn toss_rt_17_declarations_go_one_at_a_time_and_merge() {
    let mut fixture = connected_with(|builder| {
        builder.timing(Timing {
            pace: Duration::from_millis(200),
            ..quick()
        })
    })
    .await;
    let realtime = fixture.realtime.clone();
    let (samsung, hynix) = ([samsung()], [hynix()]);
    let first = realtime.trades(&samsung);
    let second = realtime.trades(&hynix);
    let third = realtime.order_books(&samsung);

    let server = async {
        let one = fixture.conn.declaration().await;
        let sent = tokio::time::Instant::now();
        assert_eq!(one.topics, topics(&["trade:kr:005930"]));
        // The other two calls wait: nothing is declared until the first is answered.
        assert!(fixture.conn.quiet().await);
        fixture.conn.answer(&one, &[]).await;
        let two = fixture.conn.declaration().await;
        assert!(sent.elapsed() >= Duration::from_millis(200));
        assert_eq!(
            two.topics,
            topics(&["orderbook:kr:005930", "trade:kr:000660", "trade:kr:005930"])
        );
        assert_ne!(one.id, two.id);
        fixture.conn.answer(&two, &[]).await;
    };
    let (first, second, third, ()) = tokio::join!(first, second, third, server);

    let _kept = (first.unwrap(), second.unwrap(), third.unwrap());
    assert!(fixture.conn.quiet().await);
}

#[tokio::test]
async fn toss_rt_18_an_unanswered_declaration_loses_the_connection() {
    let mut fixture = connected().await;

    let symbols = [samsung()];
    let (result, _) = tokio::join!(
        fixture.realtime.trades(&symbols),
        fixture.conn.declaration()
    );

    assert_eq!(result.unwrap_err().kind(), ErrorKind::Transport);
    // hoga reconnects, with nothing to declare.
    let mut again = fixture.ws.accept().await;
    assert!(again.quiet().await);
}

#[tokio::test]
async fn toss_rt_19_dropping_a_subscription_takes_its_items_out() {
    let mut fixture = connected().await;
    let both = fixture
        .trades(
            &[samsung(), hynix()],
            &["trade:kr:000660", "trade:kr:005930"],
        )
        .await;
    let shared = fixture.realtime.trades(&[hynix()]).await.unwrap();

    drop(both);
    // The item another subscription uses stays.
    fixture.conn.accept(&["trade:kr:000660"]).await;

    drop(shared);
    // Nothing is left: an empty array, which nobody waits on.
    assert_eq!(fixture.conn.text().await, "[]");
    assert!(fixture.conn.quiet().await);
}

#[tokio::test]
async fn toss_rt_20_a_dropped_call_leaves_the_set_as_it_was() {
    let mut fixture = connected().await;
    let realtime = fixture.realtime.clone();

    let declared = {
        let symbols = [samsung()];
        let mut subscribing = std::pin::pin!(realtime.trades(&symbols));
        tokio::select! {
            _ = &mut subscribing => panic!("returned before the declaration was answered"),
            declared = fixture.conn.declaration() => declared,
        }
    };
    fixture.conn.answer(&declared, &[]).await;

    assert_eq!(fixture.conn.text().await, "[]");
    assert_eq!(format!("{realtime:?}").matches("items: 0").count(), 1);
}

#[tokio::test]
async fn toss_rt_21_subscribing_while_the_connection_is_down_fails_at_once() {
    let mut fixture = connected_with(|builder| {
        builder.timing(Timing {
            backoff: Duration::from_secs(30),
            backoff_max: Duration::from_secs(30),
            ..quick()
        })
    })
    .await;
    // The first attempt to reconnect is refused; the next is 30 seconds away.
    fixture.ws.refuse(&[503]);
    fixture.conn.0.close(None).await.unwrap();
    tokio::time::timeout(SOON, async {
        while fixture.ws.openings().len() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();

    let started = tokio::time::Instant::now();
    let error = fixture.realtime.trades(&[samsung()]).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Transport);
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn toss_rt_22_each_subscription_of_an_account_receives_every_event() {
    let mut fixture = connected().await;
    let orders = fixture.realtime.orders(seq());
    // Making the handle sends nothing.
    assert!(fixture.conn.quiet().await);

    let mut first = fixture.order_updates().await;
    let mut second = orders.order_updates().await.unwrap();
    assert!(fixture.conn.flush().await.is_empty());

    let pending = order_data("PENDING", "PENDING", 10, 0, None);
    fixture.conn.json(&order_frame(&pending)).await;
    for updates in [&mut first, &mut second] {
        let update = data(updates).await;
        assert_eq!(update.order_number, ORDER_ID);
    }
}

// ---- Receiving ----

#[tokio::test]
async fn toss_rt_30_frames_hoga_does_not_know_are_counted_and_skipped() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    fixture
        .conn
        .send(r#"{"type":"a-type-added-later","x":1}"#)
        .await;
    fixture.conn.send("not json").await;
    fixture.conn.send("[1,2,3]").await;
    fixture.conn.send(r#"{"topic":"trade:kr:005930"}"#).await;
    fixture
        .conn
        .0
        .send(Message::Binary(vec![1, 2, 3].into()))
        .await
        .unwrap();
    fixture.conn.send(r#"{"type":"pong"}"#).await;
    fixture
        .conn
        .json(&trade_frame("005930", "72000", "3"))
        .await;

    assert_eq!(data(&mut trades).await.price, won(72_000));
    let shown = format!("{:?}", fixture.realtime);
    assert!(shown.contains("skipped_frames: 5"), "{shown}");
}

#[tokio::test]
async fn toss_rt_31_data_is_routed_by_topic() {
    let mut fixture = connected().await;
    let mut samsung_trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;
    let mut hynix_books = fixture
        .order_books(&[hynix()], &["orderbook:kr:000660", "trade:kr:005930"])
        .await;

    // Topics nobody subscribed to, here and of another market.
    fixture
        .conn
        .json(&trade_frame("000660", "180000", "1"))
        .await;
    fixture.conn.json(&book_frame("005930", 72_100)).await;
    let mut other = trade_frame("AAPL", "243", "8");
    other["topic"] = "trade:us:AAPL".into();
    fixture.conn.json(&other).await;
    fixture.conn.json(&book_frame("000660", 180_100)).await;
    fixture
        .conn
        .json(&trade_frame("005930", "72000", "3"))
        .await;

    assert_eq!(data(&mut samsung_trades).await.symbol, samsung());
    assert_eq!(data(&mut hynix_books).await.symbol, hynix());
    fixture.conn.flush().await;
    drop(fixture.realtime);
    drop(samsung_trades);
    let shown = format!("{hynix_books:?}");
    assert!(!shown.contains("Gap"), "{shown}");
}

#[tokio::test]
async fn toss_rt_32_a_trade_holds_the_time_the_price_and_the_quantity() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    fixture
        .conn
        .json(&trade_frame("005930", "72000", "3"))
        .await;

    let trade = data(&mut trades).await;
    assert_eq!(
        trade,
        Trade::new(
            samsung(),
            QuoteSource::Consolidated,
            kst::instant("2026-12-30T09:30:00.123+09:00").unwrap(),
            won(72_000),
            shares(3),
        )
    );
    assert_eq!(trade.venue, None);
    assert_eq!(trade.side, None);
    assert_eq!(trade.change, None);
    assert_eq!(trade.change_rate, None);
    assert_eq!(trade.volume, None);
    assert_eq!(trade.turnover, None);
}

#[tokio::test]
async fn toss_rt_33_an_order_book_frame_is_a_whole_book() {
    let mut fixture = connected().await;
    let mut books = fixture
        .order_books(&[samsung()], &["orderbook:kr:005930"])
        .await;

    fixture.conn.json(&book_frame("005930", 72_100)).await;
    fixture.conn.json(&book_frame("005930", 72_200)).await;

    assert_eq!(
        data(&mut books).await,
        OrderBook::new(
            samsung(),
            QuoteSource::Consolidated,
            vec![
                Level::new(won(72_100), shares(5)),
                Level::new(won(72_200), shares(7))
            ],
            vec![Level::new(won(72_000), shares(10))],
        )
    );
    let second = data(&mut books).await;
    assert_eq!(second.asks.first().unwrap().price, won(72_200));
    assert_eq!(second.total_ask_quantity, None);
}

#[tokio::test]
async fn toss_rt_34_data_that_cannot_be_read_is_a_gap() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;
    let mut others = fixture
        .trades(&[hynix()], &["trade:kr:000660", "trade:kr:005930"])
        .await;

    let mut dollars = trade_frame("005930", "72000", "3");
    dollars["data"]["currency"] = "USD".into();
    fixture.conn.json(&dollars).await;
    fixture
        .conn
        .json(&trade_frame("005930", "72000.5", "3"))
        .await;
    let mut timeless = trade_frame("005930", "72000", "3");
    timeless["data"]["timestamp"] = Value::Null;
    fixture.conn.json(&timeless).await;
    fixture
        .conn
        .send(r#"{"type":"message","topic":"trade:kr:005930"}"#)
        .await;
    fixture
        .conn
        .json(&trade_frame("005930", "72100", "1"))
        .await;
    fixture
        .conn
        .json(&trade_frame("000660", "180000", "1"))
        .await;

    // Everything has been taken in before the consumer reads.
    fixture.conn.flush().await;
    assert_eq!(gap(&mut trades).await, Gap::Unreadable { count: 4 });
    assert_eq!(data(&mut trades).await.price, won(72_100));
    // A subscription of another topic missed nothing.
    assert_eq!(data(&mut others).await.price, won(180_000));
}

#[tokio::test]
async fn toss_rt_35_updates_of_a_topic_keep_their_order() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    for price in [72_000_u32, 72_100, 72_000, 71_900] {
        fixture
            .conn
            .json(&trade_frame("005930", &price.to_string(), "1"))
            .await;
    }

    for price in [72_000, 72_100, 72_000, 71_900] {
        assert_eq!(data(&mut trades).await.price, won(price));
    }
}

#[tokio::test]
async fn toss_rt_36_an_error_about_the_connection_is_logged_by_code() {
    let (log, _guard) = capture_log();
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    fixture
        .conn
        .json(&error_frame("internal-error", None))
        .await;
    fixture
        .conn
        .json(&trade_frame("005930", "72000", "3"))
        .await;

    // The connection goes on.
    assert_eq!(data(&mut trades).await.price, won(72_000));
    assert!(!fixture.ws.anyone().await);
    let text = log.text();
    assert!(
        text.contains("WARN") && text.contains("internal-error"),
        "{text}"
    );
    assert!(!text.contains("서버가 보낸 문장"), "{text}");
}

#[tokio::test]
async fn toss_rt_37_an_answer_nobody_waits_for_is_skipped() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    fixture
        .conn
        .json(&json!({"type": "subscriptions", "id": "stale", "subscribed": [],
            "rejected": [{"target": "trade:kr:005930", "code": "stock-not-found", "message": "m"}]}))
        .await;
    fixture
        .conn
        .json(&json!({"type": "subscriptions", "subscribed": [], "rejected": []}))
        .await;
    fixture
        .conn
        .json(&error_frame("too-many", Some("stale")))
        .await;
    fixture
        .conn
        .json(&trade_frame("005930", "72000", "3"))
        .await;

    assert_eq!(data(&mut trades).await.price, won(72_000));
    assert!(fixture.conn.flush().await.is_empty());
}

#[tokio::test]
async fn toss_rt_38_nothing_of_a_frame_is_logged() {
    let (log, _guard) = capture_log();
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;
    let mut updates = fixture.order_updates().await;

    fixture
        .conn
        .json(&trade_frame("005930", "72000", "3"))
        .await;
    fixture
        .conn
        .json(&trade_frame("005930", "not-a-price-31337", "3"))
        .await;
    let filled = order_data("FILL", "FILLED", 10, 10, Some(699_500));
    fixture.conn.json(&order_frame(&filled)).await;
    fixture.conn.send("unknown frame with 424242 in it").await;
    data(&mut trades).await;
    data(&mut updates).await;
    fixture.conn.flush().await;

    let text = log.text();
    for part in [
        "72000", "31337", "424242", "699500", "69950", ORDER_ID, "7654321", "005930", TOKEN,
    ] {
        assert!(!text.contains(part), "{part} was logged: {text}");
    }
}

#[tokio::test]
async fn toss_rt_39_a_slow_consumer_loses_the_oldest_updates() {
    let mut fixture = connected_with(|builder| builder.buffer(NonZeroUsize::new(2).unwrap())).await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    for price in [72_000_u32, 72_100, 72_200, 72_300] {
        fixture
            .conn
            .json(&trade_frame("005930", &price.to_string(), "1"))
            .await;
    }
    fixture.conn.flush().await;

    assert_eq!(gap(&mut trades).await, Gap::Dropped { count: 2 });
    assert_eq!(data(&mut trades).await.price, won(72_200));
    assert_eq!(data(&mut trades).await.price, won(72_300));
}

// ---- Keeping the connection ----

#[tokio::test]
async fn toss_rt_40_a_ping_follows_the_last_frame_hoga_sent() {
    let mut fixture = connected_with(|builder| {
        builder.timing(Timing {
            ping: Duration::from_millis(200),
            ..quick()
        })
    })
    .await;
    let connected = tokio::time::Instant::now();

    assert_eq!(fixture.conn.text().await, "PING");
    assert!(connected.elapsed() >= Duration::from_millis(150));
    fixture.conn.send(r#"{"type":"pong"}"#).await;

    // A declaration is a frame hoga sent: the next ping counts from it. Frames the server
    // sends do not put it off.
    let _trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;
    let declared = tokio::time::Instant::now();
    fixture
        .conn
        .json(&trade_frame("005930", "72000", "3"))
        .await;
    assert_eq!(fixture.conn.text().await, "PING");
    let waited = declared.elapsed();
    assert!(
        waited >= Duration::from_millis(150) && waited < Duration::from_millis(1500),
        "{waited:?}"
    );
}

#[tokio::test]
async fn toss_rt_41_a_silent_connection_is_lost() {
    let mut fixture = connected_with(|builder| {
        builder.timing(Timing {
            idle: Duration::from_millis(200),
            ..quick()
        })
    })
    .await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    // The server says nothing more. hoga opens a new connection and declares the set.
    let mut again = fixture.ws.accept().await;
    again.accept(&["trade:kr:005930"]).await;

    assert_eq!(gap(&mut trades).await, Gap::Reconnected);
}

#[tokio::test]
async fn toss_rt_42_a_close_frame_is_a_loss_of_the_connection() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;
    // A WebSocket ping is answered with a pong.
    fixture.conn.flush().await;

    fixture.conn.0.close(None).await.unwrap();

    let mut again = fixture.ws.accept().await;
    again.accept(&["trade:kr:005930"]).await;
    assert_eq!(gap(&mut trades).await, Gap::Reconnected);

    // So is the end of the stream without a close frame.
    drop(again);
    let mut third = fixture.ws.accept().await;
    third.accept(&["trade:kr:005930"]).await;
}

#[tokio::test]
async fn toss_rt_43_reconnecting_goes_on_until_it_succeeds() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    fixture.ws.refuse(&[503, 500, 503]);
    let lost = tokio::time::Instant::now();
    drop(fixture.conn);

    let mut again = fixture.ws.accept().await;
    again.accept(&["trade:kr:005930"]).await;
    assert_eq!(gap(&mut trades).await, Gap::Reconnected);
    // The first attempt is made at once and the next ones wait: 20 ms, then 40 ms twice.
    assert_eq!(fixture.ws.openings().len(), 5);
    assert!(
        lost.elapsed() >= Duration::from_millis(60),
        "{:?}",
        lost.elapsed()
    );
}

#[tokio::test]
async fn toss_rt_44_a_reconnection_declares_the_whole_set_once() {
    let mut fixture = connected().await;
    let mut trades = fixture
        .trades(
            &[samsung(), hynix()],
            &["trade:kr:000660", "trade:kr:005930"],
        )
        .await;
    let mut books = fixture
        .order_books(
            &[samsung()],
            &["orderbook:kr:005930", "trade:kr:000660", "trade:kr:005930"],
        )
        .await;
    let mut updates = fixture.order_updates().await;

    drop(fixture.conn);
    let mut again = fixture.ws.accept().await;
    let declared = again.declaration().await;
    assert_eq!(
        declared.topics,
        topics(&[
            "orderbook:kr:005930",
            "personal:order:7654321",
            "trade:kr:000660",
            "trade:kr:005930"
        ])
    );
    // The server no longer has one of the symbols, and no longer serves the account.
    again
        .answer(
            &declared,
            &[
                ("trade:kr:000660", "stock-not-found"),
                ("personal:order:7654321", "account-not-found"),
            ],
        )
        .await;

    // The subscriptions of the rejected items end with the server's error.
    let error = next(&mut trades).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(error.broker().unwrap().code(), "stock-not-found");
    let error = next(&mut updates).await.unwrap_err();
    assert_eq!(error.broker().unwrap().code(), "account-not-found");
    // What was accepted for the ended subscription goes out with the next declaration, and
    // the reconnection is complete when the server holds exactly the set.
    again.accept(&["orderbook:kr:005930"]).await;
    assert_eq!(gap(&mut books).await, Gap::Reconnected);
    assert_eq!(fixture.ws.openings().len(), 2);
}

#[tokio::test]
async fn toss_rt_45_every_subscription_learns_of_a_reconnection() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;
    let mut updates = fixture.order_updates().await;

    drop(fixture.conn);
    let mut again = fixture.ws.accept().await;
    again
        .accept(&["personal:order:7654321", "trade:kr:005930"])
        .await;
    again.json(&trade_frame("005930", "72000", "3")).await;

    assert_eq!(gap(&mut trades).await, Gap::Reconnected);
    assert_eq!(data(&mut trades).await.price, won(72_000));
    assert_eq!(gap(&mut updates).await, Gap::Reconnected);
}

#[tokio::test]
async fn toss_rt_46_a_forbidden_reconnection_ends_the_connection() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    fixture.ws.refuse(&[403]);
    drop(fixture.conn);

    let error = next(&mut trades).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Auth);
    assert_eq!(error.http_status(), Some(403));
    assert!(
        tokio::time::timeout(SOON, trades.next())
            .await
            .unwrap()
            .is_none()
    );
    // It is not tried again, and a later call gets the same error.
    assert!(!fixture.ws.anyone().await);
    let later = fixture.realtime.trades(&[hynix()]).await.unwrap_err();
    assert_eq!(later.kind(), ErrorKind::Auth);
    assert_eq!(fixture.ws.openings().len(), 2);
}

// ---- The token ----

/// A connection that takes its tokens from a list the test controls.
async fn connected_with_tokens(tokens: &[&str]) -> (Fixture, Arc<FakeTokens>) {
    let tokens = FakeTokens::new(tokens);
    let source = tokens.clone();
    let fixture = connected_with(move |builder| builder.tokens(source)).await;
    (fixture, tokens)
}

#[tokio::test]
async fn toss_rt_50_a_revoked_token_is_reported_and_the_connection_reopened() {
    let (mut fixture, tokens) = connected_with_tokens(&["old-token", "new-token"]).await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    fixture.conn.json(&error_frame("auth-revoked", None)).await;

    let mut again = fixture.ws.accept().await;
    again.accept(&["trade:kr:005930"]).await;
    assert_eq!(gap(&mut trades).await, Gap::Reconnected);
    assert_eq!(tokens.rejected(), ["old-token"]);
    assert_eq!(fixture.ws.tokens(), ["old-token", "new-token"]);
}

#[tokio::test]
async fn toss_rt_51_a_replaced_token_reopens_the_connection_with_the_new_one() {
    let (mut fixture, tokens) = connected_with_tokens(&["old-token"]).await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    // The client refreshed its token: the new one is current, and the server revokes the
    // connection opened with the old one.
    tokens
        .usable
        .lock()
        .unwrap()
        .push_front("new-token".to_owned());
    fixture.conn.json(&error_frame("auth-revoked", None)).await;

    let mut again = fixture.ws.accept().await;
    again.accept(&["trade:kr:005930"]).await;
    assert_eq!(gap(&mut trades).await, Gap::Reconnected);
    // Only the token the connection was opened with is reported; the newer one stays.
    assert_eq!(tokens.rejected(), ["old-token"]);
    assert_eq!(fixture.ws.tokens(), ["old-token", "new-token"]);
    assert_eq!(
        tokens.usable.lock().unwrap().front().map(String::as_str),
        Some("new-token")
    );
}

#[tokio::test]
async fn toss_rt_52_the_connection_uses_the_token_the_client_has() {
    let rest = FakeServer::start().await;
    let ws = WsServer::start().await;
    let toss = client(&rest).await;
    let issued_before = rest.requests().len();

    let builder = toss.realtime().url(ws.url()).timing(quick());
    let (realtime, conn) = tokio::join!(builder.connect(), ws.accept());
    let _realtime = realtime.unwrap();
    drop(conn);
    let _again = ws.accept().await;

    // Opening and reopening asked for no token of their own.
    assert_eq!(rest.requests().len(), issued_before);
    assert_eq!(ws.tokens(), [TOKEN, TOKEN]);
}

#[tokio::test]
async fn toss_rt_53_a_server_shutdown_reconnects_with_the_same_token() {
    let (mut fixture, tokens) = connected_with_tokens(&["the-token"]).await;
    let mut trades = fixture.trades(&[samsung()], &["trade:kr:005930"]).await;

    fixture
        .conn
        .json(&error_frame("server-shutdown", None))
        .await;

    let mut again = fixture.ws.accept().await;
    again.accept(&["trade:kr:005930"]).await;
    assert_eq!(gap(&mut trades).await, Gap::Reconnected);
    assert!(tokens.rejected().is_empty());
    assert_eq!(fixture.ws.tokens(), ["the-token", "the-token"]);
}

// ---- Order events ----

fn update(fills: &mut Fills, data: &Value) -> OrderUpdate {
    match fills.event(data) {
        Event::Update(update) => *update,
        Event::Nothing => panic!("nothing was delivered for {data}"),
        Event::Unreadable => panic!("unreadable: {data}"),
    }
}

#[tokio::test]
async fn toss_rt_60_an_order_that_is_not_in_won_is_skipped_without_a_gap() {
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;
    let mut dollars = order_data("PENDING", "PENDING", 10, 0, None);
    dollars["order"]["currency"] = "USD".into();
    dollars["order"]["symbol"] = "AAPL".into();
    dollars["order"]["price"] = "100.5".into();

    fixture.conn.json(&order_frame(&dollars)).await;
    let pending = order_data("PENDING", "PENDING", 10, 0, None);
    fixture.conn.json(&order_frame(&pending)).await;

    // The first thing to arrive is the won order: no gap before it.
    assert_eq!(data(&mut updates).await.symbol, samsung());
}

#[test]
fn toss_rt_61_an_update_describes_the_order() {
    let mut fills = Fills::default();

    let partial = update(
        &mut fills,
        &order_data("PARTIAL_FILL", "PARTIAL_FILLED", 10, 4, Some(279_600)),
    );

    assert_eq!(partial.order_number, ORDER_ID);
    assert_eq!(partial.original, None);
    assert_eq!(partial.symbol, samsung());
    assert_eq!(partial.side, Side::Buy);
    assert_eq!(partial.order_quantity, shares(10));
    assert_eq!(partial.time, None);
    assert_eq!(partial.account, None);
    assert_eq!(partial.branch, None);
    assert_eq!(partial.open_quantity, Some(shares(6)));
    assert_eq!(partial.filled_quantity, Some(shares(4)));

    for (status, open) in [
        ("PENDING", 6),
        ("PENDING_CANCEL", 6),
        ("PENDING_REPLACE", 6),
        ("CANCELED", 0),
        ("REPLACED", 0),
        ("A_STATUS_ADDED_LATER", 0),
    ] {
        let seen = update(
            &mut Fills::default(),
            &order_data("REJECTED", status, 10, 4, None),
        );
        assert_eq!(seen.open_quantity, Some(shares(open)), "{status}");
    }
    let mut sell = order_data("PENDING", "PENDING", 10, 0, None);
    sell["order"]["side"] = "SELL".into();
    assert_eq!(update(&mut Fills::default(), &sell).side, Side::Sell);
}

#[test]
fn toss_rt_62_the_event_decides_the_kind_and_what_happened() {
    let price = Some(won(70_000));
    let cases = [
        (
            "PENDING",
            "PENDING",
            OrderKind::New,
            OrderEvent::Accepted {
                quantity: shares(10),
                price,
            },
        ),
        (
            "CANCELING",
            "PENDING_CANCEL",
            OrderKind::Cancel,
            OrderEvent::Accepted {
                quantity: shares(6),
                price: None,
            },
        ),
        (
            "CANCELED",
            "CANCELED",
            OrderKind::Cancel,
            OrderEvent::Confirmed {
                quantity: shares(6),
                price: None,
            },
        ),
        (
            "REPLACING",
            "PENDING_REPLACE",
            OrderKind::Amend,
            OrderEvent::Accepted {
                quantity: shares(6),
                price,
            },
        ),
        (
            "REPLACED",
            "REPLACED",
            OrderKind::Amend,
            OrderEvent::Confirmed {
                quantity: shares(6),
                price,
            },
        ),
        ("REJECTED", "REJECTED", OrderKind::New, OrderEvent::Rejected),
        (
            "CANCEL_REJECTED",
            "PARTIAL_FILLED",
            OrderKind::Cancel,
            OrderEvent::Rejected,
        ),
        (
            "REPLACE_REJECTED",
            "PARTIAL_FILLED",
            OrderKind::Amend,
            OrderEvent::Rejected,
        ),
    ];
    for (event, status, kind, expected) in cases {
        // Four of the ten shares were filled earlier, apart from the new order.
        let filled = if event == "PENDING" { 0 } else { 4 };
        let amount = (filled > 0).then_some(279_600);
        let seen = update(
            &mut Fills::default(),
            &order_data(event, status, 10, filled, amount),
        );
        assert_eq!(seen.kind, kind, "{event}");
        assert_eq!(seen.event, expected, "{event}");
    }

    for (event, status, filled, amount) in [
        ("PARTIAL_FILL", "PARTIAL_FILLED", 4, 279_600),
        ("FILL", "FILLED", 10, 699_000),
    ] {
        let seen = update(
            &mut Fills::default(),
            &order_data(event, status, 10, filled, Some(amount)),
        );
        assert_eq!(seen.kind, OrderKind::New);
        assert_eq!(
            seen.event,
            OrderEvent::Filled {
                quantity: shares(filled),
                price: won(69_900)
            }
        );
    }

    let mut market = order_data("PENDING", "PENDING", 10, 0, None);
    market["order"]["price"] = Value::Null;
    assert_eq!(
        update(&mut Fills::default(), &market).event,
        OrderEvent::Accepted {
            quantity: shares(10),
            price: None
        }
    );
}

#[tokio::test]
async fn toss_rt_63_an_event_hoga_does_not_know_is_a_gap() {
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;

    let later = order_data("AN_EVENT_ADDED_LATER", "PENDING", 10, 0, None);
    fixture.conn.json(&order_frame(&later)).await;
    let mut broken = order_data("PENDING", "PENDING", 10, 0, None);
    broken["order"]["quantity"] = "ten".into();
    fixture.conn.json(&order_frame(&broken)).await;
    fixture
        .conn
        .json(&order_frame(&json!({"event": "PENDING"})))
        .await;
    let pending = order_data("PENDING", "PENDING", 10, 0, None);
    fixture.conn.json(&order_frame(&pending)).await;

    // Everything has been taken in before the consumer reads.
    fixture.conn.flush().await;
    assert_eq!(gap(&mut updates).await, Gap::Unreadable { count: 3 });
    assert_eq!(data(&mut updates).await.kind, OrderKind::New);
}

#[test]
fn toss_rt_64_a_fill_is_the_difference_between_two_snapshots() {
    let mut fills = Fills::default();
    update(&mut fills, &order_data("PENDING", "PENDING", 10, 0, None));

    // 4 shares at 69,900, then 3 at 70,000, then 3 at 69,800.
    let steps = [
        ("PARTIAL_FILL", "PARTIAL_FILLED", 4, 279_600, 4, 69_900),
        ("PARTIAL_FILL", "PARTIAL_FILLED", 7, 489_600, 3, 70_000),
        ("FILL", "FILLED", 10, 699_000, 3, 69_800),
    ];
    for (event, status, filled, amount, quantity, price) in steps {
        let seen = update(
            &mut fills,
            &order_data(event, status, 10, filled, Some(amount)),
        );
        assert_eq!(
            seen.event,
            OrderEvent::Filled {
                quantity: shares(quantity),
                price: won(price)
            },
            "{filled}"
        );
        assert_eq!(seen.filled_quantity, Some(shares(filled)));
    }

    // An order not seen before starts from zero.
    let mut other = order_data("FILL", "FILLED", 10, 10, Some(699_000));
    other["order"]["orderId"] = "another-order".into();
    assert_eq!(
        update(&mut fills, &other).event,
        OrderEvent::Filled {
            quantity: shares(10),
            price: won(69_900)
        }
    );
}

#[test]
fn toss_rt_65_a_fill_event_without_a_new_fill_delivers_nothing() {
    let mut fills = Fills::default();
    let partial = order_data("PARTIAL_FILL", "PARTIAL_FILLED", 10, 4, Some(279_600));
    update(&mut fills, &partial);

    // The same snapshot again, and one with less filled than before.
    assert!(matches!(fills.event(&partial), Event::Nothing));
    let less = order_data("PARTIAL_FILL", "PARTIAL_FILLED", 10, 3, Some(209_700));
    assert!(matches!(fills.event(&less), Event::Nothing));

    // Without an amount, or with one that gives no whole price, the average is the price.
    for amount in [None, Some(279_601)] {
        let seen = update(
            &mut Fills::default(),
            &order_data("PARTIAL_FILL", "PARTIAL_FILLED", 10, 4, amount),
        );
        assert_eq!(
            seen.event,
            OrderEvent::Filled {
                quantity: shares(4),
                price: won(69_950)
            }
        );
    }
    // With neither, the event cannot be read.
    let mut bare = order_data("PARTIAL_FILL", "PARTIAL_FILLED", 10, 4, None);
    bare["order"]["execution"]["averageFilledPrice"] = Value::Null;
    assert!(matches!(Fills::default().event(&bare), Event::Unreadable));
}

#[tokio::test]
async fn toss_rt_66_the_totals_are_forgotten_with_the_order_and_the_connection() {
    // An order that ended is forgotten.
    let mut fills = Fills::default();
    update(
        &mut fills,
        &order_data("PARTIAL_FILL", "PARTIAL_FILLED", 10, 4, Some(279_600)),
    );
    assert_eq!(fills.len(), 1);
    for (event, status) in [
        ("FILL", "FILLED"),
        ("CANCELED", "CANCELED"),
        ("REJECTED", "REJECTED"),
        ("REPLACED", "REPLACED"),
    ] {
        let mut fills = Fills::default();
        update(&mut fills, &order_data("PENDING", "PENDING", 10, 0, None));
        update(
            &mut fills,
            &order_data(event, status, 10, 10, Some(699_000)),
        );
        assert_eq!(fills.len(), 0, "{status}");
    }

    // After a reconnection a fill counts from zero again, behind a gap.
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;
    let partial = order_data("PARTIAL_FILL", "PARTIAL_FILLED", 10, 4, Some(279_600));
    fixture.conn.json(&order_frame(&partial)).await;
    data(&mut updates).await;

    drop(fixture.conn);
    let mut again = fixture.ws.accept().await;
    again.accept(&["personal:order:7654321"]).await;
    let more = order_data("PARTIAL_FILL", "PARTIAL_FILLED", 10, 7, Some(489_600));
    again.json(&order_frame(&more)).await;

    assert_eq!(gap(&mut updates).await, Gap::Reconnected);
    let seen = data(&mut updates).await;
    assert_eq!(seen.filled_quantity, Some(shares(7)));
    assert!(matches!(seen.event, OrderEvent::Filled { quantity, .. } if quantity == shares(7)));
}

#[test]
fn toss_rt_67_every_snapshot_moves_the_totals_on() {
    let mut fills = Fills::default();
    // The fill of four shares is first seen in the snapshot of another event.
    update(
        &mut fills,
        &order_data("REPLACING", "PENDING_REPLACE", 10, 4, Some(279_600)),
    );

    let seen = update(
        &mut fills,
        &order_data("FILL", "FILLED", 10, 10, Some(699_600)),
    );

    assert_eq!(
        seen.event,
        OrderEvent::Filled {
            quantity: shares(6),
            price: won(70_000)
        }
    );
}

#[test]
fn toss_rt_68_at_most_10_000_orders_are_remembered() {
    let mut fills = Fills::default();
    let mut partial = order_data("PARTIAL_FILL", "PARTIAL_FILLED", 10, 4, Some(279_600));
    for number in 0..10_050 {
        partial["order"]["orderId"] = format!("order-{number}").into();
        update(&mut fills, &partial);
    }
    assert_eq!(fills.len(), 10_000);

    // The oldest was forgotten: its next fill counts from zero. A recent one does not.
    let mut more = order_data("PARTIAL_FILL", "PARTIAL_FILLED", 10, 7, Some(489_600));
    more["order"]["orderId"] = "order-0".into();
    assert!(matches!(
        update(&mut fills, &more).event,
        OrderEvent::Filled { quantity, .. } if quantity == shares(7)
    ));
    more["order"]["orderId"] = "order-10049".into();
    assert!(matches!(
        update(&mut fills, &more).event,
        OrderEvent::Filled { quantity, .. } if quantity == shares(3)
    ));
    assert_eq!(fills.len(), 10_000);
}

#[tokio::test]
async fn toss_rt_69_order_events_keep_their_order() {
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;

    for data in [
        order_data("PENDING", "PENDING", 10, 0, None),
        order_data("PARTIAL_FILL", "PARTIAL_FILLED", 10, 4, Some(279_600)),
        order_data("CANCELING", "PENDING_CANCEL", 10, 4, Some(279_600)),
        order_data("CANCELED", "CANCELED", 10, 4, Some(279_600)),
    ] {
        fixture.conn.json(&order_frame(&data)).await;
    }

    let mut events = Vec::new();
    for _ in 0..4 {
        events.push(data(&mut updates).await.event);
    }
    assert_eq!(
        events,
        [
            OrderEvent::Accepted {
                quantity: shares(10),
                price: Some(won(70_000))
            },
            OrderEvent::Filled {
                quantity: shares(4),
                price: won(69_900)
            },
            OrderEvent::Accepted {
                quantity: shares(6),
                price: None
            },
            OrderEvent::Confirmed {
                quantity: shares(6),
                price: None
            },
        ]
    );
}

#[tokio::test]
async fn toss_rt_70_orders_hoga_did_not_place_are_reported() {
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;
    // Nothing was placed through this client; the event is the account's.
    let mut placed_in_the_app = order_data("PENDING", "PENDING", 3, 0, None);
    placed_in_the_app["order"]["orderId"] = "placed-in-the-app".into();

    fixture.conn.json(&order_frame(&placed_in_the_app)).await;

    assert_eq!(data(&mut updates).await.order_number, "placed-in-the-app");
    let _ = Decimal::ZERO;
}

// ---- The common traits ----

#[tokio::test]
async fn toss_trait_4_the_connection_serves_the_realtime_traits() {
    use hoga_core::{RealtimeMarketData, RealtimeOrders};

    let mut fixture = connected().await;
    let realtime = fixture.realtime.clone();
    let orders = realtime.orders(seq());

    // The same checks as the methods, with nothing sent.
    let none = RealtimeMarketData::trades(&realtime, &[])
        .await
        .unwrap_err();
    assert_eq!(none.kind(), ErrorKind::InvalidRequest);
    let other = RealtimeMarketData::order_books_on(&realtime, &[samsung()], Venue::Nxt)
        .await
        .unwrap_err();
    assert_eq!(other.kind(), ErrorKind::Unsupported);
    assert_eq!(
        RealtimeMarketData::default_source(&realtime),
        QuoteSource::Consolidated
    );
    assert!(fixture.conn.quiet().await);

    // The same subscriptions: without a source, the consolidated feed.
    let symbols = [samsung()];
    let (trades, _) = tokio::join!(
        RealtimeMarketData::trades(&realtime, &symbols),
        fixture.conn.accept(&["trade:kr:005930"])
    );
    let _trades = trades.unwrap();
    let (books, _) = tokio::join!(
        RealtimeMarketData::order_books(&realtime, &symbols),
        fixture
            .conn
            .accept(&["orderbook:kr:005930", "trade:kr:005930"])
    );
    let _books = books.unwrap();
    let (updates, _) = tokio::join!(
        RealtimeOrders::order_updates(&orders),
        fixture.conn.accept(&[
            "orderbook:kr:005930",
            "personal:order:7654321",
            "trade:kr:005930"
        ])
    );
    let mut updates = updates.unwrap();
    let pending = order_data("PENDING", "PENDING", 10, 0, None);
    fixture.conn.json(&order_frame(&pending)).await;
    assert_eq!(data(&mut updates).await.order_number, ORDER_ID);
}
