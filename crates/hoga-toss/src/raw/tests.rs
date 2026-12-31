//! Tests for raw calls. `toss_raw_N` in a test name refers to `TOSS-RAW-N` in the spec.
//!
//! The IDs and figures are made up. Nothing here is sent to Toss Securities.

use std::sync::Arc;
use std::time::Duration;

use hoga_core::{LiveReadOnly, LiveTrading, RateLimit, RateLimiter, RetryPolicy, WhenLimited};
use hoga_transport::http::test_server::Received;
use serde_json::{Value, json};

use super::*;
use crate::account::AccountSeq;
use crate::client::tests::{issued, trader, viewer};
use crate::http::test_server::{FakeServer, Reply};
use crate::http::tests::{RotatingTokens, Setup};
use crate::test_log::capture_log;

const RANKINGS: &str = "/api/v1/rankings";
const CONDITIONAL: &str = "/api/v1/conditional-orders";
const CONDITIONAL_ONE: &str = "/api/v1/conditional-orders/{conditionalOrderId}";
/// An ID and an amount, to check that they are not shown.
const ID: &str = "cond-01HZX3K9-secret";
const AMOUNT: &str = "123456789";
const SEQ: i64 = 7_654_321;

const REVOKED: &str =
    r#"{"error":{"requestId":"r","code":"token-revoked","message":"폐기된 토큰입니다"}}"#;

fn retry() -> RetryPolicy {
    RetryPolicy::default().with_base_delay(Duration::from_millis(1))
}

async fn viewing(replies: impl IntoIterator<Item = Reply>) -> (FakeServer, Toss<LiveReadOnly>) {
    let server = FakeServer::start().await;
    server.script(std::iter::once(issued()).chain(replies));
    let toss = viewer(&server)
        .rate_limiter(RateLimiter::unlimited())
        .retry(retry())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    (server, toss)
}

async fn trading(
    replies: impl IntoIterator<Item = Reply>,
) -> (FakeServer, TossAccount<LiveTrading>) {
    let server = FakeServer::start().await;
    server.script(std::iter::once(issued()).chain(replies));
    let toss = trader(&server)
        .rate_limiter(RateLimiter::unlimited())
        .retry(retry())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let account = toss.account(AccountSeq::new(SEQ).unwrap());
    (server, account)
}

/// The requests the fake server received, without the token issuance.
fn calls(server: &FakeServer) -> Vec<Received> {
    server
        .requests()
        .into_iter()
        .filter(|request| !request.target.starts_with("/oauth2/"))
        .collect()
}

fn ranking() -> RawQuery {
    RawQuery::get(RANKINGS, ApiGroup::Ranking)
        .param("type", "TOP_GAINERS")
        .param("marketCountry", "KR")
}

fn create() -> RawMutation {
    RawMutation::post(
        CONDITIONAL,
        ApiGroup::ConditionalOrder,
        &json!({"symbol": "005930", "orderAmount": AMOUNT}),
    )
    .unwrap()
}

fn withdraw() -> RawMutation {
    RawMutation::delete(CONDITIONAL_ONE, ApiGroup::ConditionalOrder)
        .path_value("conditionalOrderId", ID)
}

fn success(result: &Value) -> Reply {
    Reply::json(200, &json!({ "result": result }).to_string())
}

fn deleted() -> Reply {
    Reply::json(204, "")
}

fn refused(status: u16, code: &str) -> Reply {
    Reply::json(
        status,
        &json!({"error": {"requestId": "r", "code": code, "message": "거부되었습니다"}})
            .to_string(),
    )
}

struct Broken;

impl Serialize for Broken {
    fn serialize<S: serde::Serializer>(&self, _: S) -> std::result::Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom(AMOUNT))
    }
}

#[derive(Debug, Deserialize)]
struct First<'a> {
    symbol: &'a str,
}

#[tokio::test]
async fn toss_raw_1_a_query_is_a_get_with_its_parameters_in_order() {
    let (server, toss) = viewing([]).await;

    toss.raw_query(ranking().param("from", "2026-12-31T09:00:00+09:00"))
        .await
        .unwrap();

    let calls = calls(&server);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "GET");
    assert_eq!(
        calls[0].target,
        "/api/v1/rankings?type=TOP_GAINERS&marketCountry=KR&from=2026-12-31T09%3A00%3A00%2B09%3A00"
    );
    assert!(calls[0].body.is_empty());
}

#[tokio::test]
async fn toss_raw_2_a_post_carries_the_body_as_json() {
    let (server, account) = trading([]).await;

    account.raw_mutation(create()).await.unwrap();

    let calls = calls(&server);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "POST");
    assert_eq!(calls[0].target, CONDITIONAL);
    assert_eq!(calls[0].header("content-type"), Some("application/json"));

    let error = RawMutation::post(CONDITIONAL, ApiGroup::ConditionalOrder, &Broken).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(error.order_definitely_not_placed());
    assert!(!format!("{error} {error:?}").contains(AMOUNT));
}

#[tokio::test]
async fn toss_raw_3_a_delete_has_no_body_and_no_content_type() {
    let (server, account) = trading([deleted()]).await;

    account.raw_mutation(withdraw()).await.unwrap();

    let calls = calls(&server);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "DELETE");
    assert_eq!(calls[0].target, format!("{CONDITIONAL}/{ID}"));
    assert!(calls[0].body.is_empty());
    assert_eq!(calls[0].header("content-type"), None);
}

#[tokio::test]
async fn toss_raw_4_values_fill_the_places_of_the_path_and_are_not_logged() {
    let (log, _guard) = capture_log();
    let (server, account) = trading([success(&json!({})), success(&json!(1))]).await;

    account
        .raw_query(
            RawQuery::get("/api/v1/{kind}/{id}/runs", ApiGroup::StrategyHistory)
                .path_value("id", format!("{ID}/a b"))
                .path_value("kind", "strategies"),
        )
        .await
        .unwrap();
    let response = account
        .raw_query(
            RawQuery::get(CONDITIONAL_ONE, ApiGroup::ConditionalOrderHistory)
                .path_value("conditionalOrderId", ID),
        )
        .await
        .unwrap();
    let error = response.decode::<First<'_>>().unwrap_err();

    assert_eq!(
        calls(&server)[0].target,
        format!("/api/v1/strategies/{ID}%2Fa%20b/runs")
    );
    assert!(log.text().contains("/api/v1/{kind}/{id}/runs"));
    assert!(!log.text().contains(ID), "{}", log.text());
    assert!(error.to_string().contains(CONDITIONAL_ONE), "{error}");
    assert!(!format!("{error} {error:?}").contains(ID));
}

#[tokio::test]
async fn toss_raw_5_a_path_that_is_not_an_api_or_not_filled_sends_nothing() {
    let (server, account) = trading([]).await;
    let long = "x".repeat(257);
    let cases: [(&'static str, Vec<(&'static str, &str)>); 17] = [
        // Not an API. The token endpoint is one of these.
        ("/oauth2/token", vec![]),
        ("api/v1/rankings", vec![]),
        ("https://example.com/api/v1/rankings", vec![]),
        // An address would read these as the path of the token endpoint.
        ("/api/../oauth2/token", vec![]),
        ("/api/%2e%2e/oauth2/token", vec![]),
        ("/api/..\\oauth2/token", vec![]),
        ("/api/.{rest}/oauth2/token", vec![("rest", ".")]),
        // Parameters go through `param`.
        ("/api/v1/rankings?type=TOP_GAINERS", vec![]),
        // Places and values that do not match.
        (CONDITIONAL_ONE, vec![]),
        (CONDITIONAL_ONE, vec![("orderId", ID)]),
        (
            CONDITIONAL_ONE,
            vec![("conditionalOrderId", ID), ("conditionalOrderId", ID)],
        ),
        (CONDITIONAL, vec![("conditionalOrderId", ID)]),
        ("/api/v1/orders/{orderId", vec![]),
        ("/api/v1/orders/orderId}", vec![]),
        // Values a path cannot take.
        (CONDITIONAL_ONE, vec![("conditionalOrderId", "")]),
        (CONDITIONAL_ONE, vec![("conditionalOrderId", "..")]),
        (CONDITIONAL_ONE, vec![("conditionalOrderId", &long)]),
    ];

    for (path, values) in cases {
        let mut query = RawQuery::get(path, ApiGroup::Other);
        let mut post = RawMutation::post(path, ApiGroup::Other, &json!({})).unwrap();
        let mut delete = RawMutation::delete(path, ApiGroup::Other);
        for (name, value) in values {
            query = query.path_value(name, value);
            post = post.path_value(name, value);
            delete = delete.path_value(name, value);
        }

        let asked = account.raw_query(query).await.unwrap_err();
        assert_eq!(asked.kind(), ErrorKind::InvalidRequest, "{path}");
        assert!(!format!("{asked} {asked:?}").contains(ID), "{asked:?}");
        for mutation in [post, delete] {
            let sent = account.raw_mutation(mutation).await.unwrap_err();
            assert_eq!(sent.kind(), ErrorKind::InvalidRequest, "{path}");
            assert!(sent.order_definitely_not_placed(), "{path}");
        }
    }
    assert!(calls(&server).is_empty());
}

#[test]
fn toss_raw_7_requests_do_not_show_what_they_carry() {
    let query = ranking()
        .param("symbol", "005930")
        .path_value("conditionalOrderId", ID);
    let query = format!("{query:?}");
    let post = format!("{:?}", create());
    let delete = format!("{:?}", withdraw());

    assert!(query.contains(RANKINGS) && query.contains("Ranking") && query.contains("symbol"));
    assert!(!query.contains("005930") && !query.contains(ID));
    assert!(post.contains("POST") && post.contains(CONDITIONAL));
    assert!(post.contains("ConditionalOrder"));
    assert!(!post.contains(AMOUNT) && !post.contains("orderAmount"));
    assert!(delete.contains("DELETE") && delete.contains(CONDITIONAL_ONE));
    assert!(!delete.contains(ID));
}

#[tokio::test]
async fn toss_raw_8_a_raw_call_shares_the_limiter_of_its_group_with_hogas_own_calls() {
    let server = FakeServer::start().await;
    server.script([
        issued(),
        success(&json!([])),
        success(&json!({})),
        success(&json!({})),
    ]);
    let toss = viewer(&server)
        .when_limited(WhenLimited::Reject)
        .retry(RetryPolicy::none())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let accounts = || RawQuery::get("/api/v1/accounts", ApiGroup::Account);

    // hoga's own call takes the only turn of this second.
    toss.accounts().await.unwrap();
    let limited = toss.raw_query(accounts()).await.unwrap_err();
    // Another group is not held up.
    toss.raw_query(ranking()).await.unwrap();

    assert_eq!(limited.kind(), ErrorKind::RateLimited);
    assert_eq!(calls(&server).len(), 2);
}

#[tokio::test]
async fn toss_raw_8_a_limiter_of_the_caller_is_used_for_raw_calls_too() {
    let server = FakeServer::start().await;
    server.script([issued()]);
    let limit = RateLimit::every(Duration::from_secs(60)).unwrap();
    let limiter = RateLimiter::isolated(limit).when_limited(WhenLimited::Reject);
    let toss = viewer(&server)
        .rate_limiter(limiter)
        .retry(RetryPolicy::none())
        .token_in_memory()
        .build()
        .await
        .unwrap();

    // Issuing the token took the turn of this minute.
    let error = toss.raw_query(ranking()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert!(calls(&server).is_empty());
}

#[tokio::test]
async fn toss_raw_12_only_the_account_handle_names_an_account() {
    let (server, toss) = viewing([]).await;
    let account = toss.account(AccountSeq::new(SEQ).unwrap());

    toss.raw_query(ranking()).await.unwrap();
    account.raw_query(ranking()).await.unwrap();

    let calls = calls(&server);
    assert_eq!(calls[0].header("x-tossinvest-account"), None);
    assert_eq!(calls[1].header("x-tossinvest-account"), Some("7654321"));
}

#[tokio::test]
async fn toss_raw_13_a_query_carries_the_token_and_is_sent_again_after_a_failure() {
    let (server, toss) = viewing([
        Reply::Close,
        refused(429, "rate-limit-exceeded"),
        success(&json!({})),
    ])
    .await;

    toss.raw_query(ranking()).await.unwrap();

    let calls = calls(&server);
    assert_eq!(calls.len(), 3);
    for call in &calls {
        let authorization = call.header("authorization").unwrap();
        assert!(authorization.starts_with("Bearer "));
    }
}

#[tokio::test]
async fn toss_raw_13_a_rejected_token_is_replaced_and_the_query_sent_once_more() {
    let server = FakeServer::start().await;
    server.script([Reply::json(401, REVOKED), success(&json!({}))]);
    let tokens = RotatingTokens::new();
    let transport = Setup::new(&server.url())
        .shared_tokens(Arc::clone(&tokens))
        .build();

    transport
        .query(ranking().into_request().unwrap())
        .await
        .unwrap();

    let calls = calls(&server);
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].header("authorization"), Some("Bearer token-1"));
    assert_eq!(calls[1].header("authorization"), Some("Bearer token-2"));
}

#[tokio::test]
async fn toss_raw_14_a_mutation_names_the_account_of_its_handle() {
    let (server, account) = trading([success(&json!({})), deleted()]).await;

    account.raw_mutation(create()).await.unwrap();
    account.raw_mutation(withdraw()).await.unwrap();

    for call in calls(&server) {
        assert_eq!(call.header("x-tossinvest-account"), Some("7654321"));
        assert!(call.header("authorization").is_some());
    }
}

#[tokio::test]
async fn toss_raw_15_a_mutation_is_sent_once_whatever_happens() {
    for mutation in [create, withdraw] {
        for reply in [
            Reply::Close,
            refused(429, "rate-limit-exceeded"),
            refused(500, "internal-error"),
            Reply::json(401, REVOKED),
        ] {
            let (server, account) = trading([reply]).await;

            account.raw_mutation(mutation()).await.unwrap_err();

            assert_eq!(calls(&server).len(), 1);
        }
    }
}

#[tokio::test]
async fn toss_raw_15_dropping_the_future_does_not_stop_a_mutation_that_was_sent() {
    let (server, account) = trading([deleted().after(Duration::from_millis(50))]).await;

    let mut pending = Box::pin(account.raw_mutation(withdraw()));
    tokio::select! {
        _ = &mut pending => panic!("the response has not arrived yet"),
        () = server.wait_until("the request arrived", |server| server.requests().len() == 2) => {}
    }
    drop(pending);

    // The token and the mutation were both answered in full.
    server
        .wait_until("the response was sent", |server| server.responses() == 2)
        .await;
    assert_eq!(calls(&server).len(), 1);
}

#[tokio::test]
async fn toss_raw_17_the_body_goes_out_as_the_caller_wrote_it() {
    let (server, account) = trading([success(&json!({})), Reply::Close]).await;
    let plain = json!({"symbol": "005930", "side": "BUY"});
    let full = json!({
        "clientOrderId": "mine-1",
        "confirmHighValueOrder": true,
        "symbol": "005930",
    });

    for body in [&plain, &full] {
        let order = RawMutation::post("/api/v1/orders", ApiGroup::Order, body).unwrap();
        let _ = account.raw_mutation(order).await;
    }

    // The second one failed; its `clientOrderId` did not make hoga send it again.
    let sent: Vec<Value> = calls(&server)
        .iter()
        .map(|call| serde_json::from_slice(&call.body).unwrap())
        .collect();
    assert_eq!(sent, [plain, full]);
}

#[tokio::test]
async fn toss_raw_18_a_failure_is_classified_and_says_whether_the_request_was_placed() {
    let (_server, account) = trading([
        refused(404, "stock-not-found"),
        refused(422, "insufficient-buying-power"),
        refused(422, "a-code-of-tomorrow"),
        refused(500, "internal-error"),
        Reply::Close,
    ])
    .await;

    let query = account.raw_query(ranking()).await.unwrap_err();
    let rejected = account.raw_mutation(create()).await.unwrap_err();
    let unknown_code = account.raw_mutation(withdraw()).await.unwrap_err();
    let server_error = account.raw_mutation(create()).await.unwrap_err();
    let cut = account.raw_mutation(withdraw()).await.unwrap_err();

    assert_eq!(query.kind(), ErrorKind::NotFound);
    assert_eq!(query.broker().unwrap().code(), "stock-not-found");
    for error in [rejected, unknown_code] {
        assert_eq!(error.kind(), ErrorKind::OrderRejected);
        assert!(error.order_definitely_not_placed());
    }
    for error in [server_error, cut] {
        assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
        assert!(!error.order_definitely_not_placed());
        assert!(error.order_sent_at().is_some());
    }
}

#[tokio::test]
async fn toss_raw_19_decode_reads_the_result_member_into_the_callers_type() {
    let (_server, toss) = viewing([
        success(&json!({"symbol": "005930"})),
        success(&json!({"amount": AMOUNT})),
    ])
    .await;

    let fits = toss.raw_query(ranking()).await.unwrap();
    let does_not = toss.raw_query(ranking()).await.unwrap();

    assert_eq!(fits.decode::<First<'_>>().unwrap().symbol, "005930");
    let error = does_not.decode::<First<'_>>().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
    let shown = format!("{error} {error:?}");
    assert!(shown.contains(RANKINGS), "{shown}");
    assert!(!shown.contains(AMOUNT), "{shown}");
}

#[tokio::test]
async fn toss_raw_20_text_is_the_whole_body() {
    let body = r#"{"extra": 1, "result": {"n": 7}}"#;
    let not_text = Reply::Respond {
        status: 200,
        headers: Vec::new(),
        body: b"{\"result\":{\"name\":\"\xff\"}}".to_vec(),
    };
    let (_server, toss) = viewing([Reply::json(200, body)]).await;
    assert_eq!(
        toss.raw_query(ranking()).await.unwrap().text().unwrap(),
        body
    );

    let (_server, toss) = viewing([not_text]).await;
    let response = toss.raw_query(ranking()).await.unwrap();
    let error = response.text().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
}

#[tokio::test]
async fn toss_raw_21_the_response_to_a_delete_is_empty() {
    let (_server, account) = trading([deleted()]).await;

    let response = account.raw_mutation(withdraw()).await.unwrap();

    assert_eq!(response.text().unwrap(), "");
    assert_eq!(
        response.decode::<Option<Value>>().unwrap_err().kind(),
        ErrorKind::Decode
    );
    assert_eq!(
        response.decode::<()>().unwrap_err().kind(),
        ErrorKind::Decode
    );
}

#[tokio::test]
async fn toss_raw_22_only_a_mutation_has_a_sending_time() {
    let (_server, account) = trading([success(&json!({})), deleted()]).await;
    let before = Timestamp::now();

    let query = account.raw_query(ranking()).await.unwrap();
    let mutation = account.raw_mutation(withdraw()).await.unwrap();

    assert_eq!(query.sent_at(), None);
    assert!(mutation.sent_at().unwrap() >= before);
}

#[tokio::test]
async fn toss_raw_24_the_response_does_not_show_its_body_and_the_types_are_send() {
    fn assert_send_sync<T: Send + Sync>() {}
    fn assert_send<T: Send>(_: &T) {}
    assert_send_sync::<RawQuery>();
    assert_send_sync::<RawMutation>();
    assert_send_sync::<RawResponse>();

    let (_server, account) = trading([success(&json!({"amount": AMOUNT}))]).await;
    let query = account.raw_query(ranking());
    assert_send(&query);
    let response = query.await.unwrap();
    assert_send(&account.raw_mutation(create()));
    assert_send(&account.client().raw_query(ranking()));

    assert!(!format!("{response:?}").contains(AMOUNT));
}
