//! Tests for accounts. `toss_account_N` in a name refers to `TOSS-ACCOUNT-N` in the spec.
//!
//! The account numbers are made up.

use hoga_core::RateLimiter;

use super::*;
use crate::client::tests::{issued, trader, viewer};
use crate::http::test_server::{FakeServer, Reply, ok};
use crate::test_log::capture_log;

const NUMBER: &str = "98765432101";
const SEQ: i64 = 7_654_321;

const LIST: &str = r#"{"result":[
    {"accountNo":"98765432101","accountSeq":7654321,"accountType":"BROKERAGE"},
    {"accountNo":"987-654-32102","accountSeq":2,"accountType":"PENSION_SAVINGS","added":"later"}
]}"#;

const NOT_FOUND: &str =
    r#"{"error":{"requestId":"r","code":"account-not-found","message":"계좌를 찾을 수 없습니다"}}"#;

fn seq() -> AccountSeq {
    AccountSeq::new(SEQ).unwrap()
}

fn holdings() -> Request<Query> {
    Request::get(Path::fixed("/api/v1/holdings"), ApiGroup::Asset, Vec::new())
}

fn assert_no_account(text: &str) {
    for secret in [NUMBER, "9876543", "7654321", "987-654"] {
        assert!(!text.contains(secret), "{secret} was exposed: {text}");
    }
}

async fn list(body: &str) -> Result<Vec<AccountEntry>> {
    let server = FakeServer::start().await;
    server.script([issued(), Reply::json(200, body)]);
    let toss = viewer(&server).token_in_memory().build().await.unwrap();
    toss.accounts().await
}

// ---- Listing ----

#[tokio::test]
async fn toss_account_1_accounts_is_available_in_both_modes() {
    fn assert_send<T: Send>(_: &T) {}
    let server = FakeServer::start().await;
    server.script([
        issued(),
        issued(),
        Reply::json(200, LIST),
        Reply::json(200, LIST),
    ]);
    let viewer = viewer(&server).token_in_memory().build().await.unwrap();
    let trader = trader(&server).token_in_memory().build().await.unwrap();

    let future = viewer.accounts();
    assert_send(&future);
    assert_eq!(future.await.unwrap().len(), 2);
    assert_eq!(trader.accounts().await.unwrap().len(), 2);
}

#[tokio::test]
async fn toss_account_2_the_list_is_a_query_without_the_account_header() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    server.script([issued(), Reply::json(200, LIST)]);
    let toss = viewer(&server).token_in_memory().build().await.unwrap();

    toss.accounts().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let requests = server.requests();
    let request = requests.last().unwrap();
    assert_eq!(request.method, "GET");
    assert_eq!(request.target, "/api/v1/accounts");
    assert_eq!(request.header("x-tossinvest-account"), None);
    let text = log.text();
    assert!(text.contains("group=\"ACCOUNT\""), "{text}");
    assert!(text.contains("class=\"query\""), "{text}");
}

#[tokio::test]
async fn toss_account_3_each_element_becomes_an_entry_in_order() {
    let accounts = list(LIST).await.unwrap();

    let [first, second] = accounts.as_slice() else {
        panic!("expected two accounts, got {}", accounts.len());
    };
    assert_eq!(first.seq.get(), SEQ);
    assert_eq!(first.number.expose(), NUMBER);
    assert_eq!(first.kind, AccountKind::Brokerage);
    assert_eq!(second.seq.get(), 2);
    assert_eq!(second.number.expose(), "98765432102");

    // No account is an empty list, not an error.
    assert!(list(r#"{"result":[]}"#).await.unwrap().is_empty());
}

#[tokio::test]
async fn toss_account_4_an_unknown_kind_is_kept_as_the_broker_named_it() {
    let accounts = list(LIST).await.unwrap();

    assert_eq!(
        accounts.last().unwrap().kind,
        AccountKind::Other("PENSION_SAVINGS".to_owned())
    );
}

#[tokio::test]
async fn toss_account_5_a_list_that_cannot_be_read_is_a_decode_error_naming_the_field() {
    let cases = [
        (r#"{"result":{"accountNo":"98765432101"}}"#, None),
        (r#"{"result":null}"#, None),
        (
            r#"{"result":[{"accountNo":"98765432101","accountType":"BROKERAGE"}]}"#,
            Some("accountSeq"),
        ),
        (
            r#"{"result":[{"accountNo":"98765432101","accountSeq":0,"accountType":"BROKERAGE"}]}"#,
            Some("accountSeq"),
        ),
        (
            r#"{"result":[{"accountNo":"98765432101","accountSeq":"7654321","accountType":"BROKERAGE"}]}"#,
            Some("accountSeq"),
        ),
        (
            r#"{"result":[{"accountSeq":7654321,"accountType":"BROKERAGE"}]}"#,
            Some("accountNo"),
        ),
        (
            r#"{"result":[{"accountNo":"9876543","accountSeq":7654321,"accountType":"BROKERAGE"}]}"#,
            Some("accountNo"),
        ),
        (
            r#"{"result":[{"accountNo":98765432101,"accountSeq":7654321,"accountType":"BROKERAGE"}]}"#,
            Some("accountNo"),
        ),
        (
            r#"{"result":[{"accountNo":"98765432101","accountSeq":7654321}]}"#,
            Some("accountType"),
        ),
    ];

    for (body, field) in cases {
        let error = list(body).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{body}");
        let shown = format!("{error} {error:?}");
        if let Some(field) = field {
            assert!(shown.contains(field), "{field} is not named: {shown}");
        }
        assert_no_account(&shown);
    }
}

#[tokio::test]
async fn toss_account_6_numbers_and_sequences_stay_out_of_logs_errors_and_debug_output() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    server.script([
        issued(),
        Reply::json(200, LIST),
        Reply::json(404, NOT_FOUND),
    ]);
    let toss = viewer(&server)
        .rate_limiter(RateLimiter::unlimited())
        .token_in_memory()
        .build()
        .await
        .unwrap();

    let accounts = toss.accounts().await.unwrap();
    let account = toss.account(accounts.first().unwrap().seq);
    let error = account.query(holdings()).await.unwrap_err();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let shown = format!(
        "{accounts:?} {account:?} {:?} {error} {error:?}",
        account.seq()
    );
    assert!(shown.contains("AccountSeq(****)"), "{shown}");
    // The number shows its last four digits only, as everywhere in hoga.
    assert!(shown.contains("****2101"), "{shown}");
    assert_no_account(&shown);
    let text = log.text();
    assert!(text.contains("toss_http"), "{text}");
    assert_no_account(&text);
}

// ---- The handle ----

#[test]
fn toss_account_7_a_sequence_must_be_positive() {
    for bad in [0, -1, i64::MIN] {
        let error = AccountSeq::new(bad).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    }
    assert_eq!(AccountSeq::new(1).unwrap().get(), 1);
    assert_eq!(AccountSeq::new(i64::MAX).unwrap().get(), i64::MAX);
}

#[tokio::test]
async fn toss_account_8_a_handle_costs_no_request_and_a_wrong_one_shows_at_the_first_call() {
    let server = FakeServer::start().await;
    server.script([issued(), Reply::json(404, NOT_FOUND)]);
    let toss = viewer(&server).token_in_memory().build().await.unwrap();

    let account = toss.account(seq());
    assert_eq!(server.requests().len(), 1, "only the token was asked for");

    let error = account.query(holdings()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(error.broker().unwrap().code(), "account-not-found");
}

#[tokio::test]
async fn toss_account_9_the_handle_keeps_the_client_alive() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let toss = viewer(&server).token_in_memory().build().await.unwrap();

    let account = toss.account(seq());
    drop(toss);

    // The token and the connections are still there: no second issuance.
    account.query(holdings()).await.unwrap();
    let targets: Vec<_> = server
        .requests()
        .iter()
        .map(|request| request.target.clone())
        .collect();
    assert_eq!(targets, ["/oauth2/token", "/api/v1/holdings"]);
}

#[tokio::test]
async fn toss_account_10_every_request_of_a_handle_names_its_account() {
    let server = FakeServer::start().await;
    server.script([issued(), ok(), ok(), ok()]);
    let toss = trader(&server)
        .rate_limiter(RateLimiter::unlimited())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let account = toss.account(seq());
    let other = toss.account(AccountSeq::new(2).unwrap());
    let order = Request::post(
        Path::fixed("/api/v1/orders"),
        ApiGroup::Order,
        &serde_json::json!({"symbol": "005930"}),
    )
    .unwrap();

    account.query(holdings()).await.unwrap();
    account.mutate(order).await.unwrap();
    other.query(holdings()).await.unwrap();

    let sent: Vec<_> = server
        .requests()
        .iter()
        .skip(1)
        .map(|request| request.header("x-tossinvest-account").map(str::to_owned))
        .collect();
    assert_eq!(
        sent,
        [
            Some("7654321".to_owned()),
            Some("7654321".to_owned()),
            Some("2".to_owned())
        ]
    );
}

#[tokio::test]
async fn toss_account_11_read_only_is_the_same_account_without_orders() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let toss = trader(&server).token_in_memory().build().await.unwrap();
    let account = toss.account(seq());

    let viewer: TossAccount<LiveReadOnly> = account.read_only();

    assert_eq!(viewer.seq(), account.seq());
    assert_eq!(server.requests().len(), 1, "nothing was sent");
    assert!(format!("{viewer:?}").contains("LiveReadOnly"));
}

#[test]
fn toss_account_12_the_handle_is_send_sync_and_clone() {
    fn assert_all<T: Send + Sync + Clone>() {}

    assert_all::<TossAccount<LiveReadOnly>>();
    assert_all::<TossAccount<LiveTrading>>();
    assert_all::<AccountSeq>();
    assert_all::<AccountEntry>();
}
