//! Tests of the HTTP layer against the fake server.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use hoga_core::{BoxFuture, ErrorKind, RetryPolicy};
use hoga_transport::tokens::bearer;
use reqwest::header::HeaderValue;
use serde::Deserialize;

use super::test_server::{FakeServer, Reply, ok};
use super::*;
use crate::test_log::capture_log;

const TOKEN: &str = "tsat_live_token-body-that-must-never-be-logged";
const ACCOUNT_SEQ: i64 = 7_654_321;
const ORDER_ID: &str = "ord-01HZX3K9-secret-order";

const PRICES_PATH: &str = "/api/v1/prices";
const HOLDINGS_PATH: &str = "/api/v1/holdings";
const ORDERS_PATH: &str = "/api/v1/orders";
const CANCEL_PATH: &str = "/api/v1/orders/{orderId}/cancel";

const LIMITED: &str = r#"{"error":{"requestId":"req-limited","code":"rate-limit-exceeded","message":"요청 한도를 초과했습니다","data":null}}"#;
const REVOKED: &str = r#"{"error":{"requestId":"req-revoked","code":"token-revoked","message":"새 토큰이 발급되어 폐기된 토큰입니다"}}"#;
const MAINTENANCE: &str =
    r#"{"error":{"requestId":"req-500","code":"maintenance","message":"점검 중입니다"}}"#;

#[derive(Debug, Deserialize)]
struct Output {
    n: u32,
}

struct FixedToken;

impl TokenSource for FixedToken {
    fn authorization(&self) -> BoxFuture<'_, Result<HeaderValue>> {
        Box::pin(async { bearer(TOKEN) })
    }

    fn rejected<'a>(&'a self, _: &'a HeaderValue) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

/// Hands out the next token each time one is rejected, and records the rejected tokens.
pub(crate) struct RotatingTokens {
    current: AtomicUsize,
    rejected: std::sync::Mutex<Vec<String>>,
}

impl RotatingTokens {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            current: AtomicUsize::new(1),
            rejected: std::sync::Mutex::default(),
        })
    }

    fn dropped(&self) -> Vec<String> {
        self.rejected.lock().unwrap().clone()
    }
}

impl TokenSource for RotatingTokens {
    fn authorization(&self) -> BoxFuture<'_, Result<HeaderValue>> {
        Box::pin(async { bearer(&format!("token-{}", self.current.load(Ordering::SeqCst))) })
    }

    fn rejected<'a>(&'a self, authorization: &'a HeaderValue) -> BoxFuture<'a, ()> {
        Box::pin(async {
            let token = authorization.to_str().unwrap().to_owned();
            self.rejected.lock().unwrap().push(token);
            self.current.fetch_add(1, Ordering::SeqCst);
        })
    }
}

/// Records the group of every call.
#[derive(Default)]
struct RecordingLimiter {
    calls: std::sync::Mutex<Vec<(RequestClass, &'static str)>>,
}

impl Limiter for RecordingLimiter {
    fn acquire(&self, class: RequestClass, group: &'static str) -> BoxFuture<'_, Result<()>> {
        self.calls.lock().unwrap().push((class, group));
        Box::pin(async { Ok(()) })
    }
}

pub(crate) struct Setup {
    config: HttpConfig,
    tokens: Arc<dyn TokenSource>,
    limiter: Arc<dyn Limiter>,
}

impl Setup {
    pub(crate) fn new(base_url: &str) -> Self {
        let mut config = HttpConfig::new(BaseUrl::parse(base_url).unwrap());
        config.retry = RetryPolicy::none();
        Self {
            config,
            tokens: Arc::new(FixedToken),
            limiter: Arc::new(RecordingLimiter::default()),
        }
    }

    fn retry(mut self, max_attempts: u32) -> Self {
        self.config.retry = RetryPolicy::default()
            .with_max_attempts(NonZeroU32::new(max_attempts).unwrap())
            .with_base_delay(Duration::from_millis(5))
            .with_max_delay(Duration::from_millis(10));
        self
    }

    pub(crate) fn shared_tokens(mut self, tokens: Arc<RotatingTokens>) -> Self {
        self.tokens = tokens;
        self
    }

    fn limiter(mut self, limiter: Arc<dyn Limiter>) -> Self {
        self.limiter = limiter;
        self
    }

    pub(crate) fn build(self) -> Transport {
        Transport::new(&self.config, self.tokens, self.limiter).unwrap()
    }
}

fn transport(server: &FakeServer) -> Transport {
    Setup::new(&server.url()).build()
}

fn account() -> AccountSeq {
    AccountSeq::new(ACCOUNT_SEQ).unwrap()
}

fn prices() -> Request<Query> {
    Request::get(
        Path::fixed(PRICES_PATH),
        ApiGroup::MarketData,
        vec![("symbols", "005930,000660".to_owned())],
    )
}

fn holdings() -> Request<Query> {
    Request::get(Path::fixed(HOLDINGS_PATH), ApiGroup::Asset, Vec::new()).on_account(account())
}

fn order() -> Request<Mutation> {
    Request::post(
        Path::fixed(ORDERS_PATH),
        ApiGroup::Order,
        &serde_json::json!({"symbol": "005930", "quantity": "1", "price": "70000"}),
    )
    .unwrap()
    .on_account(account())
}

fn cancel() -> Request<Mutation> {
    Request::post(
        Path::with_value(CANCEL_PATH, "orderId", ORDER_ID).unwrap(),
        ApiGroup::Order,
        &serde_json::json!({}),
    )
    .unwrap()
    .on_account(account())
}

fn sent_tokens(server: &FakeServer) -> Vec<String> {
    server
        .requests()
        .iter()
        .map(|request| request.header("authorization").unwrap().to_owned())
        .collect()
}

fn assert_no_secrets(text: &str) {
    for secret in [
        TOKEN,
        "tsat_live",
        "7654321",
        ORDER_ID,
        "005930",
        "70000",
        "Bearer",
    ] {
        assert!(!text.contains(secret), "{secret} was exposed: {text}");
    }
}

// ---- Building requests ----

#[tokio::test]
async fn toss_http_3_requests_carry_the_token_and_never_the_credentials() {
    let server = FakeServer::start().await;
    let transport = transport(&server);

    transport.query(prices()).await.unwrap();
    transport.mutate(order()).await.unwrap();

    let requests = server.requests();
    let [query, mutation] = requests.as_slice() else {
        panic!("expected two requests, got {}", requests.len());
    };
    let bearer = format!("Bearer {TOKEN}");
    assert_eq!(query.header("authorization"), Some(bearer.as_str()));
    assert_eq!(mutation.header("authorization"), Some(bearer.as_str()));
    // Only a request with a body names a content type.
    assert_eq!(query.header("content-type"), None);
    assert!(query.body.is_empty());
    assert_eq!(mutation.header("content-type"), Some("application/json"));
    for request in &requests {
        for (name, _) in &request.headers {
            assert!(!name.contains("client"), "unexpected header {name}");
            assert!(!name.contains("secret"), "unexpected header {name}");
        }
    }
}

#[tokio::test]
async fn toss_http_4_user_agent_names_only_the_crate_and_its_version() {
    let server = FakeServer::start().await;

    transport(&server).query(prices()).await.unwrap();

    let expected = format!("hoga-toss/{}", env!("CARGO_PKG_VERSION"));
    assert_eq!(
        server.requests().first().unwrap().header("user-agent"),
        Some(expected.as_str())
    );
}

#[tokio::test]
async fn toss_http_5_a_query_is_a_get_with_an_encoded_query_string() {
    let server = FakeServer::start().await;
    let request = Request::get(
        Path::fixed("/api/v1/candles"),
        ApiGroup::MarketDataChart,
        vec![
            ("symbol", "005930".to_owned()),
            ("before", "2026-12-30T09:00:00+09:00".to_owned()),
            ("note", "a b&c=d".to_owned()),
        ],
    );

    transport(&server).query(request).await.unwrap();

    let requests = server.requests();
    let received = requests.first().unwrap();
    assert_eq!(received.method, "GET");
    assert_eq!(
        received.target,
        "/api/v1/candles?symbol=005930&before=2026-12-30T09%3A00%3A00%2B09%3A00&note=a+b%26c%3Dd"
    );
    assert!(received.body.is_empty());
}

#[tokio::test]
async fn toss_http_5_a_mutation_is_a_post_with_a_json_body() {
    let server = FakeServer::start().await;

    transport(&server).mutate(order()).await.unwrap();

    let requests = server.requests();
    let received = requests.first().unwrap();
    assert_eq!(received.method, "POST");
    assert_eq!(received.target, ORDERS_PATH);
    let body: serde_json::Value = serde_json::from_slice(&received.body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({"symbol": "005930", "quantity": "1", "price": "70000"})
    );
}

#[tokio::test]
async fn toss_http_66_only_a_request_on_an_account_names_the_account() {
    let server = FakeServer::start().await;
    let transport = transport(&server);

    transport.query(prices()).await.unwrap();
    transport.query(holdings()).await.unwrap();
    transport.mutate(order()).await.unwrap();

    let accounts: Vec<Option<String>> = server
        .requests()
        .iter()
        .map(|request| request.header("x-tossinvest-account").map(str::to_owned))
        .collect();
    assert_eq!(
        accounts,
        [None, Some("7654321".to_owned()), Some("7654321".to_owned())]
    );
}

#[tokio::test]
async fn toss_http_65_a_mutation_goes_to_a_path_with_the_order_id_in_it() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;

    transport(&server).mutate(cancel()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let requests = server.requests();
    let received = requests.first().unwrap();
    assert_eq!(received.method, "POST");
    assert_eq!(received.target, format!("/api/v1/orders/{ORDER_ID}/cancel"));
    // A mutation closes its connection (TRANSPORT-HTTP-11), whatever headers it adds.
    assert_eq!(received.header("connection"), Some("close"));
    // The log shows the template, not the address.
    let text = log.text();
    assert!(text.contains(CANCEL_PATH), "{text}");
    assert!(!text.contains(ORDER_ID), "{text}");
}

// ---- Judging responses ----

#[tokio::test]
async fn toss_http_30_the_result_of_a_success_is_decoded_into_the_callers_type() {
    let server = FakeServer::start().await;
    let transport = transport(&server);

    let raw = transport.query(prices()).await.unwrap();
    assert_eq!(raw.result::<Output>().unwrap().n, 1);
    assert_eq!(raw.body(), br#"{"result":{"n":1}}"#);
    assert!(raw.sent_at().is_none());

    let raw = transport.mutate(order()).await.unwrap();
    assert_eq!(raw.result::<Output>().unwrap().n, 1);
    assert!(raw.sent_at().is_some());

    // A result of another shape is a decode error that does not show the body.
    server.script([Reply::json(200, r#"{"result":{"n":"70000"}}"#)]);
    let raw = transport.query(prices()).await.unwrap();
    let error = raw.result::<Output>().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(!format!("{error} {error:?}").contains("70000"));
}

#[tokio::test]
async fn toss_http_31_a_broker_error_reaches_the_caller_with_its_code_and_message() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(
            404,
            r#"{"error":{"requestId":"r","code":"stock-not-found","message":"종목을 찾을 수 없습니다"}}"#,
        ),
        Reply::json(
            422,
            r#"{"error":{"requestId":"r","code":"insufficient-buying-power","message":"주문가능금액이 부족합니다","data":{"shortfall":"70000"}}}"#,
        ),
    ]);
    let transport = transport(&server);

    let error = transport.query(prices()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    let broker = error.broker().unwrap();
    assert_eq!(broker.code(), "stock-not-found");
    assert_eq!(broker.message(), "종목을 찾을 수 없습니다");

    let error = transport.mutate(order()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OrderRejected);
    assert!(error.order_definitely_not_placed());
    assert_eq!(error.broker().unwrap().code(), "insufficient-buying-power");
    assert!(!format!("{error} {error:?}").contains("70000"));
}

#[tokio::test]
async fn toss_http_32_a_server_error_is_retried_for_a_query_and_unknown_for_a_mutation() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(500, MAINTENANCE),
        ok(),
        Reply::json(500, MAINTENANCE),
    ]);
    let transport = Setup::new(&server.url()).retry(2).build();

    // The query is asked again and succeeds.
    transport.query(prices()).await.unwrap();
    assert_eq!(server.requests().len(), 2);

    // The order is not sent again, and nobody knows whether it was placed.
    let error = transport.mutate(order()).await.unwrap_err();
    assert_eq!(server.requests().len(), 3);
    assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(!error.order_definitely_not_placed());
    // The cause keeps the broker's code and message.
    let cause = std::error::Error::source(&error)
        .and_then(|source| source.downcast_ref::<Error>())
        .unwrap();
    assert_eq!(cause.broker().unwrap().code(), "maintenance");
    assert_eq!(cause.broker().unwrap().message(), "점검 중입니다");
}

#[tokio::test]
async fn toss_http_32_a_query_out_of_attempts_returns_the_server_error() {
    let server = FakeServer::start().await;
    server.script([Reply::json(500, MAINTENANCE)]);

    let error = transport(&server).query(prices()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Transport);
    assert_eq!(error.broker().unwrap().code(), "maintenance");
}

#[tokio::test]
async fn toss_http_33_an_unknown_code_on_a_mutation_is_an_order_rejection() {
    let server = FakeServer::start().await;
    server.script([Reply::json(
        422,
        r#"{"error":{"code":"a-code-added-later","message":"m"}}"#,
    )]);

    let error = transport(&server).mutate(order()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::OrderRejected);
    assert!(error.order_definitely_not_placed());
    assert_eq!(error.broker().unwrap().code(), "a-code-added-later");
}

#[tokio::test]
async fn toss_http_34_an_unreadable_answer_to_a_mutation_leaves_the_outcome_unknown() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(200, "<html>gateway</html>"),
        Reply::json(403, "<html>blocked</html>"),
    ]);
    let transport = transport(&server);

    let error = transport.mutate(order()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);

    let error = transport.query(prices()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Auth);
    assert_eq!(error.http_status(), Some(403));
    assert!(!format!("{error} {error:?}").contains("blocked"));
}

#[tokio::test]
async fn toss_http_68_a_limited_query_is_retried_after_the_policys_delay() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(429, LIMITED)
            .with_header("retry-after", "3600")
            .with_header("x-ratelimit-remaining", "0"),
        ok(),
    ]);
    let transport = Setup::new(&server.url()).retry(2).build();
    let started = std::time::Instant::now();

    transport.query(prices()).await.unwrap();

    // The hour the header asks for is not waited.
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(server.requests().len(), 2);
}

// ---- Token rejection ----

#[tokio::test]
async fn toss_auth_50_a_query_rejected_for_its_token_goes_out_again_with_a_new_token() {
    let server = FakeServer::start().await;
    server.script([Reply::json(401, REVOKED), ok()]);
    let tokens = RotatingTokens::new();
    // This resend goes out even with retries turned off.
    let transport = Setup::new(&server.url())
        .shared_tokens(Arc::clone(&tokens))
        .build();

    transport.query(prices()).await.unwrap();

    assert_eq!(sent_tokens(&server), ["Bearer token-1", "Bearer token-2"]);
    assert_eq!(tokens.dropped(), ["Bearer token-1"]);
}

#[tokio::test]
async fn toss_auth_50_a_mutation_rejected_for_its_token_is_not_sent_again() {
    let server = FakeServer::start().await;
    server.script([Reply::json(401, REVOKED)]);
    let tokens = RotatingTokens::new();
    let transport = Setup::new(&server.url())
        .shared_tokens(Arc::clone(&tokens))
        .build();

    let error = transport.mutate(order()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Auth);
    assert!(error.order_definitely_not_placed());
    assert_eq!(server.requests().len(), 1);
    assert_eq!(tokens.dropped(), ["Bearer token-1"]);
}

#[tokio::test]
async fn toss_auth_50_another_auth_error_does_not_discard_the_token() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(
            403,
            r#"{"error":{"code":"ip-not-allowed","message":"허용되지 않은 IP입니다"}}"#,
        ),
        Reply::json(
            401,
            r#"{"error":{"code":"edge-blocked","message":"blocked"}}"#,
        ),
    ]);
    let tokens = RotatingTokens::new();
    let transport = Setup::new(&server.url())
        .shared_tokens(Arc::clone(&tokens))
        .build();

    for _ in 0..2 {
        let error = transport.query(prices()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Auth);
    }

    assert_eq!(server.requests().len(), 2);
    assert!(tokens.dropped().is_empty());
}

#[tokio::test]
async fn toss_auth_25_every_api_request_carries_the_bearer_token() {
    let server = FakeServer::start().await;
    let transport = transport(&server);

    transport.query(prices()).await.unwrap();
    transport.query(holdings()).await.unwrap();
    transport.mutate(cancel()).await.unwrap();

    let bearer = format!("Bearer {TOKEN}");
    assert_eq!(
        sent_tokens(&server),
        [bearer.clone(), bearer.clone(), bearer]
    );
}

// ---- Rate limit ----

#[tokio::test]
async fn toss_http_64_a_request_waits_in_the_group_of_its_api() {
    let server = FakeServer::start().await;
    let limiter = Arc::new(RecordingLimiter::default());
    let transport = Setup::new(&server.url())
        .limiter(Arc::clone(&limiter) as Arc<dyn Limiter>)
        .build();

    transport.query(prices()).await.unwrap();
    transport.query(holdings()).await.unwrap();
    transport.mutate(order()).await.unwrap();

    assert_eq!(
        *limiter.calls.lock().unwrap(),
        [
            (RequestClass::Query, "MARKET_DATA"),
            (RequestClass::Query, "ASSET"),
            (RequestClass::Mutation, "ORDER"),
        ]
    );
}

// ---- Logging ----

#[tokio::test]
async fn toss_http_60_each_request_is_recorded_with_its_outcome_and_request_id() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    server.script([
        ok().with_header("x-request-id", "req-abc-123"),
        Reply::json(429, LIMITED).with_header("x-request-id", "req-def-456"),
        // An ID that does not look like one is left out.
        ok().with_header("x-request-id", "has spaces in it"),
    ]);
    let transport = transport(&server);

    transport.query(prices()).await.unwrap();
    transport.mutate(order()).await.unwrap_err();
    transport.query(holdings()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let text = log.text();
    for expected in [
        "toss_http",
        "method=\"GET\"",
        "method=\"POST\"",
        PRICES_PATH,
        ORDERS_PATH,
        "group=\"MARKET_DATA\"",
        "group=\"ORDER\"",
        "class=\"query\"",
        "class=\"mutation\"",
        "attempt=1",
        "http_status=200",
        "http_status=429",
        "code=\"rate-limit-exceeded\"",
        "request_id=\"req-abc-123\"",
        "request_id=\"req-def-456\"",
        "outcome=",
        "elapsed_ms=",
    ] {
        assert!(text.contains(expected), "{expected} is missing: {text}");
    }
    assert!(!text.contains("has spaces"), "{text}");
}

#[tokio::test]
async fn toss_http_61_headers_bodies_and_query_strings_are_never_recorded() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    server.script([
        Reply::json(200, r#"{"result":{"n":"70000","symbol":"005930"}}"#),
        Reply::json(429, LIMITED),
        Reply::Close,
        Reply::json(401, REVOKED),
    ]);
    let transport = Setup::new(&server.url()).retry(2).build();

    let _ = transport.query(prices()).await;
    let _ = transport.query(holdings()).await;
    let _ = transport.mutate(order()).await;
    let _ = transport.mutate(cancel()).await;
    tokio::time::sleep(Duration::from_millis(50)).await;

    let text = log.text();
    assert!(text.contains("toss_http"), "{text}");
    assert_no_secrets(&text);
}

#[tokio::test]
async fn toss_http_62_errors_carry_no_query_string_headers_or_body() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(
            400,
            r#"{"error":{"requestId":"req-x","code":"invalid-request","message":"가격 단위가 맞지 않습니다","data":{"field":"price","value":"70000","symbol":"005930"}}}"#,
        ),
        Reply::json(200, r#"{"unexpected":"005930 70000"}"#),
        Reply::Close,
        Reply::Close,
    ]);
    let transport = transport(&server);

    let mut errors = vec![
        transport.mutate(order()).await.unwrap_err(),
        transport.query(prices()).await.unwrap_err(),
        transport.query(holdings()).await.unwrap_err(),
        transport.mutate(cancel()).await.unwrap_err(),
    ];
    // An address nobody listens on: the HTTP library's error would name the URL.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    errors.push(
        Setup::new(&closed)
            .build()
            .query(prices())
            .await
            .unwrap_err(),
    );

    for error in &errors {
        let mut shown = format!("{error} {error:?}");
        let mut source = std::error::Error::source(error);
        while let Some(cause) = source {
            shown.push_str(&format!(" {cause} {cause:?}"));
            source = cause.source();
        }
        assert_no_secrets(&shown);
        assert!(!shown.contains("symbols="), "{shown}");
        assert!(!shown.contains("req-x"), "{shown}");
    }
}
