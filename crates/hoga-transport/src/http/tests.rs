//! Tests of the HTTP transport against the fake server, with a made-up broker protocol.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use hoga_core::{BoxFuture, BrokerError, RateLimit, RateLimiter, WhenLimited};
use reqwest::header::{HeaderName, HeaderValue};
use serde::Deserialize;
use tokio::sync::Semaphore;
use tracing::field;

use super::test_server::{FakeServer, Reply};
use super::*;
use crate::http as engine;
use crate::test_log::capture_log;
use crate::tokens::bearer;

const TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzUxMiJ9.token-body.signature";
const ACCOUNT: &str = "12345678";

const QUOTE_PATH: &str = "/acme/quote";
const ORDER_PATH: &str = "/acme/order";

const LIMITED: &str = r#"{"status":"error","code":"LIMIT","message":"too many requests"}"#;

/// A broker that does not exist. Its API sends queries as a `GET` with a query string and
/// mutations as a `POST` with a JSON body, and answers with a `status` of `ok` or `error`.
struct Acme;

#[derive(Deserialize)]
struct Envelope {
    status: Option<String>,
    code: Option<String>,
    message: Option<String>,
}

impl Protocol for Acme {
    type Page = Option<String>;

    const USER_AGENT: &'static str = "hoga-acme/0";
    const CODE_FIELD: &'static str = "code";

    fn span(
        &self,
        class: RequestClass,
        method: &Method,
        path: &'static str,
        api: &'static str,
        attempt: u32,
    ) -> Span {
        tracing::debug_span!(
            "acme_http",
            method = method.as_str(),
            path,
            api,
            class = class.as_str(),
            attempt,
            http_status = field::Empty,
            code = field::Empty,
            outcome = field::Empty,
            elapsed_ms = field::Empty,
        )
    }

    fn headers(&self, api: &'static str, authorization: HeaderValue) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, authorization);
        headers.insert(
            HeaderName::from_static("x-api"),
            HeaderValue::from_static(api),
        );
        headers
    }

    fn page(&self, headers: &HeaderMap) -> Option<String> {
        Some(headers.get("x-next")?.to_str().ok()?.to_owned())
    }

    fn judge(&self, http_status: u16, body: &[u8]) -> Judgement {
        let envelope = body
            .starts_with(b"{")
            .then(|| serde_json::from_slice::<Envelope>(body).ok())
            .flatten();
        let Some(envelope) = envelope else {
            return Judgement::unjudged(http_status);
        };
        match envelope.status.as_deref() {
            Some("ok") if http_status == 200 => Judgement::Success,
            Some("error") => {
                let code = envelope.code.unwrap_or_default();
                let kind = match code.as_str() {
                    "LIMIT" => ErrorKind::RateLimited,
                    "TOKEN-EXPIRED" | "TOKEN-INVALID" | "KEY" => ErrorKind::Auth,
                    _ => ErrorKind::Other,
                };
                Judgement::Rejected(
                    Error::new(kind, "the broker rejected the request").with_broker(
                        BrokerError::new(
                            "acme",
                            code,
                            envelope.message.unwrap_or_default(),
                            Some(http_status),
                        ),
                    ),
                )
            }
            _ => Judgement::unjudged(http_status),
        }
    }

    fn is_token_rejected(&self, error: &Error) -> bool {
        error
            .broker()
            .is_some_and(|broker| matches!(broker.code(), "TOKEN-EXPIRED" | "TOKEN-INVALID"))
    }

    fn accepted_order_number(&self, body: &[u8]) -> Option<String> {
        let body: serde_json::Value = serde_json::from_slice(body).ok()?;
        let number = body.get("order_number")?.as_str()?;
        number
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| number.to_owned())
    }
}

/// A query as the tests write it. The address is added when it is sent.
struct Ask {
    path: &'static str,
    api: &'static str,
    params: Vec<(&'static str, String)>,
}

/// A mutation as the tests write it. The address is added when it is sent.
struct Place {
    path: &'static str,
    api: &'static str,
    /// The path to send to when it differs from the one named in logs.
    target: Option<&'static str>,
    headers: HeaderMap,
    method: Method,
    body: Option<Vec<u8>>,
}

/// The transport under test, with the conveniences a broker crate adds on top of it.
#[derive(Clone)]
struct Transport(engine::Transport<Acme>);

impl Transport {
    async fn query<T: DeserializeOwned>(&self, ask: Ask) -> Result<Response<T, Option<String>>> {
        self.query_raw(ask).await?.into_response()
    }

    async fn query_raw(&self, ask: Ask) -> Result<Raw<Option<String>>> {
        let query = Query {
            path: ask.path,
            api: ask.api,
            method: Method::GET,
            url: self.0.base_url().join(ask.path, &ask.params),
            headers: HeaderMap::new(),
            body: None,
        };
        self.0.query(&query).await
    }

    async fn mutate<T: DeserializeOwned>(
        &self,
        place: Place,
    ) -> Result<Response<T, Option<String>>> {
        self.0.mutate(self.mutation(place)).await
    }

    async fn mutate_undecoded(&self, place: Place) -> Result<Raw<Option<String>>> {
        self.0.mutate_undecoded(self.mutation(place)).await
    }

    fn mutation(&self, place: Place) -> Mutation {
        Mutation {
            path: place.path,
            api: place.api,
            method: place.method,
            url: self
                .0
                .base_url()
                .join(place.target.unwrap_or(place.path), &[]),
            headers: place.headers,
            body: place.body,
        }
    }
}

fn ok() -> Reply {
    Reply::json(200, r#"{"status":"ok","output":{"n":1}}"#)
}

async fn start() -> FakeServer {
    FakeServer::start(ok()).await
}

fn quote() -> Ask {
    Ask {
        path: QUOTE_PATH,
        api: "quote",
        params: vec![
            ("symbol_code", "005930".to_owned()),
            ("memo", ACCOUNT.to_owned()),
        ],
    }
}

fn order() -> Place {
    Place {
        path: ORDER_PATH,
        api: "order",
        target: None,
        headers: HeaderMap::new(),
        method: Method::POST,
        body: Some(
            serde_json::to_vec(&serde_json::json!({
                "memo": ACCOUNT,
                "symbol_code": "005930",
                "order_quantity": "1",
            }))
            .unwrap(),
        ),
    }
}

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

const EXPIRED: &str =
    r#"{"status":"error","code":"TOKEN-EXPIRED","message":"the token has expired"}"#;
const INVALID: &str =
    r#"{"status":"error","code":"TOKEN-INVALID","message":"the token is not valid"}"#;

fn sent_tokens(server: &FakeServer) -> Vec<String> {
    server
        .requests()
        .iter()
        .map(|request| request.header("authorization").unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn transport_http_71_a_query_rejected_for_its_token_is_resent_once_with_a_new_token() {
    for rejection in [EXPIRED, INVALID] {
        let server = start().await;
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

#[tokio::test]
async fn transport_http_71_a_second_token_rejection_is_an_auth_error() {
    let server = start().await;
    server.script([Reply::json(200, EXPIRED), Reply::json(200, INVALID), ok()]);
    let tokens = RotatingTokens::new();
    let transport = Setup::new(&server.url())
        .shared_tokens(Arc::clone(&tokens))
        .retry(5)
        .build();

    let error = transport.query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Auth);
    assert_eq!(error.broker().unwrap().code(), "TOKEN-INVALID");
    assert_eq!(server.requests().len(), 2);
    // The token rejected second is discarded too (TRANSPORT-HTTP-70).
    assert_eq!(tokens.dropped(), ["Bearer token-1", "Bearer token-2"]);
}

#[tokio::test]
async fn transport_http_71_the_resend_happens_once_per_query_even_across_retries() {
    let server = start().await;
    server.script([
        Reply::json(200, EXPIRED),
        Reply::json(429, LIMITED),
        Reply::json(200, EXPIRED),
        ok(),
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
async fn transport_http_71_the_error_of_a_failed_reissue_comes_back() {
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
    let server = start().await;
    server.script([Reply::json(200, EXPIRED), ok()]);
    let transport = Setup::new(&server.url())
        .tokens(OnceThenNothing(AtomicUsize::new(0)))
        .build();

    let error = transport.query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn transport_http_72_a_mutation_rejected_for_its_token_is_not_resent() {
    let server = start().await;
    server.script([Reply::json(200, EXPIRED), ok()]);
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
async fn transport_http_70_the_token_is_dropped_even_when_nobody_waits_for_the_mutation() {
    let server = start().await;
    server.script([Reply::json(200, EXPIRED).after(Duration::from_millis(100))]);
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
        Transport(engine::Transport::new(&self.config, Acme, self.tokens, self.limiter).unwrap())
    }
}

fn transport(server: &FakeServer) -> Transport {
    Setup::new(&server.url()).build()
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
async fn transport_http_6_redirects_are_not_followed() {
    let server = start().await;
    let elsewhere = format!("{}/elsewhere", server.url());
    server.script([Reply::json(302, "").with_header("location", &elsewhere)]);

    let error = transport(&server).query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Other);
    assert_eq!(server.requests().len(), 1);
}

// ---- Connections ----

#[tokio::test]
async fn transport_http_12_queries_reuse_a_connection() {
    let server = start().await;
    let transport = transport(&server);

    for _ in 0..3 {
        transport.query::<Out>(quote()).await.unwrap();
    }

    assert_eq!(server.requests().len(), 3);
    assert_eq!(server.connections(), 1);
}

#[tokio::test]
async fn transport_http_10_a_connection_idle_for_too_long_is_not_reused() {
    let server = start().await;
    let mut setup = Setup::new(&server.url());
    setup.config.pool_idle_timeout = Duration::from_millis(50);
    let transport = setup.build();

    transport.query::<Out>(quote()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    transport.query::<Out>(quote()).await.unwrap();

    assert_eq!(server.connections(), 2);
    assert_eq!(DEFAULT_POOL_IDLE_TIMEOUT, Duration::from_secs(3));
}

#[tokio::test]
async fn transport_http_11_every_mutation_uses_a_new_connection_and_closes_it() {
    let server = start().await;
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
async fn transport_http_13_dropping_the_transport_closes_its_connections() {
    let server = start().await;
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
async fn transport_http_20_transport_rejects_zero_timeouts() {
    let server = start().await;
    let setup = Setup::new(&server.url()).request_timeout(Duration::ZERO);
    let result = engine::Transport::new(&setup.config, Acme, setup.tokens, setup.limiter);

    assert_eq!(result.err().unwrap().kind(), ErrorKind::Configuration);
}

#[tokio::test]
async fn transport_http_21_a_query_that_gets_no_response_in_time_is_a_transport_error() {
    let server = start().await;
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
async fn transport_http_21_the_time_limit_covers_the_body_too() {
    let server = start().await;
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
async fn transport_http_22_waiting_for_the_limiter_does_not_count_against_the_time_limit() {
    let server = start().await;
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
async fn transport_http_23_a_body_over_16_mib_is_a_decode_error() {
    let server = start().await;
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
async fn transport_http_34_a_response_that_cannot_be_judged_is_classified_by_status() {
    let server = start().await;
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
async fn transport_http_35_a_success_that_does_not_fit_the_type_is_a_decode_error_without_the_body()
{
    let server = start().await;
    server.script([Reply::json(
        200,
        r#"{"status":"ok","output":{"n":"12345678-01"}}"#,
    )]);

    let error = transport(&server).query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    let shown = format!("{error} {error:?}");
    assert!(shown.contains(QUOTE_PATH));
    assert!(!shown.contains("12345678"));
}

#[tokio::test]
async fn transport_http_36_what_the_protocol_reads_from_the_headers_comes_with_the_response() {
    let server = start().await;
    server.script([ok().with_header("x-next", "page-2"), ok()]);
    let transport = transport(&server);

    let with = transport.query::<Out>(quote()).await.unwrap();
    let without = transport.query_raw(quote()).await.unwrap();

    assert_eq!(with.page.as_deref(), Some("page-2"));
    assert_eq!(without.page(), &None);
}

#[tokio::test]
async fn transport_http_37_an_empty_success_is_still_a_success() {
    #[derive(Debug, Deserialize)]
    struct Loose {
        output: serde_json::Value,
    }
    let server = start().await;
    server.script([Reply::json(200, r#"{"status":"ok","output":{}}"#)]);

    let response = transport(&server).query::<Loose>(quote()).await.unwrap();

    assert_eq!(response.value.output, serde_json::json!({}));
}

// ---- Queries and mutations ----

#[tokio::test]
async fn transport_http_41_every_attempt_goes_through_the_limiter() {
    let server = start().await;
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
async fn transport_http_42_a_waiting_mutation_goes_out_before_waiting_queries() {
    let server = start().await;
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
        .map(|received| received.header("x-api").unwrap().to_owned())
        .collect();
    assert_eq!(order_of_arrival, ["quote", "order", "quote", "quote"]);
}

#[tokio::test]
async fn transport_http_41_a_rejecting_limiter_keeps_the_request_from_being_sent() {
    let server = start().await;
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
async fn transport_http_59_a_refusal_by_the_own_limiter_is_not_retried() {
    let server = start().await;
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
async fn transport_http_43_a_mutation_is_sent_once_when_the_server_drops_the_connection() {
    let server = start().await;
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
async fn transport_http_43_a_mutation_is_sent_once_after_earlier_connections_were_closed() {
    let server = start().await;
    // After the server has closed the connections of the earlier query and mutation, the
    // mutation is cut off without a response.
    server.script([ok().then_close(), ok().then_close(), Reply::Close]);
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
async fn transport_http_43_a_mutation_is_not_retried_on_errors_that_queries_retry() {
    let server = start().await;
    server.script([Reply::json(429, LIMITED), Reply::json(502, "bad gateway")]);
    let transport = Setup::new(&server.url()).retry(5).build();

    let limited = transport.mutate::<Out>(order()).await.unwrap_err();
    let gateway = transport.mutate::<Out>(order()).await.unwrap_err();

    assert_eq!(limited.kind(), ErrorKind::RateLimited);
    assert_eq!(gateway.kind(), ErrorKind::OrderOutcomeUnknown);
    assert_eq!(server.requests().len(), 2);
}

#[tokio::test]
async fn transport_http_75_a_mutation_goes_to_its_own_address_with_its_own_headers() {
    let server = start().await;
    let transport = Setup::new(&server.url()).build();
    let mut place = order();
    place.path = "/orders/{id}/cancel";
    place.target = Some("/orders/A1b2/cancel");
    place
        .headers
        .insert("x-account", HeaderValue::from_static("7"));
    // A request cannot keep the connection open (TRANSPORT-HTTP-11).
    place
        .headers
        .insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));

    transport.mutate::<Out>(place).await.unwrap();

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].target, "/orders/A1b2/cancel");
    assert_eq!(requests[0].header("x-account"), Some("7"));
    assert_eq!(requests[0].header("connection"), Some("close"));
    // The protocol's own headers are still there.
    assert!(requests[0].header("authorization").is_some());
}

#[tokio::test]
async fn transport_http_76_a_mutation_goes_out_with_its_own_method_and_without_a_body() {
    let server = start().await;
    server.script([ok(), Reply::Close]);
    let transport = Setup::new(&server.url()).retry(3).build();
    let withdraw = || {
        let mut place = order();
        place.method = Method::DELETE;
        place.body = None;
        place
    };
    let (log, _guard) = capture_log();

    let accepted = transport.mutate_undecoded(withdraw()).await.unwrap();
    let cut = transport.mutate_undecoded(withdraw()).await.unwrap_err();

    // The second one failed after it was sent, and was not sent again.
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.method, "DELETE");
        assert_eq!(request.target, ORDER_PATH);
        assert!(request.body.is_empty());
        assert_eq!(request.header("connection"), Some("close"));
    }
    assert!(accepted.sent_at().is_some());
    assert_eq!(cut.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(!cut.order_definitely_not_placed());
    assert!(log.text().contains("DELETE"), "{}", log.text());
    assert!(!log.text().contains("POST"), "{}", log.text());
}

#[tokio::test]
async fn transport_http_44_a_mutation_that_cannot_connect_was_definitely_not_placed() {
    let transport = Setup::new(&closed_address().await).build();

    let error = transport.mutate::<Out>(order()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Transport);
    assert!(error.order_definitely_not_placed());
}

#[tokio::test]
async fn transport_http_44_a_mutation_without_a_token_or_a_turn_is_never_sent() {
    let server = start().await;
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
async fn transport_http_45_a_mutation_the_broker_rejected_was_definitely_not_placed() {
    let server = start().await;
    server.script([
        Reply::json(429, LIMITED),
        Reply::json(
            200,
            r#"{"status":"error","code":"NO-CASH","message":"not enough cash"}"#,
        ),
    ]);
    let transport = transport(&server);

    let limited = transport.mutate::<Out>(order()).await.unwrap_err();
    let rejected = transport.mutate::<Out>(order()).await.unwrap_err();

    assert_eq!(limited.kind(), ErrorKind::RateLimited);
    assert!(limited.order_definitely_not_placed());
    assert_eq!(rejected.kind(), ErrorKind::OrderRejected);
    assert_eq!(rejected.broker().unwrap().code(), "NO-CASH");
    assert_eq!(rejected.http_status(), Some(200));
    assert!(rejected.order_definitely_not_placed());
}

#[tokio::test]
async fn transport_http_46_a_mutation_without_a_judgeable_response_has_an_unknown_outcome() {
    let server = start().await;
    server.script([
        Reply::Stall,
        Reply::json(200, "<html>ok</html>"),
        Reply::json(200, ""),
        Reply::json(500, "<html>Internal Server Error</html>"),
        Reply::json(200, r#"{"status":7}"#),
        Reply::json(201, r#"{"status":"ok"}"#),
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
async fn transport_http_47_an_accepted_mutation_that_cannot_be_decoded_has_an_unknown_outcome() {
    let server = start().await;
    server.script([Reply::json(
        200,
        r#"{"order_number":"0000117","status":"ok"}"#,
    )]);

    let error = transport(&server).mutate::<Out>(order()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(!error.order_definitely_not_placed());
    assert!(!format!("{error} {error:?}").contains("0000117"));
}

#[tokio::test]
async fn transport_http_73_an_undecoded_response_gives_its_body_but_does_not_show_it() {
    let server = start().await;
    server.script([Reply::json(
        200,
        r#"{"status":"ok","output":{"n":"12345678-01"}}"#,
    )]);

    let raw = transport(&server).query_raw(quote()).await.unwrap();

    assert_eq!(
        raw.body(),
        br#"{"status":"ok","output":{"n":"12345678-01"}}"#
    );
    assert_eq!(raw.sent_at(), None);
    assert!(!format!("{raw:?}").contains("12345678"));
}

#[tokio::test]
async fn transport_http_74_a_mutation_can_be_sent_without_decoding_its_response() {
    let server = start().await;
    server.script([
        Reply::json(200, r#"{"anything":["at", "all"],"status":"ok"}"#),
        Reply::json(400, r#"{"status":"error","code":"E1","message":"no"}"#),
        Reply::Close,
    ]);
    let transport = transport(&server);
    let before = hoga_core::jiff::Timestamp::now();

    let accepted = transport.mutate_undecoded(order()).await.unwrap();
    let rejected = transport.mutate_undecoded(order()).await.unwrap_err();
    let cut = transport.mutate_undecoded(order()).await.unwrap_err();

    assert_eq!(
        accepted.body(),
        br#"{"anything":["at", "all"],"status":"ok"}"#
    );
    assert!(accepted.sent_at().unwrap() >= before);
    assert!(rejected.order_definitely_not_placed());
    assert_eq!(cut.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(cut.order_sent_at().is_some());
    // Each was sent once.
    assert_eq!(server.requests().len(), 3);
}

#[tokio::test]
async fn transport_http_58_an_unknown_outcome_carries_the_time_the_mutation_was_sent() {
    let server = start().await;
    server.script([
        Reply::Close,
        Reply::json(200, r#"{"order_number":"0000117","status":"ok"}"#),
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
async fn transport_http_58_an_accepted_mutation_carries_the_time_it_was_sent() {
    let server = start().await;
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
async fn transport_http_48_a_mutation_dropped_while_waiting_for_its_turn_is_never_sent() {
    let server = start().await;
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
async fn transport_http_49_a_mutation_dropped_after_sending_still_completes_and_is_recorded() {
    let (log, _guard) = capture_log();
    let server = start().await;
    server.script([ok().after(Duration::from_millis(200))]);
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
async fn transport_http_55_a_dropped_query_stops_its_exchange() {
    let server = start().await;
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
async fn transport_http_56_query_errors_say_nothing_about_orders() {
    let server = start().await;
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
async fn transport_http_50_queries_are_retried_on_rate_limit_and_transport_errors() {
    let server = start().await;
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
async fn transport_http_50_queries_are_not_retried_on_other_errors() {
    let server = start().await;
    server.script([
        Reply::json(
            200,
            r#"{"status":"error","code":"KEY","message":"the key is not valid"}"#,
        ),
        Reply::json(200, r#"{"status":"ok","output":"wrong shape"}"#),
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
async fn transport_http_53_the_last_error_is_returned_when_every_attempt_fails() {
    let (log, _guard) = capture_log();
    let server = start().await;
    server.script([
        Reply::json(502, "bad gateway"),
        Reply::json(502, "bad gateway"),
        Reply::json(429, LIMITED),
    ]);
    let transport = Setup::new(&server.url()).retry(3).build();

    let error = transport.query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert_eq!(error.broker().unwrap().code(), "LIMIT");
    assert_eq!(server.requests().len(), 3);
    let text = log.text();
    assert!(text.contains("still failed after retries"), "{text}");
    assert!(text.contains("attempts=3"), "{text}");
}

#[tokio::test]
async fn transport_http_53_no_retry_policy_sends_once() {
    let server = start().await;
    server.script([Reply::json(429, LIMITED)]);

    let error = transport(&server).query::<Out>(quote()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert_eq!(server.requests().len(), 1);
}

// ---- Logging ----

#[tokio::test]
async fn transport_http_60_each_request_is_recorded_with_its_outcome() {
    let (log, _guard) = capture_log();
    let server = start().await;
    server.script([ok(), Reply::json(429, LIMITED)]);
    let transport = transport(&server);

    transport.query::<Out>(quote()).await.unwrap();
    transport.mutate::<Out>(order()).await.unwrap_err();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let text = log.text();
    for expected in [
        QUOTE_PATH,
        ORDER_PATH,
        "api=\"quote\"",
        "api=\"order\"",
        "class=\"query\"",
        "class=\"mutation\"",
        "attempt=1",
        "http_status=200",
        "http_status=429",
        "code=\"LIMIT\"",
        "outcome=\"rejected\"",
        "elapsed_ms=",
    ] {
        assert!(text.contains(expected), "{expected} is missing: {text}");
    }
}

#[tokio::test]
async fn transport_http_61_headers_bodies_and_query_strings_are_never_recorded() {
    let (log, _guard) = capture_log();
    let server = start().await;
    server.script([
        Reply::json(200, r#"{"status":"ok","output":{"n":"12345678"}}"#),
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
    assert!(!text.contains("symbol_code"), "{text}");
    assert!(!text.contains("order_quantity"), "{text}");
}

#[tokio::test]
async fn transport_http_63_transport_errors_say_whether_they_timed_out_or_never_connected() {
    let server = start().await;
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
async fn transport_http_62_errors_carry_no_query_string_headers_or_body() {
    let server = start().await;
    server.script([
        Reply::Stall,
        Reply::Close,
        Reply::json(200, r#"{"status":"ok","output":{"n":"12345678"}}"#),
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
    let server = start().await;
    let transport = transport(&server);

    let query = transport.query::<Out>(quote());
    let mutation = transport.mutate::<Out>(order());

    assert_send(&transport);
    assert_send(&query);
    assert_send(&mutation);
}
