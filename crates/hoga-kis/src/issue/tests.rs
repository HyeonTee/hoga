//! Tests for token issuance requests. `kis_auth_N` in a name refers to `KIS-AUTH-N` in the
//! spec.
//!
//! Requests go to a fake server on loopback.

use hoga_core::{MemoryTokenStore, RateLimiter, RetryPolicy, TokenStore};
use jiff::Timestamp;
use serde::Deserialize;

use super::*;
use crate::http::test_server::{FakeServer, Reply};
use crate::http::{BaseUrl, Query, Request, Transport};
use crate::test_log::capture_log;
use hoga_transport::tokens::{Sources, Tokens};

const APP_KEY: &str = "PSabcdefghijklmnopqrstuvwxyz01234567";
const APP_SECRET: &str = "app-secret-that-must-never-be-logged";
const TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzUxMiJ9.token-body.signature";

/// The shape of a measured issuance response.
const ISSUED: &str = r#"{"access_token":"eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzUxMiJ9.token-body.signature","access_token_token_expired":"2026-12-18 14:35:11","token_type":"Bearer","expires_in":86400}"#;

const BAD_SECRET: &str =
    r#"{"error_description":"유효하지 않은 AppSecret입니다.","error_code":"EGW00105"}"#;

/// A clock stopped at 2026-12-17 14:35:06 KST, when the response above was measured.
struct FixedClock;

impl Clock for FixedClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_second(1_797_485_706).unwrap()
    }
}

fn config(server: &FakeServer) -> HttpConfig {
    let mut config = HttpConfig::new(BaseUrl::parse(&server.url()).unwrap());
    config.retry = RetryPolicy::none();
    config
}

fn keys() -> Keys {
    crate::Credentials::paper(APP_KEY, APP_SECRET)
        .unwrap()
        .into_keys()
}

fn issuer_with(config: &HttpConfig) -> HttpIssuer {
    HttpIssuer::new(config, keys(), Arc::new(FixedClock)).unwrap()
}

fn issuer(server: &FakeServer) -> HttpIssuer {
    issuer_with(&config(server))
}

fn assert_no_secrets(text: &str) {
    for secret in [APP_KEY, APP_SECRET, TOKEN, "eyJ0"] {
        assert!(!text.contains(secret), "{secret} was exposed: {text}");
    }
}

#[tokio::test]
async fn kis_auth_10_the_issue_request_has_the_documented_shape() {
    let server = FakeServer::start().await;
    server.script([Reply::json(200, ISSUED)]);

    issuer(&server).issue().await.unwrap();

    let requests = server.requests();
    let [request] = requests.as_slice() else {
        panic!("expected exactly one request, got {}", requests.len());
    };
    assert_eq!(request.method, "POST");
    assert_eq!(request.target, "/oauth2/tokenP");
    assert_eq!(
        request.header("content-type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(request.header("authorization"), None);
    let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "grant_type": "client_credentials",
            "appkey": APP_KEY,
            "appsecret": APP_SECRET,
        })
    );
}

#[tokio::test]
async fn kis_auth_11_the_token_and_its_expiry_come_from_the_response() {
    let server = FakeServer::start().await;
    server.script([Reply::json(200, ISSUED)]);

    let token = issuer(&server).issue().await.unwrap();

    assert_eq!(token.expose_token(), TOKEN);
    // 2026-12-18 14:35:11 KST.
    assert_eq!(token.expires_at().as_second(), 1_797_572_111);
}

#[tokio::test]
async fn kis_auth_13_an_expiry_in_the_past_is_a_decode_error() {
    let server = FakeServer::start().await;
    server.script([Reply::json(
        200,
        &ISSUED.replace("2026-12-18 14:35:11", "2026-12-17 14:35:06"),
    )]);

    let error = issuer(&server).issue().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert_no_secrets(&format!("{error} {error:?}"));
}

#[tokio::test]
async fn kis_auth_14_a_dropped_connection_is_not_followed_by_a_second_request() {
    let server = FakeServer::start().await;
    server.script([Reply::Close]);

    let error = issuer(&server).issue().await.unwrap_err();
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(error.kind(), ErrorKind::Transport);
    assert_eq!(server.requests().len(), 1);
    assert_eq!(server.connections(), 1);
}

#[tokio::test]
async fn kis_auth_14_a_timeout_is_not_followed_by_a_second_request() {
    let server = FakeServer::start().await;
    server.script([Reply::Stall]);
    let mut config = config(&server);
    config.request_timeout = Duration::from_millis(80);
    // The retry settings for queries do not apply to issuance requests.
    config.retry = RetryPolicy::default();

    let error = issuer_with(&config).issue().await.unwrap_err();
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(error.kind(), ErrorKind::Transport);
    assert!(error.is_timeout());
    assert!(error.to_string().contains("timed out"), "{error}");
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn kis_auth_14_every_issue_request_uses_a_fresh_connection() {
    let server = FakeServer::start().await;
    server.script([Reply::json(200, ISSUED), Reply::json(200, ISSUED)]);
    let issuer = issuer(&server);

    issuer.issue().await.unwrap();
    issuer.issue().await.unwrap();

    let connections: Vec<_> = server
        .requests()
        .iter()
        .map(|request| request.connection)
        .collect();
    assert_eq!(connections, [0, 1]);
}

#[tokio::test]
async fn issue_rejections_keep_the_broker_code_and_message() {
    let server = FakeServer::start().await;
    server.script([Reply::json(403, BAD_SECRET)]);

    let error = issuer(&server).issue().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Auth);
    let broker = error.broker().unwrap();
    assert_eq!(broker.code(), "EGW00105");
    assert_eq!(broker.message(), "유효하지 않은 AppSecret입니다.");
    assert_eq!(broker.http_status(), Some(403));
}

#[test]
fn issue_errors_are_classified_by_the_common_table() {
    let cases = [
        ("EGW00103", "유효하지 않은 AppKey입니다.", ErrorKind::Auth),
        ("EGW00104", "AppSecret은 필수입니다.", ErrorKind::Auth),
        (
            "EGW00105",
            "유효하지 않은 AppSecret입니다.",
            ErrorKind::Auth,
        ),
        (
            "EGW00101",
            "유효하지 않은 요청입니다.",
            ErrorKind::InvalidRequest,
        ),
        (
            "EGW00133",
            "접근토큰 발급 잠시 후 다시 시도하세요(1분당 1회)",
            ErrorKind::RateLimited,
        ),
        ("EGW99999", "an error never seen before", ErrorKind::Other),
    ];

    for (code, description, kind) in cases {
        let body = format!(r#"{{"error_description":"{description}","error_code":"{code}"}}"#);

        let error = rejection(403, body.as_bytes());

        assert_eq!(error.kind(), kind, "{code}");
        let broker = error.broker().unwrap();
        assert_eq!(broker.code(), code);
        assert_eq!(broker.message(), description);
        assert_eq!(broker.http_status(), Some(403));
    }
}

#[test]
fn kis_auth_26_an_issue_limit_error_says_once_a_minute() {
    let limited = rejection(
        403,
        r#"{"error_description":"접근토큰 발급 잠시 후 다시 시도하세요(1분당 1회)","error_code":"EGW00133"}"#
            .as_bytes(),
    );

    assert_eq!(limited.kind(), ErrorKind::RateLimited);
    assert_eq!(limited.broker().unwrap().code(), "EGW00133");
    assert!(limited.to_string().contains("once per minute"), "{limited}");
}

#[test]
fn issue_errors_that_cannot_be_judged_are_classified_by_status() {
    for (body, kind) in [
        (&b""[..], ErrorKind::Transport),
        (b"<html>Bad Gateway</html>", ErrorKind::Transport),
        (b"{}", ErrorKind::Transport),
        (br#"{"error_description":"no code"}"#, ErrorKind::Transport),
        (
            br#"{"rt_cd":"1","msg_cd":"EGW00201"}"#,
            ErrorKind::RateLimited,
        ),
    ] {
        let error = rejection(502, body);

        assert_eq!(error.kind(), kind);
        assert_eq!(error.http_status(), Some(502));
    }
}

#[tokio::test]
async fn an_issue_response_that_is_too_large_is_a_decode_error() {
    let server = FakeServer::start().await;
    let huge = format!(r#"{{"access_token":"{}"}}"#, "x".repeat(MAX_BODY_BYTES));
    server.script([Reply::json(200, &huge)]);

    let error = issuer(&server).issue().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("too large"), "{error}");
}

#[tokio::test]
async fn kis_auth_5_errors_and_logs_of_issuing_show_no_secrets() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(200, ISSUED),
        Reply::json(403, BAD_SECRET),
        Reply::json(200, r#"{"access_token":"eyJ0-broken"#),
        Reply::Close,
    ]);
    let issuer = issuer(&server);
    let (log, _guard) = capture_log();
    let mut shown = String::new();

    let token = issuer.issue().await.unwrap();
    shown.push_str(&format!("{token:?}"));
    for _ in 0..3 {
        let error = issuer.issue().await.unwrap_err();
        shown.push_str(&format!("{error} {error:?}"));
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            shown.push_str(&format!("{cause} {cause:?}"));
            source = cause.source();
        }
    }

    assert_no_secrets(&shown);
    let text = log.text();
    assert!(text.contains("token issued"), "{text}");
    assert!(text.contains("EGW00105"), "{text}");
    assert_no_secrets(&text);
}

#[derive(Debug, Deserialize)]
struct Out {
    output: Output,
}

#[derive(Debug, Deserialize)]
struct Output {
    n: u32,
}

#[tokio::test]
async fn kis_auth_25_a_request_carries_the_token_that_was_issued_for_it() {
    let server = FakeServer::start().await;
    server.script([Reply::json(200, ISSUED), Reply::ok(), Reply::ok()]);
    let config = config(&server);
    let limiter = Arc::new(RateLimiter::unlimited());
    let clock: Arc<dyn Clock> = Arc::new(FixedClock);
    let store = Arc::new(MemoryTokenStore::new());
    let key = keys().token_key().unwrap();
    let tokens = Tokens::isolated(Sources {
        key: key.clone(),
        store: Arc::clone(&store) as Arc<dyn TokenStore>,
        issuer: Arc::new(HttpIssuer::new(&config, keys(), Arc::clone(&clock)).unwrap()),
        limiter: limiter.clone(),
        issue_api: crate::issue::ISSUE_API,
        clock,
        refresh_margin: hoga_transport::tokens::DEFAULT_REFRESH_MARGIN,
    });
    let transport = Transport::new(&config, keys(), Arc::new(tokens), limiter).unwrap();
    let quote = || Request::<Query>::get("/uapi/quote", "FHKST01010100");

    let first = transport.query::<Out>(quote()).await.unwrap();
    transport.query::<Out>(quote()).await.unwrap();

    assert_eq!(first.value.output.n, 1);
    let requests = server.requests();
    let targets: Vec<_> = requests
        .iter()
        .map(|request| request.target.as_str())
        .collect();
    // There was only one issuance, and both queries went out with that token.
    assert_eq!(targets, ["/oauth2/tokenP", "/uapi/quote", "/uapi/quote"]);
    for request in requests.iter().skip(1) {
        assert_eq!(
            request.header("authorization"),
            Some(format!("Bearer {TOKEN}").as_str())
        );
    }
    let saved = store.load(&key).await.unwrap().unwrap();
    assert_eq!(saved.expose_token(), TOKEN);
}
