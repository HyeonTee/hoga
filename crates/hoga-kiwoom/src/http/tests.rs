//! Tests of the HTTP layer against the fake server.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use hoga_core::{RateLimit, WhenLimited};
use hoga_transport::tokens::bearer;
use reqwest::header::HeaderValue;
use serde::Deserialize;
use tokio::sync::Semaphore;

use super::test_server::{FakeServer, Reply};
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
async fn kiwoom_auth_51_a_query_rejected_for_its_token_is_resent_once_with_a_new_token() {
    for rejection in [DEVICE, INVALID] {
        let server = FakeServer::start().await;
        server.script([Reply::json(200, rejection), Reply::ok()]);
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

#[tokio::test]
async fn kiwoom_auth_51_a_second_token_rejection_is_an_auth_error() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(200, DEVICE),
        Reply::json(200, INVALID),
        Reply::ok(),
    ]);
    let tokens = RotatingTokens::new();
    let transport = Setup::new(&server.url())
        .shared_tokens(Arc::clone(&tokens))
        .retry(5)
        .build();

    let error = transport.query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Auth);
    assert_eq!(error.broker().unwrap().code(), "8005");
    assert_eq!(server.requests().len(), 2);
    // The token rejected second is discarded too (KIWOOM-AUTH-50).
    assert_eq!(tokens.dropped(), ["Bearer token-1", "Bearer token-2"]);
}

#[tokio::test]
async fn kiwoom_auth_51_the_resend_happens_once_per_query_even_across_retries() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(200, DEVICE),
        Reply::json(429, LIMITED),
        Reply::json(200, DEVICE),
        Reply::ok(),
    ]);
    let tokens = RotatingTokens::new();
    let transport = Setup::new(&server.url())
        .shared_tokens(Arc::clone(&tokens))
        .retry(5)
        .build();

    let error = transport.query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Auth);
    assert_eq!(server.requests().len(), 3);
}

#[tokio::test]
async fn kiwoom_auth_51_the_error_of_a_failed_reissue_comes_back() {
    struct OnceThenNothing(AtomicUsize);
    impl TokenSource for OnceThenNothing {
        fn authorization(&self) -> BoxFuture<'_, Result<HeaderValue>> {
            Box::pin(async {
                if self.0.load(Ordering::SeqCst) == 0 {
                    bearer(TOKEN)
                } else {
                    Err(Error::new(ErrorKind::RateLimited, "issuance is blocked"))
                }
            })
        }
        fn rejected<'a>(&'a self, _: &'a HeaderValue) -> BoxFuture<'a, ()> {
            Box::pin(async {
                self.0.fetch_add(1, Ordering::SeqCst);
            })
        }
    }
    let server = FakeServer::start().await;
    server.script([Reply::json(200, DEVICE), Reply::ok()]);
    let transport = Setup::new(&server.url())
        .tokens(OnceThenNothing(AtomicUsize::new(0)))
        .build();

    let error = transport.query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn kiwoom_auth_52_a_mutation_rejected_for_its_token_is_not_resent() {
    let server = FakeServer::start().await;
    server.script([Reply::json(200, DEVICE), Reply::ok()]);
    let tokens = RotatingTokens::new();
    let transport = Setup::new(&server.url())
        .shared_tokens(Arc::clone(&tokens))
        .retry(5)
        .build();

    let error = transport.mutate::<Out>(order()).await.unwrap_err();
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(error.kind(), ErrorKind::Auth);
    assert!(error.order_definitely_not_placed());
    assert_eq!(server.requests().len(), 1);
    assert_eq!(tokens.dropped(), ["Bearer token-1"]);

    // The next request goes out with a new token.
    transport.mutate::<Out>(order()).await.unwrap();
    assert_eq!(sent_tokens(&server), ["Bearer token-1", "Bearer token-2"]);
}

#[tokio::test]
async fn kiwoom_auth_52_the_token_is_dropped_even_when_nobody_waits_for_the_mutation() {
    let server = FakeServer::start().await;
    server.script([Reply::json(200, DEVICE).after(Duration::from_millis(100))]);
    let tokens = RotatingTokens::new();
    let transport = Setup::new(&server.url())
        .shared_tokens(Arc::clone(&tokens))
        .build();

    let abandoned =
        tokio::time::timeout(Duration::from_millis(30), transport.mutate::<Out>(order())).await;
    assert!(abandoned.is_err());
    server
        .wait_until("the response was sent", |server| server.responses() == 1)
        .await;
    tokio::time::sleep(Duration::from_millis(50)).await;

    assert_eq!(tokens.dropped(), ["Bearer token-1"]);
}

struct NoToken;

impl TokenSource for NoToken {
    fn authorization(&self) -> BoxFuture<'_, Result<HeaderValue>> {
        Box::pin(async { Err(Error::new(ErrorKind::Auth, "could not get a token")) })
    }

    fn rejected<'a>(&'a self, _: &'a HeaderValue) -> BoxFuture<'a, ()> {
        Box::pin(async {})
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

struct RejectingLimiter;

impl Limiter for RejectingLimiter {
    fn acquire(&self, _: RequestClass, _: &'static str) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Err(Error::new(ErrorKind::RateLimited, "the limit was reached")) })
    }
}

/// A rate limiter that holds every request until it is opened.
struct GatedLimiter {
    gate: Semaphore,
    waiting: AtomicUsize,
}

impl GatedLimiter {
    fn new() -> Self {
        Self {
            gate: Semaphore::new(0),
            waiting: AtomicUsize::new(0),
        }
    }
}

impl Limiter for GatedLimiter {
    fn acquire(&self, _: RequestClass, _: &'static str) -> BoxFuture<'_, Result<()>> {
        Box::pin(async {
            self.waiting.fetch_add(1, Ordering::SeqCst);
            self.gate.acquire().await.unwrap().forget();
            Ok(())
        })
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

    fn tokens(mut self, tokens: impl TokenSource) -> Self {
        self.tokens = Arc::new(tokens);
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

#[tokio::test]
async fn kiwoom_http_6_redirects_are_not_followed() {
    let server = FakeServer::start().await;
    let elsewhere = format!("{}/elsewhere", server.url());
    server.script([Reply::json(302, "").with_header("location", &elsewhere)]);

    let error = transport(&server).query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Other);
    assert_eq!(server.requests().len(), 1);
}

// ---- Connections ----

#[tokio::test]
async fn kiwoom_http_12_queries_reuse_a_connection() {
    let server = FakeServer::start().await;
    let transport = transport(&server);

    for _ in 0..3 {
        transport.query::<Out>(quote()).await.unwrap();
    }

    assert_eq!(server.requests().len(), 3);
    assert_eq!(server.connections(), 1);
}

#[tokio::test]
async fn kiwoom_http_10_a_connection_idle_for_too_long_is_not_reused() {
    let server = FakeServer::start().await;
    let mut setup = Setup::new(&server.url());
    setup.config.pool_idle_timeout = Duration::from_millis(50);
    let transport = setup.build();

    transport.query::<Out>(quote()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    transport.query::<Out>(quote()).await.unwrap();

    assert_eq!(server.connections(), 2);
    assert_eq!(
        super::config::DEFAULT_POOL_IDLE_TIMEOUT,
        Duration::from_secs(3)
    );
}

#[tokio::test]
async fn kiwoom_http_11_every_mutation_uses_a_new_connection_and_closes_it() {
    let server = FakeServer::start().await;
    let transport = transport(&server);

    transport.query::<Out>(quote()).await.unwrap();
    transport.mutate::<Out>(order()).await.unwrap();
    transport.mutate::<Out>(order()).await.unwrap();
    transport.query::<Out>(quote()).await.unwrap();

    let requests = server.requests();
    let connections: Vec<_> = requests.iter().map(|request| request.connection).collect();
    // Queries keep using connection 0, and each mutation gets a new connection.
    assert_eq!(connections, [0, 1, 2, 0]);
    assert_eq!(requests[1].header("connection"), Some("close"));
    assert_eq!(requests[2].header("connection"), Some("close"));
    server
        .wait_until("the mutation connections were closed", |server| {
            server.open_connections() == 1
        })
        .await;
}

#[tokio::test]
async fn kiwoom_http_13_dropping_the_transport_closes_its_connections() {
    let server = FakeServer::start().await;
    let transport = transport(&server);
    let clone = transport.clone();
    transport.query::<Out>(quote()).await.unwrap();
    assert_eq!(server.open_connections(), 1);

    drop(transport);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(server.open_connections(), 1, "a clone is still alive");

    drop(clone);
    server
        .wait_until("the connection was closed", |server| {
            server.open_connections() == 0
        })
        .await;
}

// ---- Timeouts ----

#[tokio::test]
async fn kiwoom_http_20_transport_rejects_zero_timeouts() {
    let server = FakeServer::start().await;
    let setup = Setup::new(&server.url()).request_timeout(Duration::ZERO);
    let result = Transport::new(&setup.config, setup.tokens, setup.limiter);

    assert_eq!(result.err().unwrap().kind(), ErrorKind::Configuration);
}

#[tokio::test]
async fn kiwoom_http_21_a_query_that_gets_no_response_in_time_is_a_transport_error() {
    let server = FakeServer::start().await;
    server.script([Reply::Stall]);
    let transport = Setup::new(&server.url())
        .request_timeout(Duration::from_millis(100))
        .build();

    let error = transport.query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Transport);
    assert!(error.is_retryable());
    assert!(error.to_string().contains("timed out"));
}

#[tokio::test]
async fn kiwoom_http_21_the_time_limit_covers_the_body_too() {
    let server = FakeServer::start().await;
    // The headers arrive at once, but the body never reaches the promised length.
    server.script([Reply::json(200, "").with_header("content-length", "100")]);
    let transport = Setup::new(&server.url())
        .request_timeout(Duration::from_millis(100))
        .build();

    let error = transport.query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Transport);
    assert!(error.to_string().contains("timed out"), "{error}");
}

#[tokio::test]
async fn kiwoom_http_22_waiting_for_the_limiter_does_not_count_against_the_time_limit() {
    let server = FakeServer::start().await;
    let limiter = Arc::new(GatedLimiter::new());
    let transport = Setup::new(&server.url())
        .request_timeout(Duration::from_millis(100))
        .limiter(limiter.clone())
        .build();

    let pending = tokio::spawn(async move { transport.query::<Out>(quote()).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    limiter.gate.add_permits(1);

    assert_eq!(pending.await.unwrap().unwrap().value.output.n, 1);
}

#[tokio::test]
async fn kiwoom_http_23_a_body_over_16_mib_is_a_decode_error() {
    let server = FakeServer::start().await;
    let huge = Reply::Respond {
        status: 200,
        headers: Vec::new(),
        body: vec![b' '; MAX_BODY_BYTES + 1],
    };
    server.script([huge.clone(), huge]);
    let transport = transport(&server);

    let query = transport.query::<Out>(quote()).await.unwrap_err();
    let mutation = transport.mutate::<Out>(order()).await.unwrap_err();

    assert_eq!(query.kind(), ErrorKind::Decode);
    assert_eq!(mutation.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(!mutation.order_definitely_not_placed());
}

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
async fn kiwoom_http_34_a_response_that_cannot_be_judged_is_classified_by_status() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(404, ""),
        Reply::json(200, "<html>ok</html>"),
        Reply::json(502, "<html>Bad Gateway</html>"),
    ]);
    let transport = transport(&server);

    let kinds = [
        transport.query::<Out>(quote()).await.unwrap_err().kind(),
        transport.query::<Out>(quote()).await.unwrap_err().kind(),
        transport.query::<Out>(quote()).await.unwrap_err().kind(),
    ];

    assert_eq!(
        kinds,
        [ErrorKind::Other, ErrorKind::Decode, ErrorKind::Transport]
    );
}

#[tokio::test]
async fn kiwoom_http_35_a_success_that_does_not_fit_the_type_is_a_decode_error_without_the_body() {
    let server = FakeServer::start().await;
    server.script([Reply::json(
        200,
        r#"{"return_code":0,"output":{"n":"12345678-01"}}"#,
    )]);

    let error = transport(&server).query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    let shown = format!("{error} {error:?}");
    assert!(shown.contains(QUOTE_PATH));
    assert!(!shown.contains("12345678"));
}

#[tokio::test]
async fn kiwoom_http_36_the_next_key_is_passed_up_only_when_the_response_says_there_is_more() {
    let server = FakeServer::start().await;
    server.script([
        Reply::ok()
            .with_header("cont-yn", "Y")
            .with_header("next-key", "A0059302024070400010000"),
        Reply::ok()
            .with_header("cont-yn", "N")
            .with_header("next-key", ""),
        Reply::ok()
            .with_header("cont-yn", "N")
            .with_header("next-key", "A0059302024070400010000"),
        Reply::ok()
            .with_header("cont-yn", "Y")
            .with_header("next-key", ""),
        Reply::ok().with_header("cont-yn", "Y"),
        Reply::ok()
            .with_header("cont-yn", "y")
            .with_header("next-key", "A0059302024070400010000"),
        Reply::ok(),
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

#[tokio::test]
async fn kiwoom_http_37_an_empty_success_is_still_a_success() {
    #[derive(Debug, Deserialize)]
    struct Loose {
        output: serde_json::Value,
    }
    let server = FakeServer::start().await;
    server.script([Reply::json(200, r#"{"return_code":0,"output":{}}"#)]);

    let response = transport(&server).query::<Loose>(quote()).await.unwrap();

    assert_eq!(response.value.output, serde_json::json!({}));
}

// ---- Queries and mutations ----

#[tokio::test]
async fn kiwoom_http_41_every_attempt_goes_through_the_limiter() {
    let server = FakeServer::start().await;
    server.script([Reply::json(429, LIMITED), Reply::json(429, LIMITED)]);
    let limiter = Arc::new(CountingLimiter::default());
    let transport = Setup::new(&server.url())
        .retry(3)
        .limiter(limiter.clone())
        .build();

    transport.query::<Out>(quote()).await.unwrap();
    transport.mutate::<Out>(order()).await.unwrap();

    assert_eq!(limiter.queries.load(Ordering::SeqCst), 3);
    assert_eq!(limiter.mutations.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn kiwoom_http_42_a_waiting_mutation_goes_out_before_waiting_queries() {
    let server = FakeServer::start().await;
    // A generous interval lets the two queries queue up first even on a slow machine.
    let interval = Duration::from_millis(200);
    let limiter = RateLimiter::isolated(RateLimit::every(interval).unwrap());
    let transport = Setup::new(&server.url()).limiter(Arc::new(limiter)).build();
    // Use up the first turn so that every later request waits in the rate limiter.
    transport.query::<Out>(quote()).await.unwrap();

    let queries: Vec<_> = (0..2)
        .map(|_| {
            let transport = transport.clone();
            tokio::spawn(async move { transport.query::<Out>(quote()).await.map(|_| ()) })
        })
        .collect();
    tokio::time::sleep(interval / 3).await;
    transport.mutate::<Out>(order()).await.unwrap();
    for query in queries {
        query.await.unwrap().unwrap();
    }

    let order_of_arrival: Vec<_> = server
        .requests()
        .iter()
        .map(|received| received.header("api-id").unwrap().to_owned())
        .collect();
    assert_eq!(
        order_of_arrival,
        ["ka10001", "kt10000", "ka10001", "ka10001"]
    );
}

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

#[tokio::test]
async fn kiwoom_http_41_a_rejecting_limiter_keeps_the_request_from_being_sent() {
    let server = FakeServer::start().await;
    let limiter = RateLimiter::isolated(RateLimit::every(Duration::from_secs(60)).unwrap())
        .when_limited(WhenLimited::Reject);
    let transport = Setup::new(&server.url()).limiter(Arc::new(limiter)).build();
    transport.query::<Out>(quote()).await.unwrap();

    let query = transport.query::<Out>(quote()).await.unwrap_err();
    let mutation = transport.mutate::<Out>(order()).await.unwrap_err();

    assert_eq!(query.kind(), ErrorKind::RateLimited);
    assert_eq!(mutation.kind(), ErrorKind::RateLimited);
    assert!(mutation.order_definitely_not_placed());
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn kiwoom_http_59_a_refusal_by_the_own_limiter_is_not_retried() {
    let server = FakeServer::start().await;
    let transport = Setup::new(&server.url())
        .limiter(Arc::new(RejectingLimiter))
        .retry(5)
        .build();

    let started = tokio::time::Instant::now();
    let error = transport.query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert_eq!(
        started.elapsed(),
        Duration::ZERO,
        "no retry delay was slept"
    );
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn kiwoom_http_43_a_mutation_is_sent_once_when_the_server_drops_the_connection() {
    let server = FakeServer::start().await;
    server.script([Reply::Close]);
    let transport = Setup::new(&server.url()).retry(5).build();

    let error = transport.mutate::<Out>(order()).await.unwrap_err();
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(!error.order_definitely_not_placed());
    assert!(!error.is_retryable());
    assert_eq!(server.requests().len(), 1);
    assert_eq!(server.connections(), 1);
}

#[tokio::test]
async fn kiwoom_http_43_a_mutation_is_sent_once_after_earlier_connections_were_closed() {
    let server = FakeServer::start().await;
    // After the server has closed the connections of the earlier query and mutation, the
    // mutation is cut off without a response.
    server.script([
        Reply::ok().then_close(),
        Reply::ok().then_close(),
        Reply::Close,
    ]);
    let transport = Setup::new(&server.url()).retry(5).build();

    transport.query::<Out>(quote()).await.unwrap();
    transport.mutate::<Out>(order()).await.unwrap();
    let error = transport.mutate::<Out>(order()).await.unwrap_err();
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
    assert_eq!(server.requests().len(), 3);
    assert_eq!(server.connections(), 3);
}

#[tokio::test]
async fn kiwoom_http_43_a_mutation_is_not_retried_on_errors_that_queries_retry() {
    let server = FakeServer::start().await;
    server.script([Reply::json(429, LIMITED), Reply::json(502, "bad gateway")]);
    let transport = Setup::new(&server.url()).retry(5).build();

    let limited = transport.mutate::<Out>(order()).await.unwrap_err();
    let gateway = transport.mutate::<Out>(order()).await.unwrap_err();

    assert_eq!(limited.kind(), ErrorKind::RateLimited);
    assert_eq!(gateway.kind(), ErrorKind::OrderOutcomeUnknown);
    assert_eq!(server.requests().len(), 2);
}

#[tokio::test]
async fn kiwoom_http_44_a_mutation_that_cannot_connect_was_definitely_not_placed() {
    let transport = Setup::new(&closed_address().await).build();

    let error = transport.mutate::<Out>(order()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Transport);
    assert!(error.order_definitely_not_placed());
}

#[tokio::test]
async fn kiwoom_http_44_a_mutation_without_a_token_or_a_turn_is_never_sent() {
    let server = FakeServer::start().await;
    let no_token = Setup::new(&server.url()).tokens(NoToken).build();
    let no_turn = Setup::new(&server.url())
        .limiter(Arc::new(RejectingLimiter))
        .build();

    let auth = no_token.mutate::<Out>(order()).await.unwrap_err();
    let limited = no_turn.mutate::<Out>(order()).await.unwrap_err();
    tokio::time::sleep(Duration::from_millis(50)).await;

    assert_eq!(auth.kind(), ErrorKind::Auth);
    assert!(auth.order_definitely_not_placed());
    assert_eq!(limited.kind(), ErrorKind::RateLimited);
    assert!(limited.order_definitely_not_placed());
    assert_eq!(server.connections(), 0);
}

#[tokio::test]
async fn kiwoom_http_45_a_mutation_the_broker_rejected_was_definitely_not_placed() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(429, LIMITED),
        Reply::json(
            200,
            r#"{"return_code":20,"return_msg":"[2000](571489:주문가능금액을 초과했습니다)"}"#,
        ),
    ]);
    let transport = transport(&server);

    let limited = transport.mutate::<Out>(order()).await.unwrap_err();
    let rejected = transport.mutate::<Out>(order()).await.unwrap_err();

    assert_eq!(limited.kind(), ErrorKind::RateLimited);
    assert!(limited.order_definitely_not_placed());
    assert_eq!(rejected.kind(), ErrorKind::OrderRejected);
    assert_eq!(rejected.broker().unwrap().code(), "20");
    assert_eq!(rejected.http_status(), Some(200));
    assert!(rejected.order_definitely_not_placed());
}

#[tokio::test]
async fn kiwoom_http_46_a_mutation_without_a_judgeable_response_has_an_unknown_outcome() {
    let server = FakeServer::start().await;
    server.script([
        Reply::Stall,
        Reply::json(200, "<html>ok</html>"),
        Reply::json(200, ""),
        Reply::json(500, "<html>Internal Server Error</html>"),
        Reply::json(200, r#"{"return_code":"ok"}"#),
        Reply::json(201, r#"{"return_code":0}"#),
    ]);
    let transport = Setup::new(&server.url())
        .request_timeout(Duration::from_millis(100))
        .build();

    for case in 0..6 {
        let error = transport.mutate::<Out>(order()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown, "{case}");
        assert!(!error.order_definitely_not_placed(), "{case}");
        assert!(!error.is_retryable(), "{case}");
    }
    assert_eq!(server.requests().len(), 6);
}

#[tokio::test]
async fn kiwoom_http_47_an_accepted_mutation_that_cannot_be_decoded_has_an_unknown_outcome() {
    let server = FakeServer::start().await;
    server.script([Reply::json(200, r#"{"ord_no":"0000117","return_code":0}"#)]);

    let error = transport(&server).mutate::<Out>(order()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(!error.order_definitely_not_placed());
    assert!(!format!("{error} {error:?}").contains("0000117"));
}

#[tokio::test]
async fn kiwoom_http_58_an_unknown_outcome_carries_the_time_the_mutation_was_sent() {
    let server = FakeServer::start().await;
    server.script([
        Reply::Close,
        Reply::json(200, r#"{"ord_no":"0000117","return_code":0}"#),
        Reply::json(429, LIMITED),
    ]);
    let transport = transport(&server);
    let before = hoga_core::jiff::Timestamp::now();

    let cut = transport.mutate::<Out>(order()).await.unwrap_err();
    let undecoded = transport.mutate::<Out>(order()).await.unwrap_err();
    let limited = transport.mutate::<Out>(order()).await.unwrap_err();
    let unsent = Setup::new(&closed_address().await)
        .build()
        .mutate::<Out>(order())
        .await
        .unwrap_err();

    let after = hoga_core::jiff::Timestamp::now();
    for unknown in [cut, undecoded] {
        assert_eq!(unknown.kind(), ErrorKind::OrderOutcomeUnknown);
        let at = unknown.order_sent_at().unwrap();
        assert!(before <= at && at <= after, "{at}");
    }
    assert_eq!(limited.order_sent_at(), None);
    assert!(unsent.order_definitely_not_placed());
    assert_eq!(unsent.order_sent_at(), None);
}

#[tokio::test]
async fn kiwoom_http_58_an_accepted_mutation_carries_the_time_it_was_sent() {
    let server = FakeServer::start().await;
    let transport = transport(&server);
    let before = hoga_core::jiff::Timestamp::now();

    let accepted = transport.mutate::<Out>(order()).await.unwrap();
    let queried = transport.query::<Out>(quote()).await.unwrap();

    let after = hoga_core::jiff::Timestamp::now();
    let at = accepted.sent_at.unwrap();
    assert!(before <= at && at <= after, "{at}");
    assert_eq!(queried.sent_at, None);
}

#[tokio::test]
async fn kiwoom_http_48_a_mutation_dropped_while_waiting_for_its_turn_is_never_sent() {
    let server = FakeServer::start().await;
    let limiter = Arc::new(GatedLimiter::new());
    let transport = Setup::new(&server.url()).limiter(limiter.clone()).build();

    let pending = Box::pin(transport.mutate::<Out>(order()));
    let waited = tokio::time::timeout(Duration::from_millis(100), pending).await;
    assert!(waited.is_err(), "it should still be waiting for its turn");
    assert_eq!(limiter.waiting.load(Ordering::SeqCst), 1);
    // The timeout dropped the future. Opening the gate now must send nothing.
    limiter.gate.add_permits(10);
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(server.connections(), 0);
    assert!(server.requests().is_empty());
}

#[tokio::test]
async fn kiwoom_http_49_a_mutation_dropped_after_sending_still_completes_and_is_recorded() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    server.script([Reply::ok().after(Duration::from_millis(200))]);
    let transport = transport(&server);

    let mut pending = Box::pin(transport.mutate::<Out>(order()));
    tokio::select! {
        _ = &mut pending => panic!("the response has not arrived yet"),
        () = server.wait_until("the request arrived", |server| server.requests().len() == 1) => {}
    }
    drop(pending);
    drop(transport);

    server
        .wait_until("the response was sent in full", |server| {
            server.responses() == 1
        })
        .await;
    for _ in 0..200 {
        if log.text().contains("a mutation nobody was waiting for") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let text = log.text();
    assert!(text.contains("a mutation nobody was waiting for"), "{text}");
    assert!(text.contains("outcome=\"success\""), "{text}");
    assert!(text.contains(ORDER_PATH), "{text}");
    assert_no_secrets(&text);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn kiwoom_http_55_a_dropped_query_stops_its_exchange() {
    let server = FakeServer::start().await;
    server.script([Reply::Stall]);
    let transport = transport(&server);

    let mut pending = Box::pin(transport.query::<Out>(quote()));
    tokio::select! {
        _ = &mut pending => panic!("no response ever arrives"),
        () = server.wait_until("the request arrived", |server| server.requests().len() == 1) => {}
    }
    drop(pending);

    server
        .wait_until("the connection was closed", |server| {
            server.open_connections() == 0
        })
        .await;
}

#[tokio::test]
async fn kiwoom_http_56_query_errors_say_nothing_about_orders() {
    let server = FakeServer::start().await;
    server.script([Reply::json(429, LIMITED)]);
    let refused = Setup::new(&closed_address().await).build();

    let rejected = transport(&server).query::<Out>(quote()).await.unwrap_err();
    let not_connected = refused.query::<Out>(quote()).await.unwrap_err();

    assert!(!rejected.order_definitely_not_placed());
    assert!(!not_connected.order_definitely_not_placed());
    assert_eq!(not_connected.kind(), ErrorKind::Transport);
}

// ---- Retrying queries ----

#[tokio::test]
async fn kiwoom_http_50_queries_are_retried_on_rate_limit_and_transport_errors() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(429, LIMITED),
        Reply::Close,
        Reply::json(502, "bad gateway"),
    ]);
    let transport = Setup::new(&server.url()).retry(4).build();

    let response = transport.query::<Out>(quote()).await.unwrap();

    assert_eq!(response.value.output.n, 1);
    assert_eq!(server.requests().len(), 4);
}

#[tokio::test]
async fn kiwoom_http_50_queries_are_not_retried_on_other_errors() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(
            200,
            r#"{"return_msg":"인증에 실패했습니다[8001:App Key와 Secret Key 검증에 실패했습니다]","return_code":3}"#,
        ),
        Reply::json(200, r#"{"return_code":0,"output":"wrong shape"}"#),
        Reply::json(404, ""),
    ]);
    let transport = Setup::new(&server.url()).retry(4).build();

    let kinds = [
        transport.query::<Out>(quote()).await.unwrap_err().kind(),
        transport.query::<Out>(quote()).await.unwrap_err().kind(),
        transport.query::<Out>(quote()).await.unwrap_err().kind(),
    ];

    assert_eq!(
        kinds,
        [ErrorKind::Auth, ErrorKind::Decode, ErrorKind::Other]
    );
    assert_eq!(server.requests().len(), 3);
}

#[tokio::test]
async fn kiwoom_http_53_the_last_error_is_returned_when_every_attempt_fails() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    server.script([
        Reply::json(502, "bad gateway"),
        Reply::json(502, "bad gateway"),
        Reply::json(429, LIMITED),
    ]);
    let transport = Setup::new(&server.url()).retry(3).build();

    let error = transport.query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert_eq!(error.broker().unwrap().code(), "1700");
    assert_eq!(server.requests().len(), 3);
    let text = log.text();
    assert!(text.contains("still failed after retries"), "{text}");
    assert!(text.contains("attempts=3"), "{text}");
}

#[tokio::test]
async fn kiwoom_http_53_no_retry_policy_sends_once() {
    let server = FakeServer::start().await;
    server.script([Reply::json(429, LIMITED)]);

    let error = transport(&server).query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert_eq!(server.requests().len(), 1);
}

// ---- Logging ----

#[tokio::test]
async fn kiwoom_http_60_each_request_is_recorded_with_its_outcome() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    server.script([Reply::ok(), Reply::json(429, LIMITED)]);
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
        Reply::ok()
            .with_header("cont-yn", "Y")
            .with_header("next-key", "A0059302024070400010000"),
        Reply::ok()
            .with_header("cont-yn", "N")
            .with_header("next-key", ""),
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
async fn kiwoom_http_63_transport_errors_say_whether_they_timed_out_or_never_connected() {
    let server = FakeServer::start().await;
    server.script([Reply::Stall, Reply::Close]);
    let stalled = Setup::new(&server.url())
        .request_timeout(Duration::from_millis(100))
        .build();
    let refused = Setup::new(&closed_address().await).build();

    let timed_out = stalled.query::<Out>(quote()).await.unwrap_err();
    let dropped = stalled.query::<Out>(quote()).await.unwrap_err();
    let not_connected = refused.query::<Out>(quote()).await.unwrap_err();

    assert!(timed_out.is_timeout() && !timed_out.is_connect());
    assert!(!dropped.is_timeout() && !dropped.is_connect());
    assert!(not_connected.is_connect() && !not_connected.is_timeout());
    for error in [timed_out, dropped, not_connected] {
        assert_eq!(error.kind(), ErrorKind::Transport);
    }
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

#[tokio::test]
async fn transport_and_its_futures_are_send() {
    fn assert_send<T: Send>(_: &T) {}
    let server = FakeServer::start().await;
    let transport = transport(&server);

    let query = transport.query::<Out>(quote());
    let mutation = transport.mutate::<Out>(order());

    assert_send(&transport);
    assert_send(&query);
    assert_send(&mutation);
}
