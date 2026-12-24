//! Tests for token issuance requests. `kiwoom_auth_N` in a name refers to `KIWOOM-AUTH-N` in the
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
const ISSUED: &str = r#"{"expires_dt":"20261218143511","return_msg":"정상적으로 처리되었습니다","token_type":"Bearer","return_code":0,"token":"eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzUxMiJ9.token-body.signature"}"#;

const BAD_SECRET: &str = r#"{"return_msg":"인증에 실패했습니다[8001:App Key와 Secret Key 검증에 실패했습니다]","return_code":3}"#;

const LIMITED: &str = r#"{"return_msg":"허용된 요청 개수를 초과하였습니다[1700:허용된 API 요청 개수를 초과하였습니다. 유량=au10001, API ID={1}]","return_code":"5"}"#;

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
async fn kiwoom_auth_10_the_issue_request_has_the_documented_shape() {
    let server = FakeServer::start().await;
    server.script([Reply::json(200, ISSUED)]);

    issuer(&server).issue().await.unwrap();

    let requests = server.requests();
    let [request] = requests.as_slice() else {
        panic!("expected exactly one request, got {}", requests.len());
    };
    assert_eq!(request.method, "POST");
    assert_eq!(request.target, "/oauth2/token");
    assert_eq!(
        request.header("content-type"),
        Some("application/json;charset=UTF-8")
    );
    assert_eq!(request.header("authorization"), None);
    assert_eq!(request.header("api-id"), None);
    let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "grant_type": "client_credentials",
            "appkey": APP_KEY,
            "secretkey": APP_SECRET,
        })
    );
}

#[tokio::test]
async fn kiwoom_auth_11_the_token_and_its_expiry_come_from_the_response() {
    let server = FakeServer::start().await;
    server.script([Reply::json(200, ISSUED)]);

    let token = issuer(&server).issue().await.unwrap();

    assert_eq!(token.expose_token(), TOKEN);
    // 2026-12-18 14:35:11 KST.
    assert_eq!(token.expires_at().as_second(), 1_797_572_111);
}

#[tokio::test]
async fn kiwoom_auth_13_an_expiry_in_the_past_is_a_decode_error() {
    let server = FakeServer::start().await;
    server.script([Reply::json(
        200,
        &ISSUED.replace("20261218143511", "20261217143506"),
    )]);

    let error = issuer(&server).issue().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert_no_secrets(&format!("{error} {error:?}"));
}

#[tokio::test]
async fn kiwoom_auth_14_a_dropped_connection_is_not_followed_by_a_second_request() {
    let server = FakeServer::start().await;
    server.script([Reply::Close]);

    let error = issuer(&server).issue().await.unwrap_err();
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(error.kind(), ErrorKind::Transport);
    assert_eq!(server.requests().len(), 1);
    assert_eq!(server.connections(), 1);
}

#[tokio::test]
async fn kiwoom_auth_14_a_timeout_is_not_followed_by_a_second_request() {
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
async fn kiwoom_auth_14_every_issue_request_uses_a_fresh_connection() {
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
async fn kiwoom_auth_63_a_refusal_with_http_200_is_an_error_with_the_broker_code() {
    let server = FakeServer::start().await;
    server.script([Reply::json(200, BAD_SECRET), Reply::json(429, LIMITED)]);
    let issuer = issuer(&server);

    let bad_secret = issuer.issue().await.unwrap_err();
    let limited = issuer.issue().await.unwrap_err();

    assert_eq!(bad_secret.kind(), ErrorKind::Auth);
    let broker = bad_secret.broker().unwrap();
    assert_eq!(broker.code(), "8001");
    assert_eq!(
        broker.message(),
        "인증에 실패했습니다[8001:App Key와 Secret Key 검증에 실패했습니다]"
    );
    assert_eq!(broker.http_status(), Some(200));
    assert_eq!(limited.kind(), ErrorKind::RateLimited);
    assert_eq!(limited.broker().unwrap().code(), "1700");
    assert_eq!(limited.broker().unwrap().http_status(), Some(429));
}

#[tokio::test]
async fn kiwoom_auth_63_issue_responses_that_cannot_be_judged_are_classified_by_status() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(502, "<html>Bad Gateway</html>"),
        Reply::json(429, ""),
        Reply::json(200, "<html>ok</html>"),
        Reply::json(200, "{}"),
    ]);
    let issuer = issuer(&server);
    let mut kinds = Vec::new();

    for _ in 0..4 {
        kinds.push(issuer.issue().await.unwrap_err().kind());
    }

    assert_eq!(
        kinds,
        [
            ErrorKind::Transport,
            ErrorKind::RateLimited,
            ErrorKind::Decode,
            ErrorKind::Decode
        ]
    );
}

#[tokio::test]
async fn an_issue_response_that_is_too_large_is_a_decode_error() {
    let server = FakeServer::start().await;
    let huge = format!(
        r#"{{"return_code":0,"token":"{}"}}"#,
        "x".repeat(MAX_BODY_BYTES)
    );
    server.script([Reply::json(200, &huge)]);

    let error = issuer(&server).issue().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("too large"), "{error}");
}

#[tokio::test]
async fn kiwoom_auth_5_errors_and_logs_of_issuing_show_no_secrets() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(200, ISSUED),
        Reply::json(200, BAD_SECRET),
        Reply::json(200, r#"{"return_code":0,"token":"eyJ0-broken"#),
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
    assert!(text.contains("8001"), "{text}");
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
async fn kiwoom_auth_25_a_request_carries_the_token_that_was_issued_for_it() {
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
        issue_api: crate::issue::ISSUE_API_ID,
        clock,
        refresh_margin: hoga_transport::tokens::DEFAULT_REFRESH_MARGIN,
    });
    let transport = Transport::new(&config, Arc::new(tokens), limiter).unwrap();
    let quote = || {
        Request::<Query>::query("/api/dostk/stkinfo", "ka10001", &serde_json::json!({})).unwrap()
    };

    let first = transport.query::<Out>(quote()).await.unwrap();
    transport.query::<Out>(quote()).await.unwrap();

    assert_eq!(first.value.output.n, 1);
    let requests = server.requests();
    let targets: Vec<_> = requests
        .iter()
        .map(|request| request.target.as_str())
        .collect();
    // There was only one issuance, and both queries went out with that token.
    assert_eq!(
        targets,
        ["/oauth2/token", "/api/dostk/stkinfo", "/api/dostk/stkinfo"]
    );
    for request in requests.iter().skip(1) {
        assert_eq!(
            request.header("authorization"),
            Some(format!("Bearer {TOKEN}").as_str())
        );
    }
    let saved = store.load(&key).await.unwrap().unwrap();
    assert_eq!(saved.expose_token(), TOKEN);
}
