//! Tests of the HTTP layer against the fake server.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use hoga_core::{ErrorKind, RateLimit, RetryPolicy, WhenLimited};
use hoga_transport::tokens::bearer;
use reqwest::header::HeaderValue;
use serde::Deserialize;

use super::test_server::{FakeServer, Reply, ok};
use super::*;
use crate::test_log::capture_log;

const TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzUxMiJ9.token-body.signature";
const ACCOUNT: &str = "12345678";

const QUOTE_PATH: &str = "/api/dostk/stkinfo";
const ORDER_PATH: &str = "/api/dostk/ordr";

const LIMITED: &str = r#"{"return_msg":"허용된 요청 개수를 초과하였습니다[1700:허용된 API 요청 개수를 초과하였습니다. 유량=1, API ID=ka10001]","return_code":5}"#;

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

const DEVICE: &str = r#"{"return_msg":"인증에 실패했습니다[8103:토큰 인증 또는 단말기인증에 실패했습니다. 실패사유=x]","return_code":3}"#;
const INVALID: &str =
    r#"{"return_msg":"인증에 실패했습니다[8005:Token이 유효하지 않습니다]","return_code":3}"#;

fn sent_tokens(server: &FakeServer) -> Vec<String> {
    server
        .requests()
        .iter()
        .map(|request| request.header("authorization").unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn kiwoom_auth_50_a_query_rejected_for_its_token_goes_out_again_with_a_new_token() {
    for rejection in [DEVICE, INVALID] {
        let server = FakeServer::start().await;
        server.script([Reply::json(200, rejection), ok()]);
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

    fn limiter(mut self, limiter: Arc<dyn Limiter>) -> Self {
        self.limiter = limiter;
        self
    }

    fn build(self) -> Transport {
        Transport::new(&self.config, self.tokens, self.limiter).unwrap()
    }
}

fn transport(server: &FakeServer) -> Transport {
    Setup::new(&server.url()).build()
}

fn quote() -> Request<Query> {
    Request::query(
        QUOTE_PATH,
        "ka10001",
        &serde_json::json!({"stk_cd": "005930", "memo": ACCOUNT}),
    )
    .unwrap()
}

fn order() -> Request<Mutation> {
    Request::post(
        ORDER_PATH,
        "kt10000",
        &serde_json::json!({"memo": ACCOUNT, "stk_cd": "005930", "ord_qty": "1"}),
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
    for secret in [TOKEN, "eyJ0", ACCOUNT, "005930"] {
        assert!(!text.contains(secret), "{secret} was exposed: {text}");
    }
}

// ---- Building requests ----

#[tokio::test]
async fn kiwoom_http_3_every_request_carries_the_required_headers() {
    let server = FakeServer::start().await;
    let transport = transport(&server);

    transport.query::<Out>(quote()).await.unwrap();
    transport.mutate::<Out>(order()).await.unwrap();

    for (received, api_id) in server.requests().iter().zip(["ka10001", "kt10000"]) {
        assert_eq!(
            received.header("authorization"),
            Some(format!("Bearer {TOKEN}").as_str())
        );
        assert_eq!(received.header("api-id"), Some(api_id));
        assert_eq!(
            received.header("content-type"),
            Some("application/json;charset=UTF-8")
        );
        // The keys travel only in the token issuance request.
        assert_eq!(received.header("appkey"), None);
        assert_eq!(received.header("secretkey"), None);
        assert_eq!(received.header("cont-yn"), None);
        assert_eq!(received.header("next-key"), None);
    }
}

#[tokio::test]
async fn kiwoom_http_4_user_agent_names_only_the_crate_and_its_version() {
    let server = FakeServer::start().await;

    transport(&server).query::<Out>(quote()).await.unwrap();

    let expected = format!("hoga-kiwoom/{}", env!("CARGO_PKG_VERSION"));
    assert_eq!(
        server.requests()[0].header("user-agent"),
        Some(expected.as_str())
    );
}

#[tokio::test]
async fn kiwoom_http_5_queries_and_mutations_are_posts_with_a_json_body() {
    let server = FakeServer::start().await;
    let transport = transport(&server);

    transport.query::<Out>(quote()).await.unwrap();
    transport.mutate::<Out>(order()).await.unwrap();

    let requests = server.requests();
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].target, QUOTE_PATH);
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({"stk_cd": "005930", "memo": ACCOUNT})
    );

    assert_eq!(requests[1].method, "POST");
    assert_eq!(requests[1].target, ORDER_PATH);
    let body: serde_json::Value = serde_json::from_slice(&requests[1].body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({"memo": ACCOUNT, "stk_cd": "005930", "ord_qty": "1"})
    );
}

// ---- Connections ----

// ---- Timeouts ----

// ---- Judging responses ----

#[tokio::test]
async fn kiwoom_http_30_a_successful_response_is_decoded_into_the_callers_type() {
    let server = FakeServer::start().await;
    server.script([Reply::json(
        200,
        r#"{"output":{"n":42,"extra":"x"},"return_code":0,"return_msg":"정상적으로 처리되었습니다"}"#,
    )]);

    let response = transport(&server).query::<Out>(quote()).await.unwrap();

    assert_eq!(response.value.output.n, 42);
}

#[tokio::test]
async fn kiwoom_http_31_a_broker_error_keeps_the_original_code_and_message() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(429, LIMITED),
        Reply::json(
            200,
            r#"{"return_msg":"잘못된 요청입니다[1504:해당 URI에서는 지원하는 API ID가 아닙니다. API ID=zz99999, URI=/api/dostk/stkinfo]","return_code":1}"#,
        ),
        Reply::json(
            200,
            r#"{"return_msg":"인증에 실패했습니다[8001:App Key와 Secret Key 검증에 실패했습니다]","return_code":"3"}"#,
        ),
    ]);
    let transport = transport(&server);

    let limited = transport.query::<Out>(quote()).await.unwrap_err();
    let invalid = transport.query::<Out>(quote()).await.unwrap_err();
    let auth = transport.query::<Out>(quote()).await.unwrap_err();

    assert_eq!(limited.kind(), ErrorKind::RateLimited);
    assert_eq!(limited.broker().unwrap().code(), "1700");
    assert_eq!(limited.broker().unwrap().http_status(), Some(429));
    assert_eq!(invalid.kind(), ErrorKind::InvalidRequest);
    assert_eq!(invalid.broker().unwrap().http_status(), Some(200));
    assert_eq!(auth.kind(), ErrorKind::Auth);
    assert_eq!(auth.broker().unwrap().code(), "8001");
}

#[tokio::test]
async fn kiwoom_http_36_the_next_key_is_passed_up_only_when_the_response_says_there_is_more() {
    let server = FakeServer::start().await;
    server.script([
        ok().with_header("cont-yn", "Y")
            .with_header("next-key", "A0059302024070400010000"),
        ok().with_header("cont-yn", "N").with_header("next-key", ""),
        ok().with_header("cont-yn", "N")
            .with_header("next-key", "A0059302024070400010000"),
        ok().with_header("cont-yn", "Y").with_header("next-key", ""),
        ok().with_header("cont-yn", "Y"),
        ok().with_header("cont-yn", "y")
            .with_header("next-key", "A0059302024070400010000"),
        ok(),
    ]);
    let transport = transport(&server);

    let with = transport.query::<Out>(quote()).await.unwrap();
    assert_eq!(
        with.next,
        Some(NextKey(HeaderValue::from_static("A0059302024070400010000")))
    );
    for case in 1..7 {
        let without = transport.query::<Out>(quote()).await.unwrap();
        assert_eq!(without.next, None, "{case}");
    }
}

// ---- Queries and mutations ----

#[tokio::test]
async fn kiwoom_http_64_each_api_has_its_own_rate_limit() {
    let server = FakeServer::start().await;
    // One call a minute for each API, rejected when over the limit.
    let limiters = ApiLimiters::new(|_| {
        RateLimiter::isolated(RateLimit::every(Duration::from_secs(60)).unwrap())
            .when_limited(WhenLimited::Reject)
    });
    let transport = Setup::new(&server.url())
        .limiter(Arc::new(limiters))
        .build();
    let other = || {
        Request::query(
            QUOTE_PATH,
            "ka10004",
            &serde_json::json!({"stk_cd": "005930"}),
        )
        .unwrap()
    };

    // The first call of each API goes out, whatever the other API has used.
    transport.query::<Out>(quote()).await.unwrap();
    transport.query::<Out>(other()).await.unwrap();
    // The second call of an API is over that API's limit.
    let again = transport.query::<Out>(quote()).await.unwrap_err();
    let other_again = transport.query::<Out>(other()).await.unwrap_err();

    assert_eq!(again.kind(), ErrorKind::RateLimited);
    assert_eq!(other_again.kind(), ErrorKind::RateLimited);
    assert!(again.broker().is_none());
    assert_eq!(server.requests().len(), 2);
}

// ---- Retrying queries ----

// ---- Logging ----

#[tokio::test]
async fn kiwoom_http_60_each_request_is_recorded_with_its_outcome() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    server.script([ok(), Reply::json(429, LIMITED)]);
    let transport = transport(&server);

    transport.query::<Out>(quote()).await.unwrap();
    transport.mutate::<Out>(order()).await.unwrap_err();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let text = log.text();
    for expected in [
        QUOTE_PATH,
        ORDER_PATH,
        "api_id=\"ka10001\"",
        "api_id=\"kt10000\"",
        "class=\"query\"",
        "class=\"mutation\"",
        "attempt=1",
        "http_status=200",
        "http_status=429",
        "code=\"1700\"",
        "outcome=\"rejected\"",
        "elapsed_ms=",
    ] {
        assert!(text.contains(expected), "{expected} is missing: {text}");
    }
}

#[tokio::test]
async fn kiwoom_http_61_headers_bodies_and_query_strings_are_never_recorded() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    server.script([
        Reply::json(200, r#"{"return_code":0,"output":{"n":"12345678"}}"#),
        Reply::json(429, LIMITED),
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
    assert!(!text.contains("stk_cd"), "{text}");
    assert!(!text.contains("ord_qty"), "{text}");
}

#[tokio::test]
async fn kiwoom_http_39_only_a_request_for_the_next_page_carries_the_paging_headers() {
    let server = FakeServer::start().await;
    server.script([
        ok().with_header("cont-yn", "Y")
            .with_header("next-key", "A0059302024070400010000"),
        ok().with_header("cont-yn", "N").with_header("next-key", ""),
    ]);
    let transport = transport(&server);

    let first = transport.query_raw(quote()).await.unwrap();
    let next = first.next_page().unwrap().clone();
    let second = transport.query_raw(quote().next_page(next)).await.unwrap();

    assert!(second.next_page().is_none());
    let requests = server.requests();
    assert_eq!(requests[0].header("cont-yn"), None);
    assert_eq!(requests[0].header("next-key"), None);
    assert_eq!(requests[1].header("cont-yn"), Some("Y"));
    assert_eq!(
        requests[1].header("next-key"),
        Some("A0059302024070400010000")
    );
    // The next page is asked for with the same body.
    assert_eq!(requests[0].body, requests[1].body);
}

#[tokio::test]
async fn kiwoom_http_62_errors_carry_no_query_string_headers_or_body() {
    let server = FakeServer::start().await;
    server.script([
        Reply::Stall,
        Reply::Close,
        Reply::json(200, r#"{"return_code":0,"output":{"n":"12345678"}}"#),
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
