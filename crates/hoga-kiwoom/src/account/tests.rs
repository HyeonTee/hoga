//! Tests for the account query. `kiwoom_account_N` in a test name refers to `KIWOOM-ACCOUNT-N`
//! in the spec.

use hoga_core::{ErrorKind, LiveReadOnly, LiveTrading, Mode, Paper, RateLimiter};

use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Reply};
use crate::test_log::capture_log;
use crate::{Kiwoom, RetryPolicy};

/// A made-up account number in the measured shape: ten digits.
const ACCOUNT: &str = "8123456711";

fn found(account: &str) -> Reply {
    Reply::json(
        200,
        &format!(
            r#"{{"acctNo":"{account}","return_code":0,"return_msg":"정상적으로 처리되었습니다"}}"#
        ),
    )
}

/// A client that already holds a token. The rate limit is turned off.
async fn client(server: &FakeServer, replies: impl IntoIterator<Item = Reply>) -> Kiwoom<Paper> {
    server.script(std::iter::once(issued()).chain(replies));
    paper(server)
        .rate_limiter(RateLimiter::unlimited())
        .retry(RetryPolicy::none())
        .token_in_memory()
        .build()
        .await
        .unwrap()
}

#[test]
fn kiwoom_account_1_every_mode_can_ask_for_the_account() {
    fn assert_send<T: Send>(_: &T) {}
    fn check<M: Mode>(kiwoom: &Kiwoom<M>) {
        assert_send(&kiwoom.account());
    }

    // Compiling is passing. All three modes have the method, and its future is `Send`.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kiwoom_account_2_the_request_is_a_query_with_an_empty_body() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [found(ACCOUNT)]).await;

    kiwoom.account().await.unwrap();

    let requests = server.requests();
    let request = requests
        .iter()
        .find(|request| request.target != "/oauth2/token")
        .unwrap();
    assert_eq!(request.method, "POST");
    assert_eq!(request.target, "/api/dostk/acnt");
    assert_eq!(request.header("api-id"), Some("ka00001"));
    assert_eq!(request.body, b"{}");
}

#[tokio::test]
async fn kiwoom_account_3_the_account_number_comes_from_the_response() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [found(ACCOUNT)]).await;

    let account = kiwoom.account().await.unwrap();

    assert_eq!(account.expose(), ACCOUNT);
}

#[tokio::test]
async fn kiwoom_account_4_a_response_without_an_account_number_is_a_decode_error() {
    let bodies = [
        r#"{"return_code":0}"#.to_owned(),
        r#"{"acctNo":"","return_code":0}"#.to_owned(),
        r#"{"acctNo":null,"return_code":0}"#.to_owned(),
        r#"{"acctNo":8123456711,"return_code":0}"#.to_owned(),
        r#"{"acctNo":["8123456711"],"return_code":0}"#.to_owned(),
        r#"{"acctNo":"81234567AB","return_code":0}"#.to_owned(),
    ];
    let server = FakeServer::start().await;
    let kiwoom = client(&server, bodies.iter().map(|body| Reply::json(200, body))).await;

    for body in &bodies {
        let error = kiwoom.account().await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{body}");
        assert!(error.to_string().contains("acctNo"), "{error}");
    }
}

#[tokio::test]
async fn kiwoom_account_5_the_account_number_stays_out_of_errors_logs_and_debug_output() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [
            found(ACCOUNT),
            // Too long to be an account number, and it contains one.
            found(&format!("{ACCOUNT}{ACCOUNT}{ACCOUNT}")),
            Reply::json(200, &format!(r#"{{"acctNo":"{ACCOUNT}","return_code":0"#)),
        ],
    )
    .await;

    let account = kiwoom.account().await.unwrap();
    let malformed = kiwoom.account().await.unwrap_err();
    let cut_off = kiwoom.account().await.unwrap_err();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let shown = format!("{account:?} {malformed} {malformed:?} {cut_off} {cut_off:?}");
    assert!(!shown.contains(ACCOUNT), "{shown}");
    assert!(!shown.contains(&ACCOUNT[..8]), "{shown}");
    let text = log.text();
    assert!(text.contains("/api/dostk/acnt"), "{text}");
    assert!(!text.contains(&ACCOUNT[..8]), "{text}");
}

#[tokio::test]
async fn kiwoom_account_6_broker_errors_keep_their_classification() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [Reply::json(
            200,
            r#"{"return_msg":"인증에 실패했습니다[8001:App Key와 Secret Key 검증에 실패했습니다]","return_code":3}"#,
        )],
    )
    .await;

    let error = kiwoom.account().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Auth);
    assert_eq!(error.broker().unwrap().code(), "8001");
}
