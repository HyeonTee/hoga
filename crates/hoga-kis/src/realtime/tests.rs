//! Tests for the realtime connection. `kis_rt_N` in a test name refers to `KIS-RT-N` in the
//! spec.
//!
//! A fake WebSocket server plays the broker's side, and each test drives it by hand. The
//! messages have the shape measured on the paper server on 2026-12-22; the values are made up.

use std::net::SocketAddr;
use std::task::Waker;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use hoga_core::{LiveReadOnly, LiveTrading, Paper, RateLimiter};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio::sync::mpsc;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use super::connection::Timing;
use super::*;
use crate::client::tests::{APP_SECRET, issued, paper};
use crate::http::test_server::{FakeServer, Reply};
use crate::order_book::Level;
use crate::test_log::capture_log;

const APPROVAL_KEY: &str = "0a1b2c3d-1111-2222-3333-444455556666";
const SECOND_KEY: &str = "9f8e7d6c-aaaa-bbbb-cccc-ddddeeeeffff";
/// How every app key of the test clients begins.
const APP_KEY_PREFIX: &str = "PSclient-test-app-key";
const TRADES: &str = "H0STCNT0";
const BOOKS: &str = "H0STASP0";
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

/// Waits short enough for tests.
fn quick() -> Timing {
    Timing {
        answer: Duration::from_millis(300),
        idle: Duration::from_secs(30),
        backoff: Duration::from_millis(20),
        backoff_max: Duration::from_millis(40),
    }
}

/// The broker's side of the WebSocket connection.
struct WsServer {
    address: SocketAddr,
    accepted: Mutex<mpsc::UnboundedReceiver<Conn>>,
}

struct Conn(WebSocketStream<TcpStream>);

impl WsServer {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (sender, accepted) = mpsc::unbounded_channel();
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
        format!("ws://{}", self.address)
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

    /// The next subscription message, as `(tr_type, tr_id, tr_key)`.
    async fn request(&mut self) -> (String, String, String) {
        let message: Value = serde_json::from_str(&self.text().await).unwrap();
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        (
            text(&message["header"]["tr_type"]),
            text(&message["body"]["input"]["tr_id"]),
            text(&message["body"]["input"]["tr_key"]),
        )
    }

    /// Receives a subscription for `tr_id` and `key` and accepts it.
    async fn accept(&mut self, tr_id: &str, key: &str) {
        assert_eq!(self.request().await, ("1".into(), tr_id.into(), key.into()));
        self.send(&answer(tr_id, key, "0", "OPSP0000", "SUBSCRIBE SUCCESS"))
            .await;
    }

    /// Whether nothing arrives within a short while.
    async fn quiet(&mut self) -> bool {
        tokio::time::timeout(A_WHILE, self.0.next()).await.is_err()
    }
}

fn answer(tr_id: &str, key: &str, rt_cd: &str, code: &str, message: &str) -> String {
    json!({
        "header": {"tr_id": tr_id, "tr_key": key, "encrypt": "N"},
        "body": {"rt_cd": rt_cd, "msg_cd": code, "msg1": message}
    })
    .to_string()
}

/// A trade record of 47 fields.
fn trade_record(code: &str, time: &str, price: &str, quantity: &str) -> String {
    let mut fields = vec!["0".to_owned(); 47];
    fields[0] = code.into();
    fields[1] = time.into();
    fields[2] = price.into();
    fields[3] = "5".into();
    fields[4] = "-3600".into();
    fields[5] = "-1.94".into();
    fields[12] = quantity.into();
    fields[13] = "2502332".into();
    fields[14] = "458602335250".into();
    fields[33] = "20261222".into();
    fields[44] = String::new();
    fields.join("^")
}

/// An order book record of 63 fields with three levels a side.
fn book_record(code: &str, best_ask: u32) -> String {
    let mut fields = vec!["0".to_owned(); 63];
    fields[0] = code.into();
    fields[1] = "092612".into();
    for level in 0..3_u32 {
        let index = level as usize;
        fields[3 + index] = (best_ask + 100 * level).to_string();
        fields[13 + index] = (best_ask - 100 * (level + 1)).to_string();
        fields[23 + index] = (10 + level).to_string();
        fields[33 + index] = (20 + level).to_string();
    }
    fields[43] = "33".into();
    fields[44] = "63".into();
    fields.join("^")
}

fn data(tr_id: &str, records: &[String]) -> String {
    format!("0|{tr_id}|{:03}|{}", records.len(), records.join("^"))
}

fn approval(key: &str) -> Reply {
    Reply::json(200, &json!({"approval_key": key}).to_string())
}

async fn kis(rest: &FakeServer, replies: impl IntoIterator<Item = Reply>) -> Kis<Paper> {
    rest.script(std::iter::once(issued()).chain(replies));
    paper(rest)
        .rate_limiter(RateLimiter::unlimited())
        .token_in_memory()
        .build()
        .await
        .unwrap()
}

/// A connected client and the server's end of its connection.
struct Fixture {
    rest: FakeServer,
    ws: WsServer,
    kis: Kis<Paper>,
    realtime: Realtime,
    conn: Conn,
}

async fn connected_with(
    configure: impl FnOnce(RealtimeBuilder<PlaintextAllowed>) -> RealtimeBuilder<PlaintextAllowed>,
) -> Fixture {
    let rest = FakeServer::start().await;
    let ws = WsServer::start().await;
    let kis = kis(&rest, [approval(APPROVAL_KEY), approval(SECOND_KEY)]).await;
    let builder = kis
        .realtime()
        .allow_plaintext()
        .url(ws.url())
        .timing(quick());
    let realtime = configure(builder).connect().await.unwrap();
    let conn = ws.accept().await;
    Fixture {
        rest,
        ws,
        kis,
        realtime,
        conn,
    }
}

async fn connected() -> Fixture {
    connected_with(|builder| builder).await
}

impl Fixture {
    /// Subscribes to the trades of the symbols, with the server accepting.
    async fn trades(&mut self, symbols: &[Symbol]) -> Subscription<Trade> {
        let (subscription, ()) = tokio::join!(self.realtime.trades(symbols), async {
            for symbol in symbols {
                self.conn.accept(TRADES, symbol.code()).await;
            }
        });
        subscription.unwrap()
    }

    async fn order_books(&mut self, symbols: &[Symbol]) -> Subscription<OrderBook> {
        let (subscription, ()) = tokio::join!(self.realtime.order_books(symbols), async {
            for symbol in symbols {
                self.conn.accept(BOOKS, symbol.code()).await;
            }
        });
        subscription.unwrap()
    }
}

/// The number of connection key requests the REST server received.
fn approvals(rest: &FakeServer) -> usize {
    rest.requests()
        .iter()
        .filter(|request| request.target == "/oauth2/Approval")
        .count()
}

async fn sub_trades(realtime: &Realtime, symbols: Vec<Symbol>) -> Result<Subscription<Trade>> {
    realtime.trades(&symbols).await
}

async fn sub_order_books(
    realtime: &Realtime,
    symbols: Vec<Symbol>,
) -> Result<Subscription<OrderBook>> {
    realtime.order_books(&symbols).await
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

fn price_of(update: &Update<Trade>) -> u32 {
    match update {
        Update::Data(trade) => trade.price.to_string().parse().unwrap(),
        other => panic!("not a record: {other:?}"),
    }
}

// ---- Setting up and connecting ----

#[tokio::test]
async fn kis_rt_1_every_mode_can_set_up_realtime_and_nothing_is_sent() {
    fn check<M: Mode>(kis: &Kis<M>) -> RealtimeBuilder<NoPlaintext> {
        kis.realtime()
    }
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;

    let rest = FakeServer::start().await;
    let ws = WsServer::start().await;
    let kis = kis(&rest, [approval(APPROVAL_KEY)]).await;
    let before = rest.requests().len();

    let builder = kis.realtime().allow_plaintext().url(ws.url());
    assert_eq!(rest.requests().len(), before);
    assert!(!ws.anyone().await);

    // The builder does not borrow the client.
    drop(kis);
    builder.connect().await.unwrap();
}

#[tokio::test]
async fn kis_rt_3_only_ws_addresses_are_accepted() {
    assert_eq!(
        Site::Paper.realtime_url(),
        "ws://ops.koreainvestment.com:31000"
    );
    assert_eq!(
        Site::Live.realtime_url(),
        "ws://ops.koreainvestment.com:21000"
    );

    let rest = FakeServer::start().await;
    let kis = kis(&rest, []).await;
    let before = rest.requests().len();
    for url in [
        "wss://secret-host.example:1",
        "http://secret-host.example",
        "ws://user:secret-word@secret-host.example",
        "secret-host.example:31000",
        "ws://",
    ] {
        let error = kis
            .realtime()
            .allow_plaintext()
            .url(url)
            .connect()
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Configuration, "{url}");
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("secret"), "{shown}");
    }
    assert_eq!(rest.requests().len(), before, "nothing was requested");
}

#[tokio::test]
async fn kis_rt_4_the_connection_key_is_requested_once() {
    let fixture = connected().await;
    let requests = fixture.rest.requests();
    let request = requests
        .iter()
        .find(|request| request.target == "/oauth2/Approval")
        .unwrap();
    assert_eq!(request.method, "POST");
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(body["grant_type"], "client_credentials");
    assert!(body["appkey"].as_str().unwrap().starts_with(APP_KEY_PREFIX));
    assert_eq!(body["secretkey"], APP_SECRET);
    assert_eq!(body.as_object().unwrap().len(), 3);
    assert_eq!(approvals(&fixture.rest), 1);

    // A failure is not retried, and a response without the key cannot be used.
    for (reply, kind) in [
        (Reply::json(500, "busy"), None),
        (
            Reply::json(200, r#"{"approval_key":""}"#),
            Some(ErrorKind::Decode),
        ),
        (
            Reply::json(200, r#"{"other":"x"}"#),
            Some(ErrorKind::Decode),
        ),
    ] {
        let rest = FakeServer::start().await;
        let ws = WsServer::start().await;
        let kis = kis(&rest, [reply, approval(APPROVAL_KEY)]).await;
        let before = rest.requests().len();

        let error = kis
            .realtime()
            .allow_plaintext()
            .url(ws.url())
            .connect()
            .await
            .unwrap_err();

        if let Some(kind) = kind {
            assert_eq!(error.kind(), kind);
        }
        assert_eq!(rest.requests().len(), before + 1);
        assert!(!ws.anyone().await, "no connection without a key");
    }
}

#[tokio::test]
async fn kis_rt_5_connecting_opens_the_socket_and_sends_nothing() {
    let mut fixture = connected().await;
    assert!(fixture.conn.quiet().await);

    // An address nobody listens on.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed = format!("ws://{}", listener.local_addr().unwrap());
    drop(listener);
    let rest = FakeServer::start().await;
    let kis = kis(&rest, [approval(APPROVAL_KEY)]).await;

    let error = kis
        .realtime()
        .allow_plaintext()
        .url(closed)
        .connect()
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Transport);
}

#[tokio::test]
async fn kis_rt_6_one_connection_per_key_and_address_in_a_process() {
    let fixture = connected().await;
    let again = || {
        fixture
            .kis
            .realtime()
            .allow_plaintext()
            .url(fixture.ws.url())
            .connect()
    };

    let error = again().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Configuration);
    assert_eq!(approvals(&fixture.rest), 1, "no key was requested for it");
    assert!(!fixture.ws.anyone().await);

    // A clone shares the connection, and once all are gone the place is free again.
    let clone = fixture.realtime.clone();
    drop(fixture.realtime);
    assert_eq!(again().await.unwrap_err().kind(), ErrorKind::Configuration);
    drop(clone);
    again().await.unwrap();
}

#[tokio::test]
async fn kis_rt_7_the_connection_key_stays_out_of_errors_logs_and_debug_output() {
    let (log, _guard) = capture_log();
    let mut fixture = connected().await;
    let builder = fixture.kis.realtime().allow_plaintext();

    // The broker repeats the key in the message that rejects it.
    let message = format!("invalid approval : {APPROVAL_KEY}");
    let (error, ()) = tokio::join!(sub_trades(&fixture.realtime, vec![samsung()]), async {
        fixture.conn.request().await;
        fixture
            .conn
            .send(&answer(TRADES, "005930", "1", "OPSP0099", &message))
            .await;
    });
    let error = error.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Other);
    let shown = format!(
        "{error} {error:?} {:?} {builder:?} {}",
        fixture.realtime,
        log.text()
    );
    assert!(shown.contains("OPSP0099"), "{shown}");
    for secret in [APPROVAL_KEY, APP_KEY_PREFIX, APP_SECRET] {
        assert!(!shown.contains(secret), "{shown}");
    }
}

#[tokio::test]
async fn kis_rt_8_dropping_every_handle_closes_the_connection() {
    fn assert_send<T: Send>(_: &T) {}
    let mut fixture = connected().await;
    let trades = fixture.trades(&[samsung()]).await;
    assert_send(&fixture.realtime);
    assert_send(&trades);
    assert_send(&sub_trades(&fixture.realtime, vec![hynix()]));
    assert_send(&fixture.kis.realtime().allow_plaintext().connect());

    // A subscription alone keeps the connection.
    drop(fixture.realtime);
    assert!(fixture.conn.quiet().await);

    drop(trades);
    // The socket goes away with the task; the server sees the end of the stream.
    tokio::time::timeout(SOON, async {
        while let Some(Ok(_)) = fixture.conn.0.next().await {}
    })
    .await
    .expect("the connection stayed open");
}

// ---- Subscribing ----

#[tokio::test]
async fn kis_rt_10_the_plain_methods_ask_for_krx() {
    let mut fixture = connected().await;

    let (trades, ()) = tokio::join!(
        sub_trades(&fixture.realtime, vec![samsung()]),
        fixture.conn.accept("H0STCNT0", "005930")
    );
    let (books, ()) = tokio::join!(
        sub_order_books(&fixture.realtime, vec![samsung()]),
        fixture.conn.accept("H0STASP0", "005930")
    );

    let _kept = trades.unwrap();
    let _kept = books.unwrap();
}

#[tokio::test]
async fn kis_rt_11_the_tr_id_follows_the_kind_and_the_source() {
    let mut fixture = connected().await;
    let sources = [
        (QuoteSource::Venue(Venue::Krx), "H0STCNT0", "H0STASP0"),
        (QuoteSource::Venue(Venue::Nxt), "H0NXCNT0", "H0NXASP0"),
        (QuoteSource::Consolidated, "H0UNCNT0", "H0UNASP0"),
    ];
    let mut kept = Vec::new();
    for (source, trades, books) in sources {
        let (subscription, ()) = tokio::join!(
            sub_trades_on(&fixture.realtime, vec![samsung()], source),
            fixture.conn.accept(trades, "005930")
        );
        kept.push(subscription.unwrap());
        let (subscription, ()) = tokio::join!(
            sub_order_books_on(&fixture.realtime, vec![samsung()], source),
            fixture.conn.accept(books, "005930")
        );
        drop(subscription.unwrap());
        assert_eq!(fixture.conn.request().await.0, "2");
    }
}

#[tokio::test]
async fn kis_rt_12_symbols_are_checked_and_deduplicated_before_sending() {
    let mut fixture = connected().await;

    let empty = sub_trades(&fixture.realtime, vec![]).await.unwrap_err();
    assert_eq!(empty.kind(), ErrorKind::InvalidRequest);
    assert!(fixture.conn.quiet().await);

    let (subscription, ()) = tokio::join!(
        sub_trades(&fixture.realtime, vec![samsung(), hynix(), samsung()]),
        async {
            fixture.conn.accept(TRADES, "005930").await;
            fixture.conn.accept(TRADES, "000660").await;
        }
    );
    let _kept = subscription.unwrap();
    assert!(
        fixture.conn.quiet().await,
        "the repeated symbol was sent once"
    );
}

#[tokio::test]
async fn kis_rt_13_a_subscription_message_has_the_measured_shape() {
    let mut fixture = connected().await;

    let (subscription, message) =
        tokio::join!(sub_trades(&fixture.realtime, vec![samsung()]), async {
            let message: Value = serde_json::from_str(&fixture.conn.text().await).unwrap();
            fixture
                .conn
                .send(&answer(
                    TRADES,
                    "005930",
                    "0",
                    "OPSP0000",
                    "SUBSCRIBE SUCCESS",
                ))
                .await;
            message
        });
    let _kept = subscription.unwrap();

    assert_eq!(
        message,
        json!({
            "header": {
                "approval_key": APPROVAL_KEY,
                "custtype": "P",
                "tr_type": "1",
                "content-type": "utf-8"
            },
            "body": {"input": {"tr_id": "H0STCNT0", "tr_key": "005930"}}
        })
    );
}

#[tokio::test]
async fn kis_rt_14_subscribing_returns_what_the_broker_answered() {
    let mut fixture = connected().await;

    // It does not return before the answer.
    let waiting =
        tokio::time::timeout(A_WHILE / 3, sub_trades(&fixture.realtime, vec![samsung()])).await;
    assert!(waiting.is_err());
    // The abandoned call takes its subscription back once the answer has come.
    fixture.conn.accept(TRADES, "005930").await;
    assert_eq!(fixture.conn.request().await.0, "2");

    for (code, kind) in [
        ("OPSP0008", ErrorKind::InvalidRequest),
        ("OPSP0009", ErrorKind::Other),
    ] {
        let (error, ()) = tokio::join!(sub_trades(&fixture.realtime, vec![samsung()]), async {
            fixture.conn.request().await;
            fixture
                .conn
                .send(&answer(TRADES, "005930", "1", code, "refused"))
                .await;
        });
        let error = error.unwrap_err();
        assert_eq!(error.kind(), kind, "{code}");
        if kind == ErrorKind::Other {
            assert!(error.to_string().contains(code), "{error}");
        }
    }

    // No answer at all. The connection is treated as lost.
    let silent = sub_trades(&fixture.realtime, vec![samsung()])
        .await
        .unwrap_err();
    assert_eq!(silent.kind(), ErrorKind::Transport);
}

#[tokio::test]
async fn kis_rt_15_a_subscription_that_fails_partway_is_taken_back() {
    let mut fixture = connected().await;

    let (error, ()) = tokio::join!(
        sub_trades(&fixture.realtime, vec![samsung(), hynix()]),
        async {
            fixture.conn.accept(TRADES, "005930").await;
            fixture.conn.request().await;
            fixture
                .conn
                .send(&answer(TRADES, "000660", "1", "OPSP0009", "refused"))
                .await;
        }
    );

    error.unwrap_err();
    assert_eq!(
        fixture.conn.request().await,
        ("2".into(), TRADES.into(), "005930".into())
    );
    assert!(
        fixture.conn.quiet().await,
        "the refused symbol is not unsubscribed"
    );
    // Nothing is left behind: the same symbols can be subscribed again.
    let _kept = fixture.trades(&[samsung(), hynix()]).await;
}

#[tokio::test]
async fn kis_rt_16_the_connection_carries_at_most_41_subscriptions() {
    let mut fixture = connected().await;
    let symbols: Vec<Symbol> = (1..=41)
        .map(|number| Symbol::kr(&format!("{number:06}")).unwrap())
        .collect();
    let _full = fixture.trades(&symbols).await;
    assert!(format!("{:?}", fixture.realtime).contains("subscriptions: 41"));

    // The limit is shared by trades and order books.
    let error = sub_order_books(&fixture.realtime, vec![samsung()])
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(fixture.conn.quiet().await, "nothing was sent");
}

#[tokio::test]
async fn kis_rt_17_a_symbol_is_subscribed_once_per_tr_id() {
    let mut fixture = connected().await;
    let first = fixture.trades(&[samsung()]).await;

    let error = sub_trades(&fixture.realtime, vec![hynix(), samsung()])
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(fixture.conn.quiet().await, "nothing was sent");

    // The order book of the same symbol is another subscription.
    let _books = fixture.order_books(&[samsung()]).await;
    drop(first);
    assert_eq!(fixture.conn.request().await.0, "2");
    let _kept = fixture.trades(&[samsung()]).await;
}

#[tokio::test]
async fn kis_rt_19_dropping_a_subscription_unsubscribes() {
    let mut fixture = connected().await;
    let trades = fixture.trades(&[samsung(), hynix()]).await;
    let mut books = fixture.order_books(&[samsung()]).await;

    drop(trades);

    assert_eq!(
        fixture.conn.request().await,
        ("2".into(), TRADES.into(), "005930".into())
    );
    assert_eq!(
        fixture.conn.request().await,
        ("2".into(), TRADES.into(), "000660".into())
    );
    assert!(format!("{:?}", fixture.realtime).contains("subscriptions: 1"));
    // Records that still arrive for it are discarded, and the rest goes on.
    let late = data(TRADES, &[trade_record("005930", "092611", "182000", "49")]);
    fixture.conn.send(&late).await;
    fixture
        .conn
        .send(&data(BOOKS, &[book_record("005930", 182_000)]))
        .await;
    assert!(matches!(next(&mut books).await, Update::Data(_)));
}

// ---- Receiving ----

#[tokio::test]
async fn kis_rt_20_a_message_that_does_not_divide_into_records_is_unreadable() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let good = trade_record("005930", "092611", "182000", "49");

    for broken in [
        format!("0|{TRADES}|002|{good}"),
        format!("0|{TRADES}|000|{good}"),
        format!("0|{TRADES}|x|{good}"),
        format!("0|{TRADES}|001"),
    ] {
        fixture.conn.send(&broken).await;
    }
    fixture.conn.send(&data(TRADES, &[good])).await;
    // The four are counted as one gap only once all of them have been taken in.
    flush(&mut fixture.conn).await;

    assert_eq!(
        next(&mut trades).await,
        Update::Gap(Gap::Unreadable { count: 4 })
    );
    assert_eq!(price_of(&next(&mut trades).await), 182_000);
}

#[tokio::test]
async fn kis_rt_21_a_trade_record_is_read_by_position() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;

    fixture
        .conn
        .send(&data(
            TRADES,
            &[trade_record("005930", "092611", "182000", "49")],
        ))
        .await;

    let Update::Data(trade) = next(&mut trades).await else {
        panic!("not a record");
    };
    assert_eq!(trade.symbol, samsung());
    // 09:26:11 on 2026-12-22 in Korean time is 00:26:11 UTC.
    assert_eq!(trade.time, "2026-12-22T00:26:11Z".parse().unwrap());
    assert_eq!(trade.price, Price::from(182_000_u32));
    assert_eq!(trade.quantity, Quantity::from(49_u32));
    assert_eq!(trade.change.to_string(), "-3600");
    assert_eq!(trade.change_rate.to_string(), "-1.94");
    assert_eq!(trade.volume, Quantity::from(2_502_332_u32));
    assert_eq!(trade.turnover, Amount::from(458_602_335_250_i64));
}

#[tokio::test]
async fn kis_rt_22_an_order_book_record_is_read_by_position() {
    let mut fixture = connected().await;
    let mut books = fixture.order_books(&[samsung()]).await;

    fixture
        .conn
        .send(&data(BOOKS, &[book_record("005930", 182_000)]))
        .await;

    let Update::Data(book) = next(&mut books).await else {
        panic!("not a record");
    };
    let level = |price: u32, quantity: u32| Level {
        price: Price::from(price),
        quantity: Quantity::from(quantity),
    };
    // Levels with a price of 0 are left out.
    assert_eq!(
        book.asks,
        [level(182_000, 10), level(182_100, 11), level(182_200, 12)]
    );
    assert_eq!(
        book.bids,
        [level(181_900, 20), level(181_800, 21), level(181_700, 22)]
    );
    assert_eq!(book.total_ask_quantity, Quantity::from(33_u32));
    assert_eq!(book.total_bid_quantity, Quantity::from(63_u32));
}

#[tokio::test]
async fn kis_rt_23_records_carry_the_source_of_their_subscription() {
    let mut fixture = connected().await;
    let (nxt, ()) = tokio::join!(
        sub_trades_on(&fixture.realtime, vec![samsung()], Venue::Nxt),
        fixture.conn.accept("H0NXCNT0", "005930")
    );
    let mut nxt = nxt.unwrap();
    let (all, ()) = tokio::join!(
        sub_order_books_on(
            &fixture.realtime,
            vec![samsung()],
            QuoteSource::Consolidated
        ),
        fixture.conn.accept("H0UNASP0", "005930")
    );
    let mut all = all.unwrap();

    fixture
        .conn
        .send(&data(
            "H0NXCNT0",
            &[trade_record("005930", "092611", "182000", "1")],
        ))
        .await;
    fixture
        .conn
        .send(&data("H0UNASP0", &[book_record("005930", 182_000)]))
        .await;

    let Update::Data(trade) = next(&mut nxt).await else {
        panic!("not a record");
    };
    let Update::Data(book) = next(&mut all).await else {
        panic!("not a record");
    };
    assert_eq!(trade.source, QuoteSource::Venue(Venue::Nxt));
    assert_eq!(
        (book.symbol, book.source),
        (samsung(), QuoteSource::Consolidated)
    );
}

#[tokio::test]
async fn kis_rt_24_records_reach_their_subscription_in_order() {
    let mut fixture = connected().await;
    let mut one = fixture.trades(&[samsung()]).await;
    let mut two = fixture.trades(&[hynix()]).await;

    // Several records in one message, for two subscriptions and for nobody.
    let records = [
        trade_record("005930", "092611", "100", "1"),
        trade_record("000660", "092611", "500", "1"),
        trade_record("035420", "092611", "900", "1"),
        trade_record("005930", "092612", "200", "1"),
        trade_record("005930", "092612", "300", "1"),
    ];
    fixture.conn.send(&data(TRADES, &records)).await;

    for expected in [100, 200, 300] {
        assert_eq!(price_of(&next(&mut one).await), expected);
    }
    assert_eq!(price_of(&next(&mut two).await), 500);
    assert!(nothing(&mut two).await);
}

#[tokio::test]
async fn kis_rt_25_an_error_item_ends_the_subscription() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    fixture
        .conn
        .send(&data(
            TRADES,
            &[trade_record("005930", "092611", "100", "1")],
        ))
        .await;
    fixture
        .conn
        .send(&answer(
            "(null)",
            "",
            "9",
            "OPSP8996",
            "ALREADY IN USE appkey",
        ))
        .await;

    // What was buffered comes first, then the error, then the end.
    assert!(matches!(trades.next().await, Some(Ok(Update::Data(_)))));
    assert!(matches!(trades.next().await, Some(Err(_))));
    assert!(trades.next().await.is_none());
}

#[tokio::test]
async fn kis_rt_26_unreadable_records_become_one_gap() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let mut other = fixture.trades(&[hynix()]).await;
    let good = trade_record("005930", "092611", "100", "1");
    let records = [
        trade_record("005930", "096199", "100", "1"),
        trade_record("005930", "092611", "1e5", "1"),
        "005930^092611^100".to_owned() + &"^0".repeat(44).replace("^0", "^"),
        good.clone(),
    ];
    assert_eq!(records[2].split('^').count(), 47);

    fixture.conn.send(&data(TRADES, &records)).await;
    // A record whose symbol cannot be read goes to every subscription of the tr_id.
    fixture
        .conn
        .send(&data(TRADES, &[trade_record("!", "092611", "100", "1")]))
        .await;
    fixture.conn.send(&data(TRADES, &[good])).await;

    assert_eq!(
        next(&mut trades).await,
        Update::Gap(Gap::Unreadable { count: 3 })
    );
    assert_eq!(price_of(&next(&mut trades).await), 100);
    assert_eq!(
        next(&mut trades).await,
        Update::Gap(Gap::Unreadable { count: 1 })
    );
    assert_eq!(price_of(&next(&mut trades).await), 100);
    assert_eq!(
        next(&mut other).await,
        Update::Gap(Gap::Unreadable { count: 1 })
    );
}

#[tokio::test]
async fn kis_rt_27_an_encrypted_message_is_not_read() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let records = [
        trade_record("005930", "092611", "100", "1"),
        trade_record("005930", "092611", "100", "1"),
    ];

    fixture
        .conn
        .send(&data(TRADES, &records).replacen('0', "1", 1))
        .await;

    assert_eq!(
        next(&mut trades).await,
        Update::Gap(Gap::Unreadable { count: 2 })
    );
}

#[tokio::test]
async fn kis_rt_28_the_keepalive_is_sent_back_as_it_came() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let ping = r#"{"header":{"tr_id":"PINGPONG","datetime":"20261222093218"}}"#;

    fixture.conn.send(ping).await;
    assert_eq!(fixture.conn.text().await, ping);

    // A control message that means nothing to hoga changes nothing.
    fixture.conn.send(r#"{"header":{"tr_id":"NEWS"}}"#).await;
    fixture.conn.send("{not json").await;
    fixture
        .conn
        .send(&data(
            TRADES,
            &[trade_record("005930", "092611", "100", "1")],
        ))
        .await;
    assert_eq!(price_of(&next(&mut trades).await), 100);
}

#[tokio::test]
async fn kis_rt_29_a_ping_frame_is_answered_and_binary_frames_are_ignored() {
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
    fixture
        .conn
        .send(&data(
            TRADES,
            &[trade_record("005930", "092611", "100", "1")],
        ))
        .await;
    assert_eq!(price_of(&next(&mut trades).await), 100);
}

// ---- Slow consumers ----

fn buffer_of(
    capacity: usize,
    mode: WhenFull,
) -> impl FnOnce(RealtimeBuilder<PlaintextAllowed>) -> RealtimeBuilder<PlaintextAllowed> {
    move |builder| {
        builder
            .buffer(NonZeroUsize::new(capacity).unwrap())
            .when_full(mode)
    }
}

/// Sends trades priced 1, 2, 3 and so on, one per message.
async fn send_trades(conn: &mut Conn, code: &str, prices: std::ops::RangeInclusive<u32>) {
    for price in prices {
        conn.send(&data(
            TRADES,
            &[trade_record(code, "092611", &price.to_string(), "1")],
        ))
        .await;
    }
}

/// Makes sure the client has taken in everything sent so far: the keepalive comes back only
/// after it.
async fn flush(conn: &mut Conn) {
    let ping = r#"{"header":{"tr_id":"PINGPONG","datetime":"0"}}"#;
    conn.send(ping).await;
    assert_eq!(conn.text().await, ping);
}

#[tokio::test]
async fn kis_rt_30_each_subscription_buffers_up_to_its_capacity() {
    // The default.
    let builder = connected().await.kis.realtime();
    assert!(format!("{builder:?}").contains("1024"));

    let mut fixture = connected_with(buffer_of(3, WhenFull::DropOldest)).await;
    let mut trades = fixture.trades(&[samsung()]).await;

    send_trades(&mut fixture.conn, "005930", 1..=3).await;
    flush(&mut fixture.conn).await;

    for expected in 1..=3 {
        assert_eq!(price_of(&next(&mut trades).await), expected);
    }
}

#[tokio::test]
async fn kis_rt_31_a_full_buffer_drops_its_oldest_records_and_says_how_many() {
    let mut fixture = connected_with(buffer_of(2, WhenFull::DropOldest)).await;
    let mut trades = fixture.trades(&[samsung()]).await;

    send_trades(&mut fixture.conn, "005930", 1..=5).await;
    flush(&mut fixture.conn).await;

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
async fn kis_rt_32_a_gap_does_not_take_the_place_of_a_record() {
    let mut fixture = connected_with(buffer_of(2, WhenFull::DropOldest)).await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let broken = format!("0|{TRADES}|x|1");

    send_trades(&mut fixture.conn, "005930", 1..=1).await;
    fixture.conn.send(&broken).await;
    fixture.conn.send(&broken).await;
    send_trades(&mut fixture.conn, "005930", 2..=2).await;
    flush(&mut fixture.conn).await;

    // Two records and a gap fit in a buffer of two.
    assert_eq!(price_of(&next(&mut trades).await), 1);
    assert_eq!(
        next(&mut trades).await,
        Update::Gap(Gap::Unreadable { count: 2 })
    );
    assert_eq!(price_of(&next(&mut trades).await), 2);
}

#[tokio::test]
async fn kis_rt_33_a_slow_consumer_does_not_hold_up_the_others() {
    let mut fixture = connected_with(buffer_of(2, WhenFull::DropOldest)).await;
    let _slow = fixture.trades(&[samsung()]).await;
    let mut quick = fixture.trades(&[hynix()]).await;

    send_trades(&mut fixture.conn, "005930", 1..=50).await;
    send_trades(&mut fixture.conn, "000660", 7..=7).await;

    assert_eq!(price_of(&next(&mut quick).await), 7);
    flush(&mut fixture.conn).await;
}

#[tokio::test]
async fn kis_rt_34_waiting_loses_nothing_and_stalls_the_connection() {
    let mut fixture = connected_with(buffer_of(1, WhenFull::Wait)).await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let ping = r#"{"header":{"tr_id":"PINGPONG","datetime":"0"}}"#;

    send_trades(&mut fixture.conn, "005930", 1..=3).await;
    fixture.conn.send(ping).await;
    // The keepalive is behind the records the consumer has not taken.
    assert!(fixture.conn.quiet().await);

    for expected in 1..=3 {
        assert_eq!(price_of(&next(&mut trades).await), expected);
    }
    assert_eq!(fixture.conn.text().await, ping);
}

#[tokio::test]
async fn kis_rt_36_dropping_a_full_subscription_releases_the_connection() {
    let mut fixture = connected_with(buffer_of(1, WhenFull::Wait)).await;
    let stuck = fixture.trades(&[samsung()]).await;
    let ping = r#"{"header":{"tr_id":"PINGPONG","datetime":"0"}}"#;
    send_trades(&mut fixture.conn, "005930", 1..=3).await;
    fixture.conn.send(ping).await;
    assert!(fixture.conn.quiet().await);

    drop(stuck);

    assert_eq!(fixture.conn.request().await.0, "2");
    assert_eq!(fixture.conn.text().await, ping);
}

#[tokio::test]
async fn kis_rt_37_a_subscription_is_a_stream() {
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
fn kis_rt_38_the_items_are_plain_values() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}
    assert_value::<Update<Trade>>();
    assert_value::<Update<OrderBook>>();
    assert_value::<Gap>();
    assert_value::<Trade>();
    assert_value::<WhenFull>();
    let copy = WhenFull::Wait;
    assert_eq!(copy, { copy });
    assert_eq!(WhenFull::default(), WhenFull::DropOldest);
}

// ---- Keeping the connection ----

#[tokio::test]
async fn kis_rt_40_a_silent_or_closed_connection_counts_as_lost() {
    // Silence.
    let impatient = |builder: RealtimeBuilder<PlaintextAllowed>| {
        builder.timing(Timing {
            idle: Duration::from_millis(100),
            ..quick()
        })
    };
    let mut fixture = connected_with(impatient).await;
    let _trades = fixture.trades(&[samsung()]).await;
    let mut second = fixture.ws.accept().await;
    second.accept(TRADES, "005930").await;

    // A close frame.
    second.0.close(None).await.unwrap();
    let mut third = fixture.ws.accept().await;
    third.accept(TRADES, "005930").await;

    // The end of the stream.
    drop(third);
    fixture.ws.accept().await.accept(TRADES, "005930").await;
}

#[tokio::test]
async fn kis_rt_41_reconnecting_goes_on_until_it_succeeds() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    drop(fixture.conn);

    // Several attempts fail: the connection opens and is dropped before the answer.
    for _ in 0..3 {
        let mut attempt = fixture.ws.accept().await;
        attempt.request().await;
        drop(attempt);
    }
    assert!(nothing(&mut trades).await, "it is not restored yet");
    let mut restored = fixture.ws.accept().await;
    restored.accept(TRADES, "005930").await;

    assert_eq!(next(&mut trades).await, Update::Gap(Gap::Reconnected));
    send_trades(&mut restored, "005930", 5..=5).await;
    assert_eq!(price_of(&next(&mut trades).await), 5);
}

#[tokio::test]
async fn kis_rt_42_every_subscription_is_made_again_in_order() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung(), hynix()]).await;
    let mut books = fixture.order_books(&[samsung()]).await;
    send_trades(&mut fixture.conn, "005930", 1..=1).await;
    assert_eq!(price_of(&next(&mut trades).await), 1);

    drop(fixture.conn);
    let mut restored = fixture.ws.accept().await;
    restored.accept(TRADES, "005930").await;
    // The gap comes only when all of a subscription's symbols are back.
    assert!(nothing(&mut trades).await);
    restored.accept(TRADES, "000660").await;
    assert_eq!(next(&mut trades).await, Update::Gap(Gap::Reconnected));
    assert!(nothing(&mut books).await);
    restored.accept(BOOKS, "005930").await;

    assert_eq!(next(&mut books).await, Update::Gap(Gap::Reconnected));
    assert!(restored.quiet().await, "nothing is replayed or sent twice");
}

#[tokio::test]
async fn kis_rt_43_a_subscription_refused_after_reconnecting_ends_alone() {
    let mut fixture = connected().await;
    let mut refused = fixture.trades(&[samsung()]).await;
    let mut kept = fixture.trades(&[hynix()]).await;

    drop(fixture.conn);
    let mut restored = fixture.ws.accept().await;
    restored.request().await;
    restored
        .send(&answer(TRADES, "005930", "1", "OPSP0009", "refused"))
        .await;
    restored.accept(TRADES, "000660").await;

    let error = refused.next().await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    assert!(refused.next().await.is_none());
    assert_eq!(next(&mut kept).await, Update::Gap(Gap::Reconnected));
    // Its place is free.
    drop(refused);
    fixture.conn = restored;
    let _kept = fixture.trades(&[samsung()]).await;
}

#[tokio::test]
async fn kis_rt_44_a_rejected_connection_key_is_replaced_once_per_attempt() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    assert_eq!(approvals(&fixture.rest), 1);

    drop(fixture.conn);
    let mut rejected = fixture.ws.accept().await;
    let first: Value = serde_json::from_str(&rejected.text().await).unwrap();
    assert_eq!(first["header"]["approval_key"], APPROVAL_KEY);
    rejected
        .send(&answer(
            TRADES,
            "005930",
            "1",
            "OPSP0011",
            &format!("invalid approval : {APPROVAL_KEY}"),
        ))
        .await;
    drop(rejected);

    let mut restored = fixture.ws.accept().await;
    let second: Value = serde_json::from_str(&restored.text().await).unwrap();
    assert_eq!(second["header"]["approval_key"], SECOND_KEY);
    restored
        .send(&answer(
            TRADES,
            "005930",
            "0",
            "OPSP0000",
            "SUBSCRIBE SUCCESS",
        ))
        .await;
    assert_eq!(next(&mut trades).await, Update::Gap(Gap::Reconnected));
    assert_eq!(approvals(&fixture.rest), 2);
}

#[tokio::test]
async fn kis_rt_45_a_key_in_use_elsewhere_ends_the_connection_for_good() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let mut books = fixture.order_books(&[hynix()]).await;

    fixture
        .conn
        .send(&answer(
            "(null)",
            "",
            "9",
            "OPSP8996",
            "ALREADY IN USE appkey",
        ))
        .await;

    for error in [
        trades.next().await.unwrap().unwrap_err(),
        books.next().await.unwrap().unwrap_err(),
        sub_trades(&fixture.realtime, vec![hynix()])
            .await
            .unwrap_err(),
        sub_order_books(&fixture.realtime, vec![samsung()])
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
async fn kis_rt_46_subscribing_while_the_connection_is_down_fails_at_once() {
    let slow = |builder: RealtimeBuilder<PlaintextAllowed>| {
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
    attempt.request().await;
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
async fn kis_rt_47_losses_and_reconnections_are_logged_without_the_key() {
    let (log, _guard) = capture_log();
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;

    drop(fixture.conn);
    fixture.ws.accept().await.accept(TRADES, "005930").await;
    assert_eq!(next(&mut trades).await, Update::Gap(Gap::Reconnected));

    let text = log.text();
    assert!(text.contains("the realtime connection was lost"), "{text}");
    assert!(
        text.contains("the realtime connection is restored"),
        "{text}"
    );
    assert!(!text.contains(APPROVAL_KEY), "{text}");
}

// ---- Types ----

#[tokio::test]
async fn kis_rt_50_debug_output_shows_the_address_and_the_subscriptions() {
    let mut fixture = connected().await;
    let _trades = fixture.trades(&[samsung(), hynix()]).await;

    let shown = format!("{:?}", fixture.realtime);

    assert!(shown.contains(&fixture.ws.url()), "{shown}");
    assert!(shown.contains("subscriptions: 2"), "{shown}");
    let builder = format!(
        "{:?}",
        fixture.kis.realtime().url("ws://secret-host.example")
    );
    assert!(!builder.contains("secret-host"), "{builder}");
}

#[test]
fn kis_rt_53_connecting_outside_a_runtime_is_a_configuration_error() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let builder = runtime.block_on(async {
        let rest = FakeServer::start().await;
        kis(&rest, []).await.realtime().allow_plaintext()
    });

    let mut connect = Box::pin(builder.connect());
    let mut context = Context::from_waker(Waker::noop());
    let Poll::Ready(Err(error)) = connect.as_mut().poll(&mut context) else {
        panic!("it should fail at once");
    };

    assert_eq!(error.kind(), ErrorKind::Configuration);
}

#[tokio::test]
async fn kis_rt_54_subscription_messages_wait_for_the_answer_before() {
    let mut fixture = connected().await;

    let (subscription, ()) = tokio::join!(
        sub_trades(&fixture.realtime, vec![samsung(), hynix()]),
        async {
            assert_eq!(fixture.conn.request().await.2, "005930");
            assert!(
                fixture.conn.quiet().await,
                "the second waits for the first answer"
            );
            fixture
                .conn
                .send(&answer(
                    TRADES,
                    "005930",
                    "0",
                    "OPSP0000",
                    "SUBSCRIBE SUCCESS",
                ))
                .await;
            fixture.conn.accept(TRADES, "000660").await;
        }
    );

    let _kept = subscription.unwrap();
}

#[tokio::test]
async fn kis_rt_57_an_ended_subscription_stays_ended() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    fixture
        .conn
        .send(&answer(
            "(null)",
            "",
            "9",
            "OPSP8996",
            "ALREADY IN USE appkey",
        ))
        .await;

    assert!(trades.next().await.unwrap().is_err());
    for _ in 0..3 {
        assert!(trades.next().await.is_none());
    }
}

// ---- Order updates ----

const HTS_ID: &str = "@hts-id-that-is-private";
const UPDATES: &str = "H0STCNI9";
const AES_KEY: &str = "abcdefghijklmnopqrstuvwxyz012345";
const AES_IV: &str = "0123456789abcdef";
const SECOND_AES_KEY: &str = "ZYXWVUTSRQPONMLKJIHGFEDCBA543210";
const ACCOUNT: &str = "1234567801";
const HOLDER: &str = "HOLDER-NAME";

fn encrypt(plain: &str, key: &str, iv: &str) -> String {
    use aes::cipher::block_padding::Pkcs7;
    use aes::cipher::{BlockModeEncrypt, KeyIvInit};
    use base64::Engine;

    let key: [u8; 32] = key.as_bytes().try_into().unwrap();
    let iv: [u8; 16] = iv.as_bytes().try_into().unwrap();
    let mut buffer = plain.as_bytes().to_vec();
    buffer.resize(plain.len() + 16, 0);
    let encrypted = cbc::Encryptor::<aes::Aes256>::new(&key.into(), &iv.into())
        .encrypt_padded::<Pkcs7>(&mut buffer, plain.len())
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(encrypted)
}

/// An order update of 23 fields, as measured: an acceptance of a new limit buy of 2 shares.
fn update_fields() -> Vec<String> {
    [
        HTS_ID,
        ACCOUNT,
        "0000016979",
        "",
        "02",
        "0",
        "00",
        "0",
        "005930",
        "0000000002",
        "000131000",
        "102643",
        "0",
        "1",
        "1",
        "00950",
        "000000002",
        HOLDER,
        "1Y",
        "10",
        "",
        "삼성전자",
        "",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// The fields with some positions replaced.
fn update_with(changes: &[(usize, &str)]) -> Vec<String> {
    let mut fields = update_fields();
    for (position, value) in changes {
        fields[*position] = (*value).to_owned();
    }
    fields
}

fn update_message(fields: &[String], key: &str) -> String {
    format!(
        "1|{UPDATES}|001|{}",
        encrypt(&fields.join("^"), key, AES_IV)
    )
}

fn update_answer(key: &str) -> String {
    json!({
        "header": {"tr_id": UPDATES, "tr_key": HTS_ID, "encrypt": "N"},
        "body": {
            "rt_cd": "0", "msg_cd": "OPSP0000", "msg1": "SUBSCRIBE SUCCESS",
            "output": {"iv": AES_IV, "key": key}
        }
    })
    .to_string()
}

impl Fixture {
    async fn order_updates(&mut self) -> Subscription<OrderUpdate> {
        let (subscription, ()) = tokio::join!(self.realtime.order_updates(HTS_ID), async {
            assert_eq!(
                self.conn.request().await,
                ("1".into(), UPDATES.into(), HTS_ID.into())
            );
            self.conn.send(&update_answer(AES_KEY)).await;
        });
        subscription.unwrap()
    }
}

async fn update_of(fields: &[String]) -> Update<OrderUpdate> {
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;
    fixture.conn.send(&update_message(fields, AES_KEY)).await;
    next(&mut updates).await
}

#[tokio::test]
async fn kis_rt_60_order_updates_are_subscribed_by_hts_id_once_per_connection() {
    assert_eq!(Site::Paper.order_updates_tr_id(), "H0STCNI9");
    assert_eq!(Site::Live.order_updates_tr_id(), "H0STCNI0");

    let mut fixture = connected().await;
    let updates = fixture.order_updates().await;
    assert!(format!("{:?}", fixture.realtime).contains("subscriptions: 1"));

    let again = fixture.realtime.order_updates(HTS_ID).await.unwrap_err();
    assert_eq!(again.kind(), ErrorKind::InvalidRequest);
    assert!(fixture.conn.quiet().await, "nothing was sent");

    drop(updates);
    assert_eq!(
        fixture.conn.request().await,
        ("2".into(), UPDATES.into(), HTS_ID.into())
    );
}

#[tokio::test]
async fn kis_rt_61_the_hts_id_is_checked_and_kept_out_of_errors_and_logs() {
    let (log, _guard) = capture_log();
    let mut fixture = connected().await;

    let too_long = "x".repeat(33);
    for malformed in ["", "has space", "한글", too_long.as_str()] {
        let error = fixture.realtime.order_updates(malformed).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidRequest, "{malformed:?}");
    }
    assert!(fixture.conn.quiet().await, "nothing was sent");

    // KIS does not know the ID. Its answer names neither the tr_id nor the key.
    let (error, ()) = tokio::join!(fixture.realtime.order_updates(HTS_ID), async {
        fixture.conn.request().await;
        fixture
            .conn
            .send(&answer("(null)", "", "9", "OPSP0017", "ERROR : htsid"))
            .await;
    });
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidRequest);

    let _updates = fixture.order_updates().await;
    let shown = format!("{error} {error:?} {:?} {}", fixture.realtime, log.text());
    assert!(!shown.contains(HTS_ID), "{shown}");
}

#[tokio::test]
async fn kis_rt_62_updates_are_decrypted_with_the_key_of_the_answer() {
    let (log, _guard) = capture_log();
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;

    // Encrypted with another key, not base64 at all, and then a good one.
    fixture
        .conn
        .send(&update_message(&update_fields(), SECOND_AES_KEY))
        .await;
    fixture
        .conn
        .send(&format!("1|{UPDATES}|003|not base64!"))
        .await;
    fixture
        .conn
        .send(&update_message(&update_fields(), AES_KEY))
        .await;

    // A wrong key gives either bad padding or text that is not a record.
    let Update::Gap(Gap::Unreadable { count }) = next(&mut updates).await else {
        panic!("not a gap");
    };
    assert_eq!(count, 4);
    assert!(matches!(next(&mut updates).await, Update::Data(_)));
    let shown = format!("{:?} {}", fixture.realtime, log.text());
    for secret in [AES_KEY, AES_IV, ACCOUNT, HOLDER] {
        assert!(!shown.contains(secret), "{shown}");
    }
}

#[tokio::test]
async fn kis_rt_63_an_order_update_is_read_by_position() {
    let amend = update_with(&[(2, "0000016985"), (3, "0000016979"), (5, "1"), (4, "01")]);

    let Update::Data(update) = update_of(&amend).await else {
        panic!("not a record");
    };

    assert_eq!(update.account, ACCOUNT.parse().unwrap());
    assert_eq!(update.branch, "00950");
    assert_eq!(update.order_number, "0000016985");
    assert_eq!(update.original.as_deref(), Some("0000016979"));
    assert_eq!(update.kind, OrderKind::Amend);
    assert_eq!(update.side, Side::Sell);
    assert_eq!(update.symbol, samsung());
    assert_eq!(update.order_quantity, Quantity::from(2_u32));

    let Update::Data(new) = update_of(&update_fields()).await else {
        panic!("not a record");
    };
    assert_eq!(
        (new.kind, new.side, new.original),
        (OrderKind::New, Side::Buy, None)
    );
    let Update::Data(cancel) = update_of(&update_with(&[(5, "2"), (3, "0000016985")])).await else {
        panic!("not a record");
    };
    assert_eq!(cancel.kind, OrderKind::Cancel);

    // Too few fields, or a value hoga does not know.
    for unreadable in [
        update_fields()[..16].to_vec(),
        update_with(&[(4, "03")]),
        update_with(&[(5, "9")]),
        update_with(&[(1, "12345678")]),
        update_with(&[(2, "")]),
        update_with(&[(3, "abc")]),
        update_with(&[(8, "!")]),
        update_with(&[(11, "256100")]),
    ] {
        assert_eq!(
            update_of(&unreadable).await,
            Update::Gap(Gap::Unreadable { count: 1 })
        );
    }
}

#[tokio::test]
async fn kis_rt_64_the_event_is_an_acceptance_a_fill_or_a_rejection() {
    let event = async |changes: &[(usize, &str)]| match update_of(&update_with(changes)).await {
        Update::Data(update) => Some(update.event),
        _ => None,
    };
    let two = Quantity::from(2_u32);

    assert_eq!(
        event(&[]).await,
        Some(OrderEvent::Accepted {
            quantity: two,
            price: Some(Price::from(131_000_u32))
        })
    );
    // A market order and a cancel are accepted with a price of 0.
    assert_eq!(
        event(&[(10, "000000000")]).await,
        Some(OrderEvent::Accepted {
            quantity: two,
            price: None
        })
    );
    assert_eq!(
        event(&[(13, "2"), (14, "2"), (9, "0000000001"), (10, "000181000")]).await,
        Some(OrderEvent::Filled {
            quantity: Quantity::from(1_u32),
            price: Price::from(181_000_u32)
        })
    );
    assert_eq!(event(&[(12, "1")]).await, Some(OrderEvent::Rejected));
    // A fill without a price, and flags hoga does not know.
    assert_eq!(event(&[(13, "2"), (10, "000000000")]).await, None);
    assert_eq!(event(&[(13, "3")]).await, None);
    assert_eq!(event(&[(12, "2")]).await, None);
}

#[tokio::test]
async fn kis_rt_65_the_time_takes_the_date_of_arrival_in_korean_time() {
    let before = crate::kst::today();
    let Update::Data(update) = update_of(&update_fields()).await else {
        panic!("not a record");
    };
    let after = crate::kst::today();

    let local = hoga_core::jiff::tz::offset(9).to_datetime(update.time);
    assert!(local.date() == before || local.date() == after);
    assert_eq!((local.hour(), local.minute(), local.second()), (10, 26, 43));
}

#[tokio::test]
async fn kis_rt_66_every_update_goes_to_the_one_subscription_in_order() {
    let mut fixture = connected().await;
    let mut trades = fixture.trades(&[samsung()]).await;
    let mut updates = fixture.order_updates().await;

    // Other symbols and accounts, and a trade in between.
    for (number, code) in [("0000000001", "005930"), ("0000000002", "000660")] {
        let fields = update_with(&[(2, number), (8, code), (1, "8765432101")]);
        fixture.conn.send(&update_message(&fields, AES_KEY)).await;
    }
    send_trades(&mut fixture.conn, "005930", 7..=7).await;

    for expected in ["0000000001", "0000000002"] {
        let Update::Data(update) = next(&mut updates).await else {
            panic!("not a record");
        };
        assert_eq!(update.order_number, expected);
    }
    assert_eq!(price_of(&next(&mut trades).await), 7);
    assert!(nothing(&mut updates).await);
}

#[tokio::test]
async fn kis_rt_67_an_order_update_is_a_plain_value_that_hides_the_account() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}
    assert_value::<OrderUpdate>();
    assert_value::<OrderEvent>();

    let Update::Data(update) = update_of(&update_fields()).await else {
        panic!("not a record");
    };

    let shown = format!("{update:?} {:?}", update.clone());
    assert!(shown.contains("7801"), "{shown}");
    assert!(!shown.contains(ACCOUNT), "{shown}");
    assert!(!shown.contains(HOLDER), "{shown}");
}

#[tokio::test]
async fn kis_rt_68_after_reconnecting_the_new_key_decrypts() {
    let mut fixture = connected().await;
    let mut updates = fixture.order_updates().await;

    drop(fixture.conn);
    let mut restored = fixture.ws.accept().await;
    assert_eq!(
        restored.request().await,
        ("1".into(), UPDATES.into(), HTS_ID.into())
    );
    restored.send(&update_answer(SECOND_AES_KEY)).await;
    restored
        .send(&update_message(&update_fields(), SECOND_AES_KEY))
        .await;
    // The key of the connection before no longer reads anything.
    restored
        .send(&update_message(&update_fields(), AES_KEY))
        .await;

    assert_eq!(next(&mut updates).await, Update::Gap(Gap::Reconnected));
    assert!(matches!(next(&mut updates).await, Update::Data(_)));
    assert!(matches!(
        next(&mut updates).await,
        Update::Gap(Gap::Unreadable { .. })
    ));
}
