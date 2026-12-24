//! Tests for the realtime connection. `kiwoom_rt_N` in a test name refers to `KIWOOM-RT-N` in
//! the spec.
//!
//! A fake WebSocket server plays the broker's side, and each test drives it by hand. The
//! messages have the shape measured on the paper server on 2026-12-23; the values are made up.

use std::collections::VecDeque;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Mutex as StdMutex;
use std::task::Waker;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use hoga_core::{BoxFuture, LiveReadOnly, LiveTrading, Paper, RateLimiter};
use reqwest::header::HeaderValue;
use serde_json::{Map, Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use super::connection::Timing;
use super::*;
use crate::client::tests::{APP_SECRET, TOKEN, issued, paper};
use crate::http::test_server::FakeServer;
use crate::kst;
use crate::order_book::Level;
use crate::test_log::capture_log;

/// How every app key of the test clients begins.
const APP_KEY_PREFIX: &str = "PSclient-test-app-key";
const TRADES: &str = "0B";
const BOOKS: &str = "0D";
const UPDATES: &str = "00";
const LOGIN_OK: &str = r#"{"trnm":"LOGIN","return_code":0,"return_msg":"","sor_yn":"Y"}"#;
const TOKEN_REJECTED: &str = r#"{"trnm":"LOGIN","return_code":805004,"return_msg":"토큰 인증에 실패했습니다. 접속을 종료합니다 [CODE=8005, MESSAGE=Token이 유효하지 않습니다]"}"#;
const REG_OK: &str = r#"{"trnm":"REG","return_code":0,"return_msg":""}"#;
const PING: &str = r#"{"trnm":"PING"}"#;
const REPLACED: &str = r#"{"trnm":"SYSTEM","code":"R10001","message":"동일한 App key로 접속이 되었습니다. 기존 세션은 종료가 됩니다"}"#;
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

/// Waits short enough for tests, and no pacing.
fn quick() -> Timing {
    Timing {
        answer: Duration::from_millis(300),
        idle: Duration::from_secs(30),
        backoff: Duration::from_millis(20),
        backoff_max: Duration::from_millis(40),
        pace: Duration::ZERO,
    }
}

/// The broker's side of the WebSocket connection.
struct WsServer {
    address: SocketAddr,
    accepted: Mutex<tokio::sync::mpsc::UnboundedReceiver<Conn>>,
}

struct Conn(WebSocketStream<TcpStream>);

/// A registration or unregistration as the server received it: `trnm` and, for each `data`
/// element, its type and items.
type Asked = (String, Vec<(String, Vec<String>)>);

fn asked(trnm: &str, groups: &[(&str, &[&str])]) -> Asked {
    (
        trnm.to_owned(),
        groups
            .iter()
            .map(|(kind, items)| {
                (
                    (*kind).to_owned(),
                    items.iter().map(|item| (*item).to_owned()).collect(),
                )
            })
            .collect(),
    )
}

impl WsServer {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (sender, accepted) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                if let Ok(socket) = tokio_tungstenite::accept_async(stream).await
                    && sender.send(Conn(socket)).is_err()
                {
                    return;
                }
            }
        });
        Self {
            address,
            accepted: Mutex::new(accepted),
        }
    }

    fn url(&self) -> String {
        format!("ws://{}/api/dostk/websocket", self.address)
    }

    /// The next connection a client opens, before its login.
    async fn accept(&self) -> Conn {
        tokio::time::timeout(SOON, self.accepted.lock().await.recv())
            .await
            .expect("no connection arrived")
            .unwrap()
    }

    /// The next connection a client opens, with its login accepted.
    async fn logged_in(&self) -> Conn {
        let mut conn = self.accept().await;
        conn.login().await;
        conn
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

    /// Receives the login, without answering. Returns the token it carried.
    async fn login_request(&mut self) -> String {
        let message: Value = serde_json::from_str(&self.text().await).unwrap();
        assert_eq!(message["trnm"], "LOGIN");
        assert_eq!(message.as_object().unwrap().len(), 2, "{message}");
        message["token"].as_str().unwrap().to_owned()
    }

    /// Receives the login and accepts it. Returns the token it carried.
    async fn login(&mut self) -> String {
        let token = self.login_request().await;
        self.send(LOGIN_OK).await;
        token
    }

    /// The next registration or unregistration.
    async fn request(&mut self) -> Asked {
        let message: Value = serde_json::from_str(&self.text().await).unwrap();
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        assert_eq!(message["grp_no"], "1");
        let groups = message["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| {
                let kinds = group["type"].as_array().unwrap();
                assert_eq!(kinds.len(), 1);
                let items = group["item"].as_array().unwrap().iter().map(text).collect();
                (text(&kinds[0]), items)
            })
            .collect();
        (text(&message["trnm"]), groups)
    }

    /// Receives a registration of `items` for `kind` and accepts it.
    async fn accept(&mut self, kind: &str, items: &[&str]) {
        assert_eq!(self.request().await, asked("REG", &[(kind, items)]));
        self.send(REG_OK).await;
    }

    /// Whether nothing arrives within a short while.
    async fn quiet(&mut self) -> bool {
        tokio::time::timeout(A_WHILE, self.0.next()).await.is_err()
    }

    /// Makes sure the client has taken in everything sent so far: the keepalive comes back
    /// only after it.
    async fn flush(&mut self) {
        self.send(PING).await;
        assert_eq!(self.text().await, PING);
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

fn refusal(trnm: &str, code: i64, message: &str) -> String {
    json!({"trnm": trnm, "return_code": code, "return_msg": message}).to_string()
}

/// A trade entry with the values measured, of which hoga reads eight.
fn trade_entry(item: &str, time: &str, price: &str, quantity: &str, venue: &str) -> Value {
    json!({
        "values": {
            "20": time, "10": price, "11": "+2500", "12": "+1.40", "27": "+181500",
            "28": "+181400", "15": quantity, "13": "15572032", "14": "2829914",
            "16": "+180600", "17": "+185700", "18": "+179100", "25": "2", "26": "+1447186",
            "30": "+110.25", "228": "113.80", "290": "2", "567": "000000", "1313": "-181",
            "1316": " 0", "620": "181731", "9081": venue
        },
        "type": "0B", "name": "주식체결", "item": item
    })
}

/// An order book entry with three levels a side; the other seven have a price of 0.
fn book_entry(item: &str, best_ask: u32) -> Value {
    let mut values = Map::new();
    values.insert("21".into(), "170641".into());
    for level in 0..10_u32 {
        let (ask, bid, ask_quantity, bid_quantity) = if level < 3 {
            (
                format!("+{}", best_ask + 100 * level),
                format!("-{}", best_ask - 100 * (level + 1)),
                (10 + level).to_string(),
                (20 + level).to_string(),
            )
        } else {
            (" 0".into(), "0".into(), "0".into(), "0".into())
        };
        values.insert((41 + level).to_string(), ask.into());
        values.insert((61 + level).to_string(), ask_quantity.into());
        values.insert((81 + level).to_string(), "0".into());
        values.insert((51 + level).to_string(), bid.into());
        values.insert((71 + level).to_string(), bid_quantity.into());
        values.insert((91 + level).to_string(), "+10".into());
    }
    values.insert("121".into(), "33".into());
    values.insert("125".into(), "63".into());
    values.insert("23".into(), "+180800".into());
    values.insert("6044".into(), "0".into());
    json!({"values": values, "type": "0D", "name": "주식호가잔량", "item": item})
}

/// An order update entry with the 34 values measured, for a new limit order that was accepted.
/// `changes` replaces some of them.
fn update_entry(changes: &[(&str, &str)]) -> Value {
    let mut values = json!({
        "9201": "9876543210", "9203": "0000101", "9205": "", "9001": "005930", "912": "JJ",
        "913": "접수", "302": "삼성전자", "900": "3", "901": "165200", "902": "3", "903": "0",
        "904": "0000000", "905": "+매수", "906": "보통", "907": "2", "908": "093657",
        "909": "", "910": "", "911": "", "10": "+183500", "27": "+183500", "28": "+183400",
        "914": "", "915": "", "938": "0", "939": "0", "919": "0", "920": "",
        "921": "0000000", "922": "00", "923": "", "2134": "1", "2135": "KRX", "2136": "N"
    });
    for (id, value) in changes {
        values[*id] = (*value).into();
    }
    json!({"values": values, "type": "00", "name": "주문체결", "item": "005930"})
}

fn real(entries: &[Value]) -> String {
    json!({"data": entries, "trnm": "REAL"}).to_string()
}

async fn client(rest: &FakeServer) -> Kiwoom<Paper> {
    rest.script([issued()]);
    paper(rest)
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
    rest: FakeServer,
    ws: WsServer,
    kiwoom: Kiwoom<Paper>,
    realtime: Realtime,
    conn: Conn,
}

async fn connected_with(configure: impl FnOnce(RealtimeBuilder) -> RealtimeBuilder) -> Fixture {
    let rest = FakeServer::start().await;
    let ws = WsServer::start().await;
    let kiwoom = client(&rest).await;
    let builder = configure(kiwoom.realtime().url(ws.url()).timing(quick()));
    let (realtime, conn) = tokio::join!(builder.connect(), ws.logged_in());
    Fixture {
        rest,
        ws,
        kiwoom,
        realtime: realtime.unwrap(),
        conn,
    }
}

async fn connected() -> Fixture {
    connected_with(|builder| builder).await
}

impl Fixture {
    /// Subscribes to the KRX trades of the symbols, with the server accepting.
    async fn trades(&mut self, symbols: &[Symbol]) -> Subscription<Trade> {
        let codes: Vec<&str> = symbols.iter().map(Symbol::code).collect();
        let (subscription, ()) = tokio::join!(
            self.realtime.trades(symbols),
            self.conn.accept(TRADES, &codes)
        );
        subscription.unwrap()
    }

    async fn order_books(&mut self, symbols: &[Symbol]) -> Subscription<OrderBook> {
        let codes: Vec<&str> = symbols.iter().map(Symbol::code).collect();
        let (subscription, ()) = tokio::join!(
            self.realtime.order_books(symbols),
            self.conn.accept(BOOKS, &codes)
        );
        subscription.unwrap()
    }

    async fn order_updates(&mut self) -> Subscription<OrderUpdate> {
        let (subscription, ()) = tokio::join!(
            self.realtime.order_updates(),
            self.conn.accept(UPDATES, &[""])
        );
        subscription.unwrap()
    }
}

async fn sub_trades(realtime: &Realtime, symbols: Vec<Symbol>) -> Result<Subscription<Trade>> {
    realtime.trades(&symbols).await
}

async fn sub_trades_on(
    realtime: &Realtime,
    symbols: Vec<Symbol>,
    source: impl Into<QuoteSource>,
) -> Result<Subscription<Trade>> {
    realtime.trades_on(&symbols, source).await
}

async fn sub_order_books_on(
    realtime: &Realtime,
    symbols: Vec<Symbol>,
    source: impl Into<QuoteSource>,
) -> Result<Subscription<OrderBook>> {
    realtime.order_books_on(&symbols, source).await
}

async fn next<T>(subscription: &mut Subscription<T>) -> Update<T> {
    tokio::time::timeout(SOON, subscription.next())
        .await
        .expect("no item arrived")
        .expect("the subscription ended")
        .unwrap()
}

async fn nothing<T>(subscription: &mut Subscription<T>) -> bool {
    tokio::time::timeout(A_WHILE, subscription.next())
        .await
        .is_err()
}

fn data<T: std::fmt::Debug>(update: Update<T>) -> T {
    match update {
        Update::Data(value) => value,
        other => panic!("not an entry: {other:?}"),
    }
}

fn price_of(update: &Update<Trade>) -> u32 {
    match update {
        Update::Data(trade) => trade.price.to_string().parse().unwrap(),
        other => panic!("not an entry: {other:?}"),
    }
}

/// Sends KRX trades priced 1, 2, 3 and so on, one per message.
async fn send_trades(conn: &mut Conn, item: &str, prices: std::ops::RangeInclusive<u32>) {
    for price in prices {
        let entry = trade_entry(item, "092611", &format!("+{price}"), "+1", "KRX");
        conn.send(&real(&[entry])).await;
    }
}

fn buffer_of(capacity: usize, mode: WhenFull) -> impl FnOnce(RealtimeBuilder) -> RealtimeBuilder {
    move |builder| {
        builder
            .buffer(NonZeroUsize::new(capacity).unwrap())
            .when_full(mode)
    }
}

// ---- Setting up and connecting ----

#[tokio::test]
async fn kiwoom_rt_1_every_mode_can_set_up_realtime_and_nothing_is_sent() {
    fn check<M: Mode>(kiwoom: &Kiwoom<M>) -> RealtimeBuilder {
        kiwoom.realtime()
    }
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;

    let rest = FakeServer::start().await;
    let ws = WsServer::start().await;
    let kiwoom = client(&rest).await;
    let before = rest.requests().len();

    let builder = kiwoom.realtime().url(ws.url()).timing(quick());
    assert_eq!(rest.requests().len(), before);
    assert!(!ws.anyone().await);

    // The builder does not borrow the client.
    drop(kiwoom);
    let (realtime, _conn) = tokio::join!(builder.connect(), ws.logged_in());
    realtime.unwrap();
}

#[test]
fn kiwoom_rt_3_the_default_address_follows_the_environment() {
    let paper = address(Site::Paper.realtime_url(), Site::Paper).unwrap();
    let live = address(Site::Live.realtime_url(), Site::Live).unwrap();

    assert_eq!(
        paper.url,
        "wss://mockapi.kiwoom.com:10000/api/dostk/websocket"
    );
    assert_eq!(
        (paper.host.as_str(), paper.port),
        ("mockapi.kiwoom.com", 10000)
    );
    assert_eq!(live.url, "wss://api.kiwoom.com:10000/api/dostk/websocket");
    assert_eq!((live.host.as_str(), live.port), ("api.kiwoom.com", 10000));
    assert!(paper.tls.is_some() && live.tls.is_some());
}

#[tokio::test]
async fn kiwoom_rt_3_only_wss_and_loopback_ws_addresses_are_accepted() {
    for accepted in [
        "wss://realtime.example/api/dostk/websocket",
        "wss://realtime.example:10000",
    ] {
        let parsed = address(accepted, Site::Paper).unwrap();
        assert!(parsed.tls.is_some(), "{accepted}");
    }
    assert_eq!(
        address("wss://realtime.example", Site::Paper).unwrap().port,
        443
    );
    for loopback in ["ws://127.0.0.1:9", "ws://localhost:9/path", "ws://[::1]:9"] {
        assert!(
            address(loopback, Site::Paper).unwrap().tls.is_none(),
            "{loopback}"
        );
    }
    assert_eq!(address("ws://[::1]:9", Site::Paper).unwrap().host, "::1");

    let rest = FakeServer::start().await;
    let kiwoom = client(&rest).await;
    for refused in [
        "ws://realtime.example:10000",
        "https://secret-host.example",
        "http://127.0.0.1:9",
        "wss://user:secret-password@secret-host.example",
        "secret-host.example:10000",
        "wss://",
        // A paper client must not log in to the live server.
        "wss://api.kiwoom.com:10000/api/dostk/websocket",
    ] {
        let error = kiwoom.realtime().url(refused).connect().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Configuration, "{refused}");
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert!(!shown.contains("kiwoom.com"), "{shown}");
    }
    // And a live address is fine for the live environment.
    assert!(address("wss://api.kiwoom.com:10000", Site::Live).is_ok());
    assert!(address("wss://mockapi.kiwoom.com:10000", Site::Live).is_err());
}

#[tokio::test]
async fn kiwoom_rt_4_the_login_carries_the_access_token_of_the_client() {
    let rest = FakeServer::start().await;
    let ws = WsServer::start().await;
    let kiwoom = client(&rest).await;
    let before = rest.requests().len();

    let (realtime, token) = tokio::join!(
        kiwoom.realtime().url(ws.url()).timing(quick()).connect(),
        async {
            let mut conn = ws.accept().await;
            let token = conn.login_request().await;
            // `return_code` may come as a string.
            conn.send(r#"{"trnm":"LOGIN","return_code":"0","return_msg":""}"#)
                .await;
            (token, conn)
        }
    );

    realtime.unwrap();
    assert_eq!(token.0, TOKEN);
    assert_eq!(
        rest.requests().len(),
        before,
        "the token in memory was used"
    );
}

#[tokio::test]
async fn kiwoom_rt_4_a_login_that_is_refused_or_not_answered_fails() {
    let rest = FakeServer::start().await;
    let ws = WsServer::start().await;
    let kiwoom = client(&rest).await;
    let connect = || kiwoom.realtime().url(ws.url()).timing(quick()).connect();

    let (refused, _conn) = tokio::join!(connect(), async {
        let mut conn = ws.accept().await;
        conn.login_request().await;
        conn.send(&refusal(
            "LOGIN",
            100_099,
            "a message that is not passed on",
        ))
        .await;
        conn
    });
    let refused = refused.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Other);
    assert!(refused.to_string().contains("100099"), "{refused}");
    assert!(!format!("{refused:?}").contains("not passed on"));

    let (silent, _conn) = tokio::join!(connect(), async {
        let mut conn = ws.accept().await;
        conn.login_request().await;
        conn
    });
    assert_eq!(silent.unwrap_err().kind(), ErrorKind::Transport);

    let (closed, ()) = tokio::join!(connect(), async {
        let mut conn = ws.accept().await;
        conn.login_request().await;
        drop(conn);
    });
    assert_eq!(closed.unwrap_err().kind(), ErrorKind::Transport);
    assert!(!ws.anyone().await, "a failed login is not tried again");
}

#[tokio::test]
async fn kiwoom_rt_4_a_rejected_token_is_reported_and_replaced_once() {
    let rest = FakeServer::start().await;
    let ws = WsServer::start().await;
    let kiwoom = client(&rest).await;
    let tokens = FakeTokens::new(&["first-token", "second-token", "third-token"]);
    let connect = || {
        kiwoom
            .realtime()
            .url(ws.url())
            .timing(quick())
            .tokens(tokens.clone())
            .connect()
    };

    let (realtime, mut seen) = tokio::join!(connect(), async {
        let mut first = ws.accept().await;
        let rejected = first.login_request().await;
        first.send(TOKEN_REJECTED).await;
        let mut second = ws.accept().await;
        let accepted = second.login().await;
        (rejected, accepted, second)
    });

    let realtime = realtime.unwrap();
    assert_eq!(
        (seen.0.as_str(), seen.1.as_str()),
        ("first-token", "second-token")
    );
    assert_eq!(tokens.rejected(), ["first-token"]);
    drop(realtime);
    seen.2.0.close(None).await.ok();

    // Twice in a row is an error, and there is no third attempt.
    let (error, ()) = tokio::join!(connect(), async {
        for _ in 0..2 {
            let mut conn = ws.accept().await;
            conn.login_request().await;
            conn.send(TOKEN_REJECTED).await;
        }
    });
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Auth);
    assert_eq!(
        tokens.rejected(),
        ["first-token", "second-token", "third-token"]
    );
    assert!(!ws.anyone().await);
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains("-token"), "{shown}");
}

#[tokio::test]
async fn kiwoom_rt_5_connecting_logs_in_and_sends_nothing_else() {
    let mut fixture = connected().await;
    assert!(fixture.conn.quiet().await, "no registration yet");

    // Nothing listens on this port.
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let unreachable = format!("ws://{}", free.local_addr().unwrap());
    drop(free);
    let error = fixture
        .kiwoom
        .realtime()
        .url(unreachable)
        .connect()
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Transport);
}

#[tokio::test]
async fn kiwoom_rt_6_one_connection_per_key_and_address_in_a_process() {
    let fixture = connected().await;
    let again = || {
        fixture
            .kiwoom
            .realtime()
            .url(fixture.ws.url())
            .timing(quick())
            .connect()
    };

    let error = again().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Configuration);
    assert!(!fixture.ws.anyone().await);

    // A clone shares the connection, and once all are gone the place is free again.
    let clone = fixture.realtime.clone();
    drop(fixture.realtime);
    assert_eq!(again().await.unwrap_err().kind(), ErrorKind::Configuration);
    drop(clone);
    let (realtime, _conn) = tokio::join!(again(), fixture.ws.logged_in());
    realtime.unwrap();
}

#[tokio::test]
async fn kiwoom_rt_7_the_token_stays_out_of_errors_logs_and_debug_output() {
    let (log, _guard) = capture_log();
    let mut fixture = connected().await;
    let builder = fixture.kiwoom.realtime();

    // Suppose the broker repeated the token in the message that refuses a request.
    let message = format!("refused for {TOKEN}");
    let (error, ()) = tokio::join!(sub_trades(&fixture.realtime, vec![samsung()]), async {
        fixture.conn.request().await;
        fixture.conn.send(&refusal("REG", 305_005, &message)).await;
    });
    let error = error.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Other);
    let shown = format!(
        "{error} {error:?} {:?} {builder:?} {}",
        fixture.realtime,
        log.text()
    );
    assert!(shown.contains("305005"), "{shown}");
    for secret in [TOKEN, "eyJ0", APP_KEY_PREFIX, APP_SECRET] {
        assert!(!shown.contains(secret), "{shown}");
    }
}

#[tokio::test]
async fn kiwoom_rt_8_dropping_every_handle_closes_the_connection() {
    fn assert_send<T: Send>(_: &T) {}
    let mut fixture = connected().await;
    let trades = fixture.trades(&[samsung()]).await;
    assert_send(&fixture.realtime);
    assert_send(&trades);
    assert_send(&sub_trades(&fixture.realtime, vec![hynix()]));
    assert_send(&fixture.kiwoom.realtime().connect());

    // A subscription alone keeps the connection.
    drop(fixture.realtime);
    assert!(fixture.conn.quiet().await);

    drop(trades);
    // The socket goes away with the task; the server sees the end of the stream.
    fixture.conn.closed().await;
}

// ---- Subscribing ----

#[tokio::test]
async fn kiwoom_rt_10_the_plain_methods_ask_for_krx() {
    let mut fixture = connected().await;

    let trades = fixture.trades(&[samsung()]).await;
    let books = fixture.order_books(&[samsung()]).await;
    fixture
        .conn
        .send(&real(&[
            trade_entry("005930", "092611", "+100", "+1", "KRX"),
            book_entry("005930", 1000),
        ]))
        .await;

    let (mut trades, mut books) = (trades, books);
    assert_eq!(data(next(&mut trades).await).source, Venue::Krx.into());
    assert_eq!(data(next(&mut books).await).source, Venue::Krx.into());
}

#[tokio::test]
async fn kiwoom_rt_11_the_type_follows_the_kind_and_the_item_the_source() {
    let mut fixture = connected().await;
    let cases: [(QuoteSource, &str); 3] = [
        (Venue::Krx.into(), "005930"),
        (Venue::Nxt.into(), "005930_NX"),
        (QuoteSource::Consolidated, "005930_AL"),
    ];

    for (source, item) in cases {
        let items = [item];
        let (trades, ()) = tokio::join!(
            sub_trades_on(&fixture.realtime, vec![samsung()], source),
            fixture.conn.accept(TRADES, &items)
        );
        let (books, ()) = tokio::join!(
            sub_order_books_on(&fixture.realtime, vec![samsung()], source),
            fixture.conn.accept(BOOKS, &items)
        );
        // Keep them alive so the next source is a new item, not a replacement.
        std::mem::forget((trades.unwrap(), books.unwrap()));
    }
}

#[tokio::test]
async fn kiwoom_rt_12_symbols_are_checked_and_deduplicated_before_sending() {
    let mut fixture = connected().await;

    let empty = sub_trades(&fixture.realtime, vec![]).await.unwrap_err();
    assert_eq!(empty.kind(), ErrorKind::InvalidRequest);
    assert!(fixture.conn.quiet().await);

    let (subscription, ()) = tokio::join!(
        sub_trades(&fixture.realtime, vec![samsung(), hynix(), samsung()]),
        fixture.conn.accept(TRADES, &["005930", "000660"])
    );
    let _kept = subscription.unwrap();
    assert!(fixture.conn.quiet().await);
}

#[tokio::test]
async fn kiwoom_rt_13_a_registration_message_has_the_measured_shape() {
    let mut fixture = connected().await;

    let (subscription, message) = tokio::join!(
        sub_trades_on(
            &fixture.realtime,
            vec![samsung(), hynix()],
            QuoteSource::Consolidated
        ),
        async {
            let text = fixture.conn.text().await;
            fixture.conn.send(REG_OK).await;
            serde_json::from_str::<Value>(&text).unwrap()
        }
    );

    let _kept = subscription.unwrap();
    assert_eq!(
        message,
        json!({
            "trnm": "REG",
            "grp_no": "1",
            "refresh": "1",
            "data": [{"item": ["005930_AL", "000660_AL"], "type": ["0B"]}]
        })
    );
    assert!(fixture.conn.quiet().await, "one message for the whole call");
}

#[tokio::test]
async fn kiwoom_rt_14_subscribing_returns_what_the_broker_answered() {
    let mut fixture = connected().await;
    let cases = [
        (105_115, ErrorKind::InvalidRequest),
        (105_118, ErrorKind::InvalidRequest),
        (105_110, ErrorKind::RateLimited),
        (305_005, ErrorKind::Other),
    ];

    for (code, kind) in cases {
        let (error, ()) = tokio::join!(sub_trades(&fixture.realtime, vec![samsung()]), async {
            fixture.conn.request().await;
            // The answer to an earlier unregistration does not count.
            fixture.conn.send(&refusal("REMOVE", 0, "")).await;
            fixture.conn.send(&refusal("REG", code, "a message")).await;
        });
        let error = error.unwrap_err();
        assert_eq!(error.kind(), kind, "{code}");
        assert!(!format!("{error:?}").contains("a message"));
    }
    // A code that names nothing known is carried in the error.
    let (error, ()) = tokio::join!(sub_trades(&fixture.realtime, vec![samsung()]), async {
        fixture.conn.request().await;
        fixture.conn.send(&refusal("REG", 305_005, "")).await;
    });
    assert!(error.unwrap_err().to_string().contains("305005"));
}

#[tokio::test]
async fn kiwoom_rt_14_no_answer_in_time_is_a_transport_error_and_a_lost_connection() {
    let mut fixture = connected().await;

    let (error, ()) = tokio::join!(sub_trades(&fixture.realtime, vec![samsung()]), async {
        fixture.conn.request().await;
    });

    assert_eq!(error.unwrap_err().kind(), ErrorKind::Transport);
    // The connection is replaced, and nothing is registered on the new one.
    let mut restored = fixture.ws.logged_in().await;
    assert!(restored.quiet().await);
}

#[tokio::test]
async fn kiwoom_rt_15_a_refused_call_leaves_nothing_behind() {
    let mut fixture = connected().await;

    let (error, ()) = tokio::join!(
        sub_trades(&fixture.realtime, vec![samsung(), hynix()]),
        async {
            fixture.conn.request().await;
            fixture.conn.send(&refusal("REG", 305_005, "")).await;
        }
    );
    assert!(error.is_err());

    // Nothing is taken back on the server, and the symbols are free to subscribe.
    assert!(fixture.conn.quiet().await);
    assert!(format!("{:?}", fixture.realtime).contains("items: 0"));
    let _trades = fixture.trades(&[samsung(), hynix()]).await;
}

#[tokio::test]
async fn kiwoom_rt_15_a_call_dropped_before_its_answer_is_taken_back() {
    let mut fixture = connected().await;

    {
        let call = sub_trades(&fixture.realtime, vec![samsung()]);
        tokio::pin!(call);
        tokio::select! {
            _ = &mut call => panic!("the server has not answered"),
            request = fixture.conn.request() => {
                assert_eq!(request, asked("REG", &[(TRADES, &["005930"])]));
            }
        }
    }
    assert!(fixture.conn.quiet().await, "it waits for the answer first");
    fixture.conn.send(REG_OK).await;

    assert_eq!(
        fixture.conn.request().await,
        asked("REMOVE", &[(TRADES, &["005930"])])
    );
}

#[tokio::test]
async fn kiwoom_rt_16_the_connection_carries_at_most_200_items() {
    let mut fixture = connected().await;
    let symbols: Vec<Symbol> = (0..200)
        .map(|number| Symbol::kr(&format!("{number:06}")).unwrap())
        .collect();

    let (trades, request) = tokio::join!(sub_trades(&fixture.realtime, symbols.clone()), async {
        let request = fixture.conn.request().await;
        fixture.conn.send(REG_OK).await;
        request
    });
    let _trades = trades.unwrap();
    assert_eq!(request.1[0].1.len(), 200, "all in one message");
    assert!(format!("{:?}", fixture.realtime).contains("items: 200"));

    // Another kind for the same items takes no further place.
    let (books, ()) = tokio::join!(fixture.realtime.order_books(&symbols), async {
        fixture.conn.request().await;
        fixture.conn.send(REG_OK).await;
    });
    let _books = books.unwrap();

    // A new item does, and so does a known symbol from another source.
    for attempt in [
        sub_trades(&fixture.realtime, vec![Symbol::kr("999999").unwrap()]).await,
        sub_trades_on(&fixture.realtime, vec![symbols[0]], Venue::Nxt).await,
    ] {
        assert_eq!(attempt.unwrap_err().kind(), ErrorKind::InvalidRequest);
    }
    assert!(fixture.conn.quiet().await);
}

#[tokio::test]
async fn kiwoom_rt_17_an_item_is_subscribed_once_per_kind() {
    let mut fixture = connected().await;
    let _trades = fixture.trades(&[samsung()]).await;

    let error = sub_trades(&fixture.realtime, vec![hynix(), samsung()])
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(fixture.conn.quiet().await);
    // The other kind and another source are different subscriptions.
    let _books = fixture.order_books(&[samsung()]).await;
    let (other, ()) = tokio::join!(
        sub_trades_on(&fixture.realtime, vec![samsung()], Venue::Nxt),
        fixture.conn.accept(TRADES, &["005930_NX"])
    );
    let _other = other.unwrap();
}

#[tokio::test]
async fn kiwoom_rt_19_dropping_a_subscription_unregisters() {
    let mut fixture = connected().await;
    let trades = fixture.trades(&[samsung(), hynix()]).await;
    let mut books = fixture.order_books(&[samsung()]).await;

    drop(trades);

    let text = fixture.conn.text().await;
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({
            "trnm": "REMOVE",
            "grp_no": "1",
            "data": [{"item": ["005930", "000660"], "type": ["0B"]}]
        })
    );
    // Its places are free at once, and what still arrives for it is discarded.
    assert!(format!("{:?}", fixture.realtime).contains("items: 1"));
    send_trades(&mut fixture.conn, "005930", 1..=1).await;
    fixture.conn.send(&refusal("REMOVE", 0, "")).await;
    fixture
        .conn
        .send(&real(&[book_entry("005930", 1000)]))
        .await;
    assert!(matches!(next(&mut books).await, Update::Data(_)));
    let _again = fixture.trades(&[samsung()]).await;
}

#[tokio::test]
async fn kiwoom_rt_19_a_new_subscription_cancels_an_unregistration_still_waiting() {
    let paced = |builder: RealtimeBuilder| {
        builder.timing(Timing {
            pace: Duration::from_millis(400),
            ..quick()
        })
    };
    let mut fixture = connected_with(paced).await;
    let first = fixture.trades(&[samsung()]).await;
    tokio::time::sleep(Duration::from_millis(450)).await;
    let second = fixture.trades(&[hynix()]).await;

    // The first unregistration goes out at once; the second has to wait its turn.
    drop(first);
    drop(second);
    assert_eq!(
        fixture.conn.request().await,
        asked("REMOVE", &[(TRADES, &["005930"])])
    );
    let _again = fixture.trades(&[hynix()]).await;

    // Sending it now would undo the new registration.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(fixture.conn.quiet().await);
}

// ---- Receiving ----

#[tokio::test]
async fn kiwoom_rt_20_one_message_carries_entries_of_several_subscriptions() {
    let mut fixture = connected().await;
    let mut samsung_trades = fixture.trades(&[samsung()]).await;
    let mut hynix_trades = fixture.trades(&[hynix()]).await;
    let mut books = fixture.order_books(&[samsung()]).await;

    fixture
        .conn
        .send(&real(&[
            book_entry("005930", 1000),
            trade_entry("005930", "092611", "+7", "+1", "KRX"),
            trade_entry("000660", "092611", "+8", "+1", "KRX"),
            trade_entry("005930", "092612", "+9", "+1", "KRX"),
        ]))
        .await;

    assert_eq!(price_of(&next(&mut samsung_trades).await), 7);
    assert_eq!(price_of(&next(&mut samsung_trades).await), 9);
    assert_eq!(price_of(&next(&mut hynix_trades).await), 8);
    assert!(matches!(next(&mut books).await, Update::Data(_)));
}

#[tokio::test]
async fn kiwoom_rt_20_a_message_that_cannot_be_attributed_is_a_gap_for_everyone() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let mut books = fixture.order_books(&[hynix()]).await;

    for broken in [
        "not json at all",
        r#"{"trnm":"REAL","data":"not a list"}"#,
        r#"{"trnm":"REAL","data":[{"type":"0B","item":"005930","values":[1,2]}]}"#,
        r#"{"trnm":"REAL"}"#,
        r#"{"trnm":"REAL","data":[{"values":{"10":"+1"}}]}"#,
    ] {
        fixture.conn.send(broken).await;
    }
    fixture.conn.flush().await;

    assert_eq!(
        next(&mut trades).await,
        Update::Gap(Gap::Unreadable { count: 5 })
    );
    assert_eq!(
        next(&mut books).await,
        Update::Gap(Gap::Unreadable { count: 5 })
    );
}

#[tokio::test]
async fn kiwoom_rt_21_a_trade_entry_is_read_from_its_values() {
    let mut fixture = connected().await;
    let (subscription, ()) = tokio::join!(
        sub_trades_on(
            &fixture.realtime,
            vec![samsung()],
            QuoteSource::Consolidated
        ),
        fixture.conn.accept(TRADES, &["005930_AL"])
    );
    let mut trades = subscription.unwrap();
    let today = kst::today(Timestamp::now());

    fixture
        .conn
        .send(&real(&[
            trade_entry("005930_AL", "170641", "+181400", "-12", "NXT"),
            trade_entry("005930_AL", "170642", "-181500", "+3", "KRX"),
            trade_entry("005930_AL", "170643", "181500", "40", "KRX"),
        ]))
        .await;

    let sold = data(next(&mut trades).await);
    assert_eq!(
        sold,
        Trade {
            symbol: samsung(),
            source: QuoteSource::Consolidated,
            venue: Venue::Nxt,
            time: kst::at(today, "170641").unwrap(),
            price: "181400".parse().unwrap(),
            quantity: "12".parse().unwrap(),
            side: Some(Side::Sell),
            change: "2500".parse().unwrap(),
            change_rate: "1.40".parse().unwrap(),
            volume: "15572032".parse().unwrap(),
            turnover: "2829914000000".parse().unwrap(),
        }
    );
    let bought = data(next(&mut trades).await);
    assert_eq!(
        (bought.side, bought.venue, bought.price.to_string().as_str()),
        (Some(Side::Buy), Venue::Krx, "181500")
    );
    let unsigned = data(next(&mut trades).await);
    assert_eq!(
        (unsigned.side, unsigned.quantity.to_string().as_str()),
        (None, "40")
    );
}

#[tokio::test]
async fn kiwoom_rt_22_an_order_book_entry_is_read_from_its_values() {
    let mut fixture = connected().await;
    let mut books = fixture.order_books(&[samsung()]).await;
    let level = |price: &str, quantity: &str| Level {
        price: price.parse().unwrap(),
        quantity: quantity.parse().unwrap(),
    };

    fixture
        .conn
        .send(&real(&[book_entry("005930", 181_500)]))
        .await;

    assert_eq!(
        data(next(&mut books).await),
        OrderBook {
            symbol: samsung(),
            source: Venue::Krx.into(),
            // The seven levels with a price of 0 are left out.
            asks: vec![
                level("181500", "10"),
                level("181600", "11"),
                level("181700", "12")
            ],
            bids: vec![
                level("181400", "20"),
                level("181300", "21"),
                level("181200", "22")
            ],
            total_ask_quantity: "33".parse().unwrap(),
            total_bid_quantity: "63".parse().unwrap(),
        }
    );
}

#[tokio::test]
async fn kiwoom_rt_23_entries_carry_the_source_and_symbol_of_their_subscription() {
    let mut fixture = connected().await;
    let (nxt, ()) = tokio::join!(
        sub_trades_on(&fixture.realtime, vec![samsung()], Venue::Nxt),
        fixture.conn.accept(TRADES, &["005930_NX"])
    );
    let (all, ()) = tokio::join!(
        sub_order_books_on(
            &fixture.realtime,
            vec![samsung()],
            QuoteSource::Consolidated
        ),
        fixture.conn.accept(BOOKS, &["005930_AL"])
    );
    let (mut nxt, mut all) = (nxt.unwrap(), all.unwrap());

    // A space stands where a sign would be.
    let mut entry = trade_entry("005930_NX", "092611", "+100", "+1", "NXT");
    entry["values"]["11"] = " 0".into();
    entry["values"]["12"] = " 0.00".into();
    fixture
        .conn
        .send(&real(&[entry, book_entry("005930_AL", 1000)]))
        .await;

    let trade = data(next(&mut nxt).await);
    assert_eq!((trade.symbol, trade.source), (samsung(), Venue::Nxt.into()));
    assert_eq!(trade.change, PriceChange::ZERO);
    let book = data(next(&mut all).await);
    assert_eq!(
        (book.symbol, book.source),
        (samsung(), QuoteSource::Consolidated)
    );
}

#[tokio::test]
async fn kiwoom_rt_24_entries_reach_their_subscription_in_order() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;

    send_trades(&mut fixture.conn, "005930", 1..=3).await;
    // Nobody subscribes to these: another symbol, another source, a type hoga does not read.
    send_trades(&mut fixture.conn, "000660", 50..=50).await;
    send_trades(&mut fixture.conn, "005930_AL", 51..=51).await;
    let mut other = trade_entry("005930", "092611", "+52", "+1", "KRX");
    other["type"] = "0A".into();
    fixture.conn.send(&real(&[other])).await;
    send_trades(&mut fixture.conn, "005930", 4..=4).await;

    for expected in 1..=4 {
        assert_eq!(price_of(&next(&mut trades).await), expected);
    }
    assert!(nothing(&mut trades).await, "and no gap for the others");
}

#[tokio::test]
async fn kiwoom_rt_25_an_error_item_ends_the_subscription() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    send_trades(&mut fixture.conn, "005930", 1..=1).await;
    fixture.conn.flush().await;

    fixture.conn.send(REPLACED).await;

    assert_eq!(price_of(&next(&mut trades).await), 1);
    assert!(trades.next().await.unwrap().is_err());
    assert!(trades.next().await.is_none());
}

#[tokio::test]
async fn kiwoom_rt_26_unreadable_entries_become_one_gap() {
    let (log, _guard) = capture_log();
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let mut books = fixture.order_books(&[samsung()]).await;
    let broken = |id: &str, value: Value| {
        let mut entry = trade_entry("005930", "092611", "+100", "+1", "KRX");
        entry["values"][id] = value;
        entry
    };
    let mut missing = trade_entry("005930", "092611", "+100", "+1", "KRX");
    missing["values"].as_object_mut().unwrap().remove("13");
    let mut no_values = trade_entry("005930", "092611", "+100", "+1", "KRX");
    no_values.as_object_mut().unwrap().remove("values");

    send_trades(&mut fixture.conn, "005930", 1..=1).await;
    fixture
        .conn
        .send(&real(&[
            broken("10", "secret-value".into()),
            broken("10", "+-100".into()),
            broken("20", "256199".into()),
            broken("15", "+".into()),
            broken("14", "12.5".into()),
            broken("9081", "XXX".into()),
            broken("12", json!(1.4)),
            missing,
        ]))
        .await;
    fixture.conn.send(&real(&[no_values])).await;
    send_trades(&mut fixture.conn, "005930", 2..=2).await;
    fixture.conn.flush().await;

    assert_eq!(price_of(&next(&mut trades).await), 1);
    assert_eq!(
        next(&mut trades).await,
        Update::Gap(Gap::Unreadable { count: 9 })
    );
    assert_eq!(price_of(&next(&mut trades).await), 2);
    assert!(nothing(&mut books).await, "the other kind is not affected");
    let text = log.text();
    assert!(
        text.contains("a realtime entry could not be read"),
        "{text}"
    );
    assert!(text.contains("0B"), "{text}");
    assert!(!text.contains("secret-value"), "{text}");

    // An order book with a level that cannot be read.
    let mut book = book_entry("005930", 1000);
    book["values"]["45"] = "x".into();
    fixture.conn.send(&real(&[book])).await;
    assert_eq!(
        next(&mut books).await,
        Update::Gap(Gap::Unreadable { count: 1 })
    );
}

#[tokio::test]
async fn kiwoom_rt_28_the_keepalive_is_sent_back_as_it_came() {
    let (log, _guard) = capture_log();
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let ping = r#"{ "trnm" : "PING", "extra": 1 }"#;

    fixture.conn.send(ping).await;
    assert_eq!(fixture.conn.text().await, ping);

    // A control message hoga does not know is ignored.
    fixture
        .conn
        .send(r#"{"trnm":"HELLO","return_code":0}"#)
        .await;
    fixture.conn.send(r#"{"no":"trnm"}"#).await;
    send_trades(&mut fixture.conn, "005930", 1..=1).await;
    assert_eq!(price_of(&next(&mut trades).await), 1);
    assert!(log.text().contains("was not understood"));
}

#[tokio::test]
async fn kiwoom_rt_29_a_ping_frame_is_answered_and_binary_frames_are_ignored() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;

    fixture
        .conn
        .0
        .send(Message::Binary(vec![1, 2, 3].into()))
        .await
        .unwrap();
    fixture
        .conn
        .0
        .send(Message::Ping(b"hello".as_slice().into()))
        .await
        .unwrap();

    let pong = tokio::time::timeout(SOON, fixture.conn.0.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(pong, Message::Pong(b"hello".as_slice().into()));
    send_trades(&mut fixture.conn, "005930", 100..=100).await;
    assert_eq!(price_of(&next(&mut trades).await), 100);
}

// ---- Slow consumers ----

#[tokio::test]
async fn kiwoom_rt_30_each_subscription_buffers_up_to_its_capacity() {
    // The default.
    let builder = connected().await.kiwoom.realtime();
    assert!(format!("{builder:?}").contains("1024"));

    let mut fixture = connected_with(buffer_of(3, WhenFull::DropOldest)).await;
    let mut trades = fixture.trades(&[samsung()]).await;

    send_trades(&mut fixture.conn, "005930", 1..=3).await;
    fixture.conn.flush().await;

    for expected in 1..=3 {
        assert_eq!(price_of(&next(&mut trades).await), expected);
    }
}

#[tokio::test]
async fn kiwoom_rt_31_a_full_buffer_drops_its_oldest_entries_and_says_how_many() {
    let mut fixture = connected_with(buffer_of(2, WhenFull::DropOldest)).await;
    let mut trades = fixture.trades(&[samsung()]).await;

    send_trades(&mut fixture.conn, "005930", 1..=5).await;
    fixture.conn.flush().await;

    assert_eq!(
        next(&mut trades).await,
        Update::Gap(Gap::Dropped { count: 3 })
    );
    assert_eq!(price_of(&next(&mut trades).await), 4);
    assert_eq!(price_of(&next(&mut trades).await), 5);
    // Having caught up, it loses nothing more.
    send_trades(&mut fixture.conn, "005930", 6..=6).await;
    assert_eq!(price_of(&next(&mut trades).await), 6);
}

#[tokio::test]
async fn kiwoom_rt_32_a_gap_does_not_take_the_place_of_an_entry() {
    let mut fixture = connected_with(buffer_of(2, WhenFull::DropOldest)).await;
    let mut trades = fixture.trades(&[samsung()]).await;

    send_trades(&mut fixture.conn, "005930", 1..=1).await;
    fixture.conn.send("broken").await;
    fixture.conn.send("broken").await;
    send_trades(&mut fixture.conn, "005930", 2..=2).await;
    fixture.conn.flush().await;

    // Two entries and a gap fit in a buffer of two.
    assert_eq!(price_of(&next(&mut trades).await), 1);
    assert_eq!(
        next(&mut trades).await,
        Update::Gap(Gap::Unreadable { count: 2 })
    );
    assert_eq!(price_of(&next(&mut trades).await), 2);
}

#[tokio::test]
async fn kiwoom_rt_33_a_slow_consumer_does_not_hold_up_the_others() {
    let mut fixture = connected_with(buffer_of(2, WhenFull::DropOldest)).await;
    let _slow = fixture.trades(&[samsung()]).await;
    let mut quick = fixture.trades(&[hynix()]).await;

    send_trades(&mut fixture.conn, "005930", 1..=50).await;
    send_trades(&mut fixture.conn, "000660", 7..=7).await;

    assert_eq!(price_of(&next(&mut quick).await), 7);
    fixture.conn.flush().await;
}

#[tokio::test]
async fn kiwoom_rt_34_waiting_loses_nothing_and_stalls_the_connection() {
    let mut fixture = connected_with(buffer_of(1, WhenFull::Wait)).await;
    let mut trades = fixture.trades(&[samsung()]).await;

    send_trades(&mut fixture.conn, "005930", 1..=3).await;
    fixture.conn.send(PING).await;
    // The keepalive is behind the entries the consumer has not taken.
    assert!(fixture.conn.quiet().await);

    for expected in 1..=3 {
        assert_eq!(price_of(&next(&mut trades).await), expected);
    }
    assert_eq!(fixture.conn.text().await, PING);
}

#[tokio::test]
async fn kiwoom_rt_36_dropping_a_full_subscription_releases_the_connection() {
    let mut fixture = connected_with(buffer_of(1, WhenFull::Wait)).await;
    let stuck = fixture.trades(&[samsung()]).await;
    send_trades(&mut fixture.conn, "005930", 1..=3).await;
    fixture.conn.send(PING).await;
    assert!(fixture.conn.quiet().await);

    drop(stuck);

    let seen = [fixture.conn.text().await, fixture.conn.text().await];
    assert!(seen.iter().any(|text| text == PING), "{seen:?}");
    assert!(seen.iter().any(|text| text.contains("REMOVE")), "{seen:?}");
}

#[tokio::test]
async fn kiwoom_rt_37_a_subscription_is_a_stream() {
    fn assert_stream<S: Stream<Item = Result<Update<Trade>>> + Unpin>(_: &S) {}
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    assert_stream(&trades);
    send_trades(&mut fixture.conn, "005930", 1..=2).await;

    let first = StreamExt::next(&mut trades).await.unwrap().unwrap();
    let second = trades.next().await.unwrap().unwrap();

    assert_eq!((price_of(&first), price_of(&second)), (1, 2));
}

#[test]
fn kiwoom_rt_38_the_items_are_plain_values() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}
    fn assert_copy<T: Copy>() {}
    assert_value::<Update<Trade>>();
    assert_value::<Update<OrderBook>>();
    assert_value::<Gap>();
    assert_value::<Trade>();
    assert_value::<WhenFull>();
    assert_copy::<WhenFull>();
    assert_eq!(WhenFull::default(), WhenFull::DropOldest);
    assert_eq!(
        serde_json::to_value(Update::<Trade>::Gap(Gap::Dropped { count: 2 })).unwrap(),
        json!({"gap": {"dropped": {"count": 2}}})
    );
}

// ---- Keeping the connection ----

#[tokio::test]
async fn kiwoom_rt_40_a_silent_or_closed_connection_counts_as_lost() {
    // Silence.
    let impatient = |builder: RealtimeBuilder| {
        builder.timing(Timing {
            idle: Duration::from_millis(100),
            ..quick()
        })
    };
    let mut fixture = connected_with(impatient).await;
    let _trades = fixture.trades(&[samsung()]).await;
    let mut second = fixture.ws.logged_in().await;
    second.accept(TRADES, &["005930"]).await;

    // A close frame.
    second.0.close(None).await.unwrap();
    let mut third = fixture.ws.logged_in().await;
    third.accept(TRADES, &["005930"]).await;

    // The end of the stream.
    drop(third);
    let mut fourth = fixture.ws.logged_in().await;
    fourth.accept(TRADES, &["005930"]).await;
}

#[tokio::test]
async fn kiwoom_rt_41_reconnecting_goes_on_until_it_succeeds() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    drop(fixture.conn);

    // Several attempts fail: the connection opens and is dropped before the login is answered.
    for _ in 0..3 {
        let mut attempt = fixture.ws.accept().await;
        attempt.login_request().await;
        drop(attempt);
    }
    assert!(nothing(&mut trades).await, "it is not restored yet");
    let mut restored = fixture.ws.logged_in().await;
    restored.accept(TRADES, &["005930"]).await;

    assert_eq!(next(&mut trades).await, Update::Gap(Gap::Reconnected));
    send_trades(&mut restored, "005930", 5..=5).await;
    assert_eq!(price_of(&next(&mut trades).await), 5);
}

#[tokio::test]
async fn kiwoom_rt_42_every_subscription_is_registered_again_in_one_message() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung(), hynix()]).await;
    let mut books = fixture.order_books(&[samsung()]).await;
    let dropped = fixture.trades(&[Symbol::kr("035420").unwrap()]).await;
    drop(dropped);
    assert_eq!(fixture.conn.request().await.0, "REMOVE");
    send_trades(&mut fixture.conn, "005930", 1..=1).await;
    fixture.conn.flush().await;

    drop(fixture.conn);
    let mut restored = fixture.ws.accept().await;
    assert_eq!(restored.login().await, TOKEN);

    assert_eq!(
        restored.request().await,
        asked(
            "REG",
            &[(TRADES, &["005930", "000660"]), (BOOKS, &["005930"])]
        )
    );
    assert!(nothing(&mut books).await, "not before the answer");
    restored.send(REG_OK).await;
    assert_eq!(price_of(&next(&mut trades).await), 1);
    assert_eq!(next(&mut trades).await, Update::Gap(Gap::Reconnected));
    assert_eq!(next(&mut books).await, Update::Gap(Gap::Reconnected));
    assert!(restored.quiet().await, "nothing is left to unregister");
}

#[tokio::test]
async fn kiwoom_rt_43_a_rate_refusal_after_reconnecting_is_tried_again() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    drop(fixture.conn);

    let mut limited = fixture.ws.logged_in().await;
    limited.request().await;
    limited.send(&refusal("REG", 105_110, "")).await;
    let mut restored = fixture.ws.logged_in().await;
    restored.accept(TRADES, &["005930"]).await;

    assert_eq!(next(&mut trades).await, Update::Gap(Gap::Reconnected));
}

#[tokio::test]
async fn kiwoom_rt_43_another_refusal_after_reconnecting_ends_the_subscriptions() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let mut books = fixture.order_books(&[hynix()]).await;
    drop(fixture.conn);

    let mut restored = fixture.ws.logged_in().await;
    restored.request().await;
    restored.send(&refusal("REG", 105_118, "")).await;

    for error in [
        trades.next().await.unwrap().unwrap_err(),
        books.next().await.unwrap().unwrap_err(),
    ] {
        assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    }
    assert!(trades.next().await.is_none());
    // The connection itself is usable.
    fixture.conn = restored;
    let _new = fixture.trades(&[samsung()]).await;
    assert!(!fixture.ws.anyone().await);
}

#[tokio::test]
async fn kiwoom_rt_44_a_token_rejected_while_reconnecting_is_reported_once_per_attempt() {
    let tokens = FakeTokens::new(&["first-token", "second-token"]);
    let with_tokens = {
        let tokens = tokens.clone();
        move |builder: RealtimeBuilder| builder.tokens(tokens)
    };
    let rest = FakeServer::start().await;
    let ws = WsServer::start().await;
    let kiwoom = client(&rest).await;
    let builder = with_tokens(kiwoom.realtime().url(ws.url()).timing(quick()));
    let (realtime, conn) = tokio::join!(builder.connect(), ws.logged_in());
    let mut fixture = Fixture {
        rest,
        ws,
        kiwoom,
        realtime: realtime.unwrap(),
        conn,
    };
    let mut trades = fixture.trades(&[samsung()]).await;
    drop(fixture.conn);

    let mut refused = fixture.ws.accept().await;
    assert_eq!(refused.login_request().await, "first-token");
    refused.send(TOKEN_REJECTED).await;
    // The next attempt logs in with the token the client holds then.
    let mut restored = fixture.ws.accept().await;
    assert_eq!(restored.login().await, "second-token");
    restored.accept(TRADES, &["005930"]).await;

    assert_eq!(next(&mut trades).await, Update::Gap(Gap::Reconnected));
    assert_eq!(tokens.rejected(), ["first-token"]);
    let _ = (&fixture.rest, &fixture.kiwoom);
}

#[tokio::test]
async fn kiwoom_rt_45_a_key_that_logged_in_elsewhere_ends_the_connection_for_good() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let mut books = fixture.order_books(&[hynix()]).await;

    fixture.conn.send(REPLACED).await;
    fixture.conn.0.close(None).await.ok();

    for error in [
        trades.next().await.unwrap().unwrap_err(),
        books.next().await.unwrap().unwrap_err(),
        sub_trades(&fixture.realtime, vec![hynix()])
            .await
            .unwrap_err(),
        sub_order_books_on(&fixture.realtime, vec![samsung()], Venue::Krx)
            .await
            .unwrap_err(),
    ] {
        assert_eq!(error.kind(), ErrorKind::Configuration);
    }
    assert!(
        !fixture.ws.anyone().await,
        "it does not fight for the connection"
    );
}

#[tokio::test]
async fn kiwoom_rt_45_the_notice_ends_a_call_that_is_waiting_too() {
    let mut fixture = connected().await;

    let (error, ()) = tokio::join!(sub_trades(&fixture.realtime, vec![samsung()]), async {
        fixture.conn.request().await;
        fixture.conn.send(REPLACED).await;
    });

    assert_eq!(error.unwrap_err().kind(), ErrorKind::Configuration);
    assert!(!fixture.ws.anyone().await);
}

#[tokio::test]
async fn kiwoom_rt_46_subscribing_while_the_connection_is_down_fails_at_once() {
    let slow = |builder: RealtimeBuilder| {
        builder.timing(Timing {
            backoff: Duration::from_secs(60),
            backoff_max: Duration::from_secs(60),
            ..quick()
        })
    };
    let mut fixture = connected_with(slow).await;
    let _trades = fixture.trades(&[samsung()]).await;
    drop(fixture.conn);
    // The first attempt fails, and the next one is a minute away.
    let mut attempt = fixture.ws.accept().await;
    attempt.login_request().await;
    drop(attempt);

    let started = std::time::Instant::now();
    let error = tokio::time::timeout(SOON, async {
        loop {
            match sub_trades(&fixture.realtime, vec![hynix()]).await {
                Err(error) if error.to_string().contains("reconnecting") => return error,
                // The attempt in progress had not been given up yet.
                Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
                Ok(_) => panic!("there is no connection to subscribe on"),
            }
        }
    })
    .await
    .unwrap();

    assert_eq!(error.kind(), ErrorKind::Transport);
    assert!(started.elapsed() < SOON);
}

#[tokio::test]
async fn kiwoom_rt_47_losses_and_reconnections_are_logged_without_the_token() {
    let (log, _guard) = capture_log();
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;

    drop(fixture.conn);
    let mut restored = fixture.ws.logged_in().await;
    restored.accept(TRADES, &["005930"]).await;
    assert_eq!(next(&mut trades).await, Update::Gap(Gap::Reconnected));

    let text = log.text();
    assert!(text.contains("the realtime connection was lost"), "{text}");
    assert!(
        text.contains("the realtime connection is restored"),
        "{text}"
    );
    assert!(!text.contains(TOKEN), "{text}");
}

#[tokio::test]
async fn kiwoom_rt_48_another_notice_is_logged_and_the_close_is_a_loss() {
    let (log, _guard) = capture_log();
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;

    fixture
        .conn
        .send(r#"{"trnm":"SYSTEM","code":"R10002","message":"사용자 프로그램으로부터 Heartbeat(연결유지) 메시지가 오지않아서 접속을 종료합니다"}"#)
        .await;
    fixture
        .conn
        .send(r#"{"trnm":"SYSTEM","code":"a code that is not plain <>","message":"x"}"#)
        .await;
    fixture.conn.0.close(None).await.unwrap();

    let mut restored = fixture.ws.logged_in().await;
    restored.accept(TRADES, &["005930"]).await;
    assert_eq!(next(&mut trades).await, Update::Gap(Gap::Reconnected));
    let text = log.text();
    assert!(text.contains("the realtime server sent a notice"), "{text}");
    assert!(text.contains("R10002"), "{text}");
    assert!(!text.contains("not plain"), "{text}");
    assert!(!text.contains("Heartbeat"), "{text}");
}

// ---- Types ----

#[tokio::test]
async fn kiwoom_rt_50_debug_output_shows_the_address_and_the_items() {
    let mut fixture = connected().await;
    let _trades = fixture.trades(&[samsung(), hynix()]).await;
    let _books = fixture.order_books(&[samsung()]).await;

    let shown = format!("{:?}", fixture.realtime);

    assert!(
        shown.contains(&format!("ws://{}", fixture.ws.address)),
        "{shown}"
    );
    assert!(shown.contains("items: 2"), "{shown}");
    let builder = format!(
        "{:?}",
        fixture.kiwoom.realtime().url("wss://secret-host.example")
    );
    assert!(!builder.contains("secret-host"), "{builder}");
}

#[test]
fn kiwoom_rt_53_connecting_outside_a_runtime_is_a_configuration_error() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let builder = runtime.block_on(async {
        let rest = FakeServer::start().await;
        client(&rest).await.realtime()
    });

    let mut connect = Box::pin(builder.connect());
    let mut context = Context::from_waker(Waker::noop());
    let Poll::Ready(Err(error)) = connect.as_mut().poll(&mut context) else {
        panic!("it should fail at once");
    };

    assert_eq!(error.kind(), ErrorKind::Configuration);
}

#[tokio::test]
async fn kiwoom_rt_54_a_registration_waits_for_the_answer_to_the_one_before() {
    let mut fixture = connected().await;

    let (first, second, ()) = tokio::join!(
        sub_trades(&fixture.realtime, vec![samsung()]),
        sub_trades(&fixture.realtime, vec![hynix()]),
        async {
            fixture.conn.request().await;
            assert!(fixture.conn.quiet().await, "the second waits");
            fixture.conn.send(REG_OK).await;
            fixture.conn.request().await;
            fixture.conn.send(REG_OK).await;
        }
    );

    let _kept = (first.unwrap(), second.unwrap());
}

#[tokio::test]
async fn kiwoom_rt_54_registrations_and_unregistrations_keep_their_distance() {
    let pace = Duration::from_millis(250);
    let paced = move |builder: RealtimeBuilder| builder.timing(Timing { pace, ..quick() });
    let mut fixture = connected_with(paced).await;
    // Timers may fire a little early against the wall clock.
    let least = pace - Duration::from_millis(30);

    let started = std::time::Instant::now();
    let first = fixture.trades(&[samsung()]).await;
    let second = fixture.trades(&[hynix()]).await;
    let mut third = fixture.order_books(&[samsung()]).await;
    assert!(started.elapsed() >= least * 2, "{:?}", started.elapsed());

    drop(first);
    drop(second);
    assert_eq!(fixture.conn.request().await.0, "REMOVE");
    let removed = std::time::Instant::now();
    // Data is delivered while the second unregistration waits its turn.
    fixture
        .conn
        .send(&real(&[book_entry("005930", 1000)]))
        .await;
    assert!(matches!(next(&mut third).await, Update::Data(_)));
    assert_eq!(fixture.conn.request().await.0, "REMOVE");
    assert!(removed.elapsed() >= least, "{:?}", removed.elapsed());
}

#[tokio::test]
async fn kiwoom_rt_57_an_ended_subscription_stays_ended() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    fixture.conn.send(REPLACED).await;

    assert!(trades.next().await.unwrap().is_err());
    for _ in 0..3 {
        assert!(trades.next().await.is_none());
    }
}

// ---- Order updates ----

fn number(text: &str) -> Quantity {
    text.parse().unwrap()
}

fn won(text: &str) -> Price {
    text.parse().unwrap()
}

#[tokio::test]
async fn kiwoom_rt_60_order_updates_are_subscribed_once_per_connection() {
    let mut fixture = connected().await;
    let updates = fixture.order_updates().await;

    let again = fixture.realtime.order_updates().await.unwrap_err();
    assert_eq!(again.kind(), ErrorKind::InvalidRequest);
    assert!(fixture.conn.quiet().await);

    drop(updates);
    assert_eq!(
        fixture.conn.request().await,
        asked("REMOVE", &[(UPDATES, &[""])])
    );
    let _again = fixture.order_updates().await;
}

#[tokio::test]
async fn kiwoom_rt_60_order_updates_take_no_place_in_the_limit() {
    let mut fixture = connected().await;
    let updates = fixture.order_updates().await;
    assert!(format!("{:?}", fixture.realtime).contains("items: 0"));
    let symbols: Vec<Symbol> = (0..200)
        .map(|index| Symbol::kr(&format!("{index:06}")).unwrap())
        .collect();

    // All 200 places are still free, and a full connection still takes order updates.
    let _trades = fixture.trades(&symbols).await;
    drop(updates);
    assert_eq!(fixture.conn.request().await.0, "REMOVE");
    let _again = fixture.order_updates().await;
}

#[tokio::test]
async fn kiwoom_rt_63_an_order_update_is_read_from_its_values() {
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;
    // The item of the entry does not matter.
    let mut without_item = update_entry(&[
        ("9203", "0000102"),
        ("904", "0000101"),
        ("905", "-매도정정"),
        ("907", "1"),
        ("902", "2"),
    ]);
    without_item.as_object_mut().unwrap().remove("item");
    let cancel = update_entry(&[("905", " 매수취소"), ("904", "0000102"), ("901", "0")]);

    fixture
        .conn
        .send(&real(&[update_entry(&[]), without_item, cancel]))
        .await;

    let first = data(next(&mut updates).await);
    let today = kst::today(Timestamp::now());
    assert_eq!(
        first,
        OrderUpdate {
            order_number: "0000101".to_owned(),
            original: None,
            kind: OrderKind::New,
            symbol: samsung(),
            side: Side::Buy,
            order_quantity: number("3"),
            open_quantity: number("3"),
            time: kst::at(today, "093657").unwrap(),
            event: OrderEvent::Accepted {
                quantity: number("3"),
                price: Some(won("165200")),
            },
        }
    );
    let amend = data(next(&mut updates).await);
    assert_eq!(amend.order_number, "0000102");
    assert_eq!(amend.original.as_deref(), Some("0000101"));
    assert_eq!((amend.kind, amend.side), (OrderKind::Amend, Side::Sell));
    assert_eq!(amend.open_quantity, number("2"));
    let cancel = data(next(&mut updates).await);
    assert_eq!((cancel.kind, cancel.side), (OrderKind::Cancel, Side::Buy));
}

#[tokio::test]
async fn kiwoom_rt_63_an_update_that_cannot_be_read_becomes_a_gap() {
    let (log, _guard) = capture_log();
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;
    let broken = [
        ("9203", ""),
        ("9203", "secret-value"),
        ("904", ""),
        ("905", "+"),
        ("907", "3"),
        ("9001", ""),
        ("900", ""),
        ("902", "-1"),
        ("908", "256199"),
        ("901", "x"),
    ];
    let entries: Vec<Value> = broken
        .iter()
        .map(|change| update_entry(&[*change]))
        .collect();

    fixture.conn.send(&real(&entries)).await;

    assert_eq!(
        next(&mut updates).await,
        Update::Gap(Gap::Unreadable { count: 10 })
    );
    let text = log.text();
    assert!(!text.contains("secret-value"), "{text}");
}

#[tokio::test]
async fn kiwoom_rt_64_the_event_follows_the_status() {
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;
    let accepted = |price: Option<&str>| OrderEvent::Accepted {
        quantity: number("3"),
        price: price.map(won),
    };
    let fill = [
        ("913", "체결"),
        ("902", "1"),
        ("903", "366600"),
        ("909", "1"),
        ("910", "183300"),
        ("911", "9"),
        ("914", "183300"),
        ("915", "2"),
    ];
    let mut unpriced = fill;
    unpriced[6] = ("914", "0");
    let cases = [
        (vec![], Some(accepted(Some("165200")))),
        (vec![("901", "0")], Some(accepted(None))),
        // A market order has no price whatever the field holds.
        (vec![("906", "시장가")], Some(accepted(None))),
        (
            vec![("913", "확인"), ("905", "+매수정정")],
            Some(OrderEvent::Confirmed {
                quantity: number("3"),
                price: Some(won("165200")),
            }),
        ),
        (
            vec![("913", "확인"), ("905", " 매수취소"), ("901", "0")],
            Some(OrderEvent::Confirmed {
                quantity: number("3"),
                price: None,
            }),
        ),
        (
            fill.to_vec(),
            Some(OrderEvent::Filled {
                quantity: number("2"),
                price: won("183300"),
            }),
        ),
        (vec![("913", "거부")], Some(OrderEvent::Rejected)),
        (unpriced.to_vec(), None),
        (vec![("913", "체결")], None),
        (vec![("913", "취소")], None),
        (vec![("913", "")], None),
    ];

    for (changes, expected) in cases {
        fixture.conn.send(&real(&[update_entry(&changes)])).await;
        match (next(&mut updates).await, expected) {
            (Update::Data(update), Some(event)) => assert_eq!(update.event, event),
            (update, None) => {
                assert_eq!(
                    update,
                    Update::Gap(Gap::Unreadable { count: 1 }),
                    "{changes:?}"
                );
            }
            (update, Some(_)) => panic!("{changes:?} gave {update:?}"),
        }
    }
}

#[tokio::test]
async fn kiwoom_rt_65_the_time_is_on_the_korean_date_of_arrival() {
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;
    let before = kst::today(Timestamp::now());

    fixture
        .conn
        .send(&real(&[update_entry(&[("908", "000001")])]))
        .await;

    let time = data(next(&mut updates).await).time;
    let after = kst::today(Timestamp::now());
    assert!(
        [before, after]
            .map(|day| kst::at(day, "000001"))
            .contains(&Some(time))
    );
}

#[tokio::test]
async fn kiwoom_rt_66_every_update_reaches_the_one_subscription_in_order() {
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let mut other = update_entry(&[("9203", "0000002"), ("9001", "000660")]);
    other["item"] = "000660".into();
    let same = update_entry(&[("9203", "0000003")]);

    fixture
        .conn
        .send(&real(&[
            update_entry(&[("9203", "0000001")]),
            trade_entry("005930", "093657", "+100", "+1", "KRX"),
            other,
            same.clone(),
            same,
        ]))
        .await;

    for expected in ["0000001", "0000002", "0000003", "0000003"] {
        assert_eq!(data(next(&mut updates).await).order_number, expected);
    }
    assert_eq!(price_of(&next(&mut trades).await), 100);
    assert!(nothing(&mut trades).await);
}

#[tokio::test]
async fn kiwoom_rt_67_updates_are_plain_values_without_the_account() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}
    assert_value::<OrderUpdate>();
    assert_value::<OrderEvent>();
    let (log, _guard) = capture_log();
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;

    fixture
        .conn
        .send(&real(&[update_entry(&[]), update_entry(&[("913", "?")])]))
        .await;

    let update = data(next(&mut updates).await);
    assert!(matches!(next(&mut updates).await, Update::Gap(_)));
    let json = serde_json::to_string(&update).unwrap();
    for text in [format!("{update:?}"), json, log.text()] {
        assert!(!text.contains("9876543210"), "{text}");
    }
}

#[tokio::test]
async fn kiwoom_rt_68_order_updates_are_registered_again_after_a_reconnection() {
    let mut fixture = connected().await;
    let _trades = fixture.trades(&[samsung()]).await;
    let mut updates = fixture.order_updates().await;

    drop(fixture.conn);
    let mut restored = fixture.ws.accept().await;
    restored.login().await;

    assert_eq!(
        restored.request().await,
        asked("REG", &[(TRADES, &["005930"]), (UPDATES, &[""])])
    );
    restored.send(REG_OK).await;
    assert_eq!(next(&mut updates).await, Update::Gap(Gap::Reconnected));
    restored.send(&real(&[update_entry(&[])])).await;
    assert_eq!(data(next(&mut updates).await).order_number, "0000101");
}

#[tokio::test]
async fn kiwoom_rt_69_the_order_an_amend_took_is_delivered_with_nothing_open() {
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;
    // The message measured for an amend.
    let amend = [
        ("9203", "0000102"),
        ("904", "0000101"),
        ("905", "+매수정정"),
        ("901", "165300"),
        ("908", "093701"),
    ];
    let mut confirmed = amend.to_vec();
    confirmed.push(("913", "확인"));

    fixture
        .conn
        .send(&real(&[
            update_entry(&amend),
            update_entry(&confirmed),
            update_entry(&[("902", "0")]),
        ]))
        .await;

    let accepted = data(next(&mut updates).await);
    assert!(matches!(accepted.event, OrderEvent::Accepted { .. }));
    let confirmed = data(next(&mut updates).await);
    assert!(matches!(confirmed.event, OrderEvent::Confirmed { .. }));
    assert_eq!(confirmed.open_quantity, number("3"));
    let original = data(next(&mut updates).await);
    assert_eq!(original.order_number, "0000101");
    assert!(matches!(original.event, OrderEvent::Accepted { .. }));
    assert_eq!(original.open_quantity, number("0"));
    assert!(original.time < confirmed.time);
}
