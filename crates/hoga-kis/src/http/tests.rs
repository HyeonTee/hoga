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

const APP_KEY: &str = "PSabcdefghijklmnopqrstuvwxyz01234567";
const APP_SECRET: &str = "app-secret-that-must-never-be-logged";
const TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzUxMiJ9.token-body.signature";
const ACCOUNT: &str = "12345678";

const QUOTE_PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-price";
const ORDER_PATH: &str = "/uapi/domestic-stock/v1/trading/order-cash";

const LIMITED: &str =
    r#"{"rt_cd":"1","msg_cd":"EGW00201","msg1":"초당 거래건수를 초과하였습니다."}"#;

#[derive(Debug, Deserialize)]
struct Out {
    output: Output,
}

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
struct RotatingTokens {
    current: AtomicUsize,
    rejected: std::sync::Mutex<Vec<String>>,
}

impl RotatingTokens {
    fn new() -> Arc<Self> {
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

const EXPIRED: &str = r#"{"rt_cd":"1","msg_cd":"EGW00123","msg1":"기간이 만료된 token 입니다."}"#;
const INVALID: &str = r#"{"rt_cd":"1","msg_cd":"EGW00121","msg1":"유효하지 않은 token 입니다."}"#;

fn sent_tokens(server: &FakeServer) -> Vec<String> {
    server
        .requests()
        .iter()
        .map(|request| request.header("authorization").unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn kis_auth_50_a_query_rejected_for_its_token_goes_out_again_with_a_new_token() {
    for rejection in [EXPIRED, INVALID] {
        let server = FakeServer::start().await;
        server.script([Reply::json(500, rejection), ok()]);
        let tokens = RotatingTokens::new();
        // This resend goes out even with retries turned off.
        let transport = Setup::new(&server.url())
            .shared_tokens(Arc::clone(&tokens))
            .build();

        let response = transport.query::<Out>(quote()).await.unwrap();

        assert_eq!(response.value.output.n, 1);
        assert_eq!(sent_tokens(&server), ["Bearer token-1", "Bearer token-2"]);
        assert_eq!(tokens.dropped(), ["Bearer token-1"]);
    }
}

#[derive(Default)]
struct CountingLimiter {
    queries: AtomicUsize,
    mutations: AtomicUsize,
}

impl Limiter for CountingLimiter {
    fn acquire(&self, class: RequestClass, _: &'static str) -> BoxFuture<'_, Result<()>> {
        match class {
            RequestClass::Query => self.queries.fetch_add(1, Ordering::SeqCst),
            RequestClass::Mutation | RequestClass::Issue => {
                self.mutations.fetch_add(1, Ordering::SeqCst)
            }
        };
        Box::pin(async { Ok(()) })
    }
}

struct Setup {
    config: HttpConfig,
    tokens: Arc<dyn TokenSource>,
    limiter: Arc<dyn Limiter>,
}

impl Setup {
    fn new(base_url: &str) -> Self {
        let mut config = HttpConfig::new(BaseUrl::parse(base_url).unwrap());
        config.retry = RetryPolicy::none();
        Self {
            config,
            tokens: Arc::new(FixedToken),
            limiter: Arc::new(CountingLimiter::default()),
        }
    }

    fn retry(mut self, max_attempts: u32) -> Self {
        self.config.retry = RetryPolicy::default()
            .with_max_attempts(NonZeroU32::new(max_attempts).unwrap())
            .with_base_delay(Duration::from_millis(5))
            .with_max_delay(Duration::from_millis(10));
        self
    }

    fn request_timeout(mut self, timeout: Duration) -> Self {
        self.config.request_timeout = timeout;
        self
    }

    /// Uses a token source the test keeps a handle to.
    fn shared_tokens(mut self, tokens: Arc<RotatingTokens>) -> Self {
        self.tokens = tokens;
        self
    }

    fn build(self) -> Transport {
        Transport::new(&self.config, keys(), self.tokens, self.limiter).unwrap()
    }
}

fn keys() -> Keys {
    crate::Credentials::paper(APP_KEY, APP_SECRET)
        .unwrap()
        .into_keys()
}

fn transport(server: &FakeServer) -> Transport {
    Setup::new(&server.url()).build()
}

fn quote() -> Request<Query> {
    Request::get(QUOTE_PATH, "FHKST01010100")
        .param("FID_COND_MRKT_DIV_CODE", "J")
        .param("CANO", ACCOUNT)
}

fn order() -> Request<Mutation> {
    Request::post(
        ORDER_PATH,
        "VTTC0802U",
        &serde_json::json!({"CANO": ACCOUNT, "PDNO": "005930", "ORD_QTY": "1"}),
    )
    .unwrap()
}

/// A loopback address nobody is listening on.
async fn closed_address() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    format!("http://{address}")
}

fn assert_no_secrets(text: &str) {
    for secret in [APP_KEY, APP_SECRET, TOKEN, "eyJ0", ACCOUNT, "005930"] {
        assert!(!text.contains(secret), "{secret} was exposed: {text}");
    }
}

// ---- Building requests ----

#[tokio::test]
async fn kis_http_3_every_request_carries_the_required_headers() {
    let server = FakeServer::start().await;
    let transport = transport(&server);

    transport.query::<Out>(quote()).await.unwrap();
    transport.mutate::<Out>(order()).await.unwrap();

    for (received, tr_id) in server.requests().iter().zip(["FHKST01010100", "VTTC0802U"]) {
        assert_eq!(
            received.header("authorization"),
            Some(format!("Bearer {TOKEN}").as_str())
        );
        assert_eq!(received.header("appkey"), Some(APP_KEY));
        assert_eq!(received.header("appsecret"), Some(APP_SECRET));
        assert_eq!(received.header("tr_id"), Some(tr_id));
        assert_eq!(received.header("custtype"), Some("P"));
        assert_eq!(
            received.header("content-type"),
            Some("application/json; charset=utf-8")
        );
    }
}

#[tokio::test]
async fn kis_http_4_user_agent_names_only_the_crate_and_its_version() {
    let server = FakeServer::start().await;

    transport(&server).query::<Out>(quote()).await.unwrap();

    let expected = format!("hoga-kis/{}", env!("CARGO_PKG_VERSION"));
    assert_eq!(
        server.requests()[0].header("user-agent"),
        Some(expected.as_str())
    );
}

#[tokio::test]
async fn kis_http_5_queries_use_the_query_string_and_mutations_use_a_json_body() {
    let server = FakeServer::start().await;
    let transport = transport(&server);

    transport.query::<Out>(quote()).await.unwrap();
    transport.mutate::<Out>(order()).await.unwrap();

    let requests = server.requests();
    assert_eq!(requests[0].method, "GET");
    assert_eq!(
        requests[0].target,
        format!("{QUOTE_PATH}?FID_COND_MRKT_DIV_CODE=J&CANO={ACCOUNT}")
    );
    assert!(requests[0].body.is_empty());

    assert_eq!(requests[1].method, "POST");
    assert_eq!(requests[1].target, ORDER_PATH);
    let body: serde_json::Value = serde_json::from_slice(&requests[1].body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({"CANO": ACCOUNT, "PDNO": "005930", "ORD_QTY": "1"})
    );
}

// ---- Connections ----

// ---- Timeouts ----

// ---- Judging responses ----

#[tokio::test]
async fn kis_http_30_a_successful_response_is_decoded_into_the_callers_type() {
    let server = FakeServer::start().await;
    server.script([Reply::json(
        200,
        r#"{"rt_cd":"0","msg_cd":"MCA00000","msg1":"정상","output":{"n":42,"extra":"x"}}"#,
    )]);

    let response = transport(&server).query::<Out>(quote()).await.unwrap();

    assert_eq!(response.value.output.n, 42);
}

#[tokio::test]
async fn kis_http_31_a_broker_error_keeps_the_original_code_and_message() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(500, LIMITED),
        Reply::json(
            200,
            r#"{"rt_cd":"2","msg_cd":"OPSQ2001","msg1":"ERROR : INPUT INVALID_CHECK_ACNO"}"#,
        ),
        Reply::json(
            403,
            r#"{"error_description":"유효하지 않은 AppKey입니다.","error_code":"EGW00103"}"#,
        ),
    ]);
    let transport = transport(&server);

    let limited = transport.query::<Out>(quote()).await.unwrap_err();
    let invalid = transport.query::<Out>(quote()).await.unwrap_err();
    let auth = transport.query::<Out>(quote()).await.unwrap_err();

    assert_eq!(limited.kind(), ErrorKind::RateLimited);
    assert_eq!(limited.broker().unwrap().code(), "EGW00201");
    assert_eq!(limited.broker().unwrap().http_status(), Some(500));
    assert_eq!(invalid.kind(), ErrorKind::InvalidRequest);
    assert_eq!(invalid.broker().unwrap().http_status(), Some(200));
    assert_eq!(auth.kind(), ErrorKind::Auth);
    assert_eq!(auth.broker().unwrap().code(), "EGW00103");
}

#[tokio::test]
async fn kis_http_36_tr_cont_is_passed_up_to_the_caller() {
    let server = FakeServer::start().await;
    server.script([ok().with_header("tr_cont", "M"), ok()]);
    let transport = transport(&server);

    let with = transport.query::<Out>(quote()).await.unwrap();
    let without = transport.query::<Out>(quote()).await.unwrap();

    assert_eq!(with.tr_cont.as_deref(), Some("M"));
    assert_eq!(without.tr_cont, None);
}

// ---- Queries and mutations ----

// ---- Retrying queries ----

// ---- Logging ----

#[tokio::test]
async fn kis_http_60_each_request_is_recorded_with_its_outcome() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    server.script([
        ok().with_header("gt_uid", "abc123"),
        Reply::json(500, LIMITED),
    ]);
    let transport = transport(&server);

    transport.query::<Out>(quote()).await.unwrap();
    transport.mutate::<Out>(order()).await.unwrap_err();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let text = log.text();
    for expected in [
        "method=\"GET\"",
        "method=\"POST\"",
        QUOTE_PATH,
        ORDER_PATH,
        "tr_id=\"FHKST01010100\"",
        "class=\"query\"",
        "class=\"mutation\"",
        "attempt=1",
        "http_status=200",
        "http_status=500",
        "rt_cd=\"0\"",
        "msg_cd=\"EGW00201\"",
        "gt_uid=\"abc123\"",
        "outcome=\"rejected\"",
        "elapsed_ms=",
    ] {
        assert!(text.contains(expected), "{expected} is missing: {text}");
    }
}

#[tokio::test]
async fn kis_http_61_headers_bodies_and_query_strings_are_never_recorded() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    server.script([
        Reply::json(200, r#"{"rt_cd":"0","output":{"n":"12345678"}}"#),
        Reply::json(500, LIMITED),
        Reply::Close,
    ]);
    let transport = Setup::new(&server.url()).retry(2).build();

    let _ = transport.query::<Out>(quote()).await;
    let _ = transport.query::<Out>(quote()).await;
    let _ = transport.mutate::<Out>(order()).await;
    tokio::time::sleep(Duration::from_millis(50)).await;

    let text = log.text();
    assert!(text.contains(QUOTE_PATH), "{text}");
    assert_no_secrets(&text);
    assert!(!text.contains("FID_COND_MRKT_DIV_CODE"), "{text}");
    assert!(!text.contains("ORD_QTY"), "{text}");
}

#[tokio::test]
async fn kis_http_39_only_a_request_for_the_next_page_carries_tr_cont() {
    let server = FakeServer::start().await;
    server.script([
        ok().with_header("tr_cont", "M"),
        ok().with_header("tr_cont", "E"),
    ]);
    let transport = transport(&server);

    let first = transport.query_raw(quote()).await.unwrap();
    let second = transport.query_raw(quote().next_page()).await.unwrap();

    assert!(first.has_next_page());
    assert!(!second.has_next_page());
    let requests = server.requests();
    assert_eq!(requests[0].header("tr_cont"), None);
    assert_eq!(requests[1].header("tr_cont"), Some("N"));
}

#[tokio::test]
async fn kis_http_62_errors_carry_no_query_string_headers_or_body() {
    let server = FakeServer::start().await;
    server.script([
        Reply::Stall,
        Reply::Close,
        Reply::json(200, r#"{"rt_cd":"0","output":{"n":"12345678"}}"#),
    ]);
    let stalled = Setup::new(&server.url())
        .request_timeout(Duration::from_millis(100))
        .build();
    let refused = Setup::new(&closed_address().await).build();

    let errors = [
        stalled.query::<Out>(quote()).await.unwrap_err(),
        stalled.mutate::<Out>(order()).await.unwrap_err(),
        stalled.query::<Out>(quote()).await.unwrap_err(),
        refused.query::<Out>(quote()).await.unwrap_err(),
        refused.mutate::<Out>(order()).await.unwrap_err(),
    ];

    for error in errors {
        let mut shown = format!("{error} {error:?}");
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            shown.push_str(&format!(" {cause} {cause:?}"));
            source = cause.source();
        }
        assert_no_secrets(&shown);
        assert!(!shown.contains("FID_COND_MRKT_DIV_CODE"), "{shown}");
        assert!(!shown.contains("CANO"), "{shown}");
        assert!(
            !shown.contains(QUOTE_PATH) || !shown.contains('?'),
            "{shown}"
        );
    }
}
