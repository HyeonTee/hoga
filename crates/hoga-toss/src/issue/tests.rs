//! Tests for token issuance requests. `toss_auth_N` in a name refers to `TOSS-AUTH-N` in the
//! spec.
//!
//! Requests go to a fake server on loopback.

use hoga_core::{ErrorKind, RetryPolicy};
use jiff::Timestamp;

use super::*;
use crate::http::BaseUrl;
use crate::http::test_server::{FakeServer, Reply};
use crate::test_log::capture_log;

const CLIENT_ID: &str = "tsck_live_abcdefghijklmnopqrstuvwxyz0123";
const CLIENT_SECRET: &str = "client+secret/that=must&never-be-logged";
const TOKEN: &str = "tsat_live_token-body-that-must-never-be-logged";

/// The documented shape of an issuance response.
const ISSUED: &str = r#"{"access_token":"tsat_live_token-body-that-must-never-be-logged","token_type":"Bearer","expires_in":86400}"#;

const BAD_SECRET: &str =
    r#"{"error":"invalid_client","error_description":"클라이언트 인증에 실패했습니다"}"#;

const NOW: i64 = 1_798_600_000;

/// A clock stopped at one moment.
struct FixedClock;

impl Clock for FixedClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_second(NOW).unwrap()
    }
}

fn config(server: &FakeServer) -> HttpConfig {
    let mut config = HttpConfig::new(BaseUrl::parse(&server.url()).unwrap());
    config.retry = RetryPolicy::none();
    config
}

fn keys() -> Keys {
    crate::Credentials::live(CLIENT_ID, CLIENT_SECRET)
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
    for secret in [CLIENT_ID, CLIENT_SECRET, TOKEN, "tsat_live", "tsck_live"] {
        assert!(!text.contains(secret), "{secret} was exposed: {text}");
    }
}

#[tokio::test]
async fn toss_auth_10_the_issue_request_has_the_documented_shape() {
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
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(request.header("authorization"), None);
    assert_eq!(request.header("x-tossinvest-account"), None);
    // Each value is percent-encoded.
    assert_eq!(
        String::from_utf8(request.body.clone()).unwrap(),
        "grant_type=client_credentials\
         &client_id=tsck_live_abcdefghijklmnopqrstuvwxyz0123\
         &client_secret=client%2Bsecret%2Fthat%3Dmust%26never-be-logged"
    );
}

#[tokio::test]
async fn toss_auth_12_the_expiry_counts_from_the_time_of_sending() {
    let server = FakeServer::start().await;
    server.script([Reply::json(200, ISSUED)]);

    let token = issuer(&server).issue().await.unwrap();

    assert_eq!(token.expose_token(), TOKEN);
    assert_eq!(token.expires_at().as_second(), NOW + 86_400);
}

#[tokio::test]
async fn toss_auth_13_a_success_that_cannot_be_read_is_a_decode_error() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(200, r#"{"token_type":"Bearer","expires_in":86400}"#),
        Reply::json(200, &ISSUED.replace("86400", "0")),
        Reply::json(200, "<html>ok</html>"),
        // An OAuth error under 200 has no token either.
        Reply::json(200, BAD_SECRET),
    ]);
    let issuer = issuer(&server);

    for _ in 0..4 {
        let error = issuer.issue().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Decode);
        assert_no_secrets(&format!("{error} {error:?}"));
    }
}

#[tokio::test]
async fn toss_auth_14_a_dropped_connection_is_not_followed_by_a_second_request() {
    let server = FakeServer::start().await;
    server.script([Reply::Close]);

    let error = issuer(&server).issue().await.unwrap_err();
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(error.kind(), ErrorKind::Transport);
    assert_eq!(server.requests().len(), 1);
    assert_eq!(server.connections(), 1);
}

#[tokio::test]
async fn toss_auth_14_a_timeout_is_not_followed_by_a_second_request() {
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
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn toss_auth_14_every_issue_request_uses_a_fresh_connection() {
    let server = FakeServer::start().await;
    server.script([Reply::json(200, ISSUED), Reply::json(200, ISSUED)]);
    let issuer = issuer(&server);

    issuer.issue().await.unwrap();
    issuer.issue().await.unwrap();

    let requests = server.requests();
    let connections: Vec<_> = requests.iter().map(|request| request.connection).collect();
    assert_eq!(connections, [0, 1]);
    assert_eq!(
        requests.first().unwrap().header("connection"),
        Some("close")
    );
}

#[tokio::test]
async fn toss_auth_64_a_refusal_keeps_the_oauth_code_and_description() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(401, BAD_SECRET),
        Reply::json(
            403,
            r#"{"error":"access_denied","error_description":"허용되지 않은 IP입니다"}"#,
        ),
        Reply::json(429, ""),
        Reply::json(502, "<html>Bad Gateway</html>"),
    ]);
    let issuer = issuer(&server);

    let bad_secret = issuer.issue().await.unwrap_err();
    assert_eq!(bad_secret.kind(), ErrorKind::Auth);
    let broker = bad_secret.broker().unwrap();
    assert_eq!(broker.code(), "invalid_client");
    assert_eq!(broker.message(), "클라이언트 인증에 실패했습니다");
    assert_eq!(broker.http_status(), Some(401));

    let denied = issuer.issue().await.unwrap_err();
    assert_eq!(denied.kind(), ErrorKind::Auth);
    assert_eq!(denied.broker().unwrap().code(), "access_denied");

    assert_eq!(
        issuer.issue().await.unwrap_err().kind(),
        ErrorKind::RateLimited
    );
    assert_eq!(
        issuer.issue().await.unwrap_err().kind(),
        ErrorKind::Transport
    );
}

#[tokio::test]
async fn an_issue_response_that_is_too_large_is_a_decode_error() {
    let server = FakeServer::start().await;
    let huge = format!(
        r#"{{"access_token":"{}","expires_in":86400}}"#,
        "x".repeat(MAX_BODY_BYTES)
    );
    server.script([Reply::json(200, &huge)]);

    let error = issuer(&server).issue().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("too large"), "{error}");
}

#[tokio::test]
async fn toss_auth_5_errors_and_logs_of_issuing_show_no_secrets() {
    let server = FakeServer::start().await;
    server.script([
        Reply::json(200, ISSUED),
        Reply::json(401, BAD_SECRET),
        Reply::json(200, r#"{"access_token":"tsat_live_broken"#),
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
    assert!(text.contains("invalid_client"), "{text}");
    assert_no_secrets(&text);
}
