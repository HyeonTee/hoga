//! Tests for raw calls. `kiwoom_raw_N` in a test name refers to `KIWOOM-RAW-N` in the spec.

use std::time::Duration;

use hoga_core::{Paper, RateLimiter};
use serde::Deserialize;
use serde_json::json;

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Received, Reply};

const INFO_PATH: &str = "/api/dostk/stkinfo";
const BROKERS_API: &str = "ka10002";
const CREDIT_PATH: &str = "/api/dostk/crdordr";
const CREDIT_BUY_API: &str = "kt10006";
/// An account number, to check that it is not shown.
const ACCOUNT: &str = "1234567890";

async fn client(server: &FakeServer, replies: impl IntoIterator<Item = Reply>) -> Kiwoom<Paper> {
    server.script(std::iter::once(issued()).chain(replies));
    paper(server)
        .rate_limiter(RateLimiter::unlimited())
        .retry(RetryPolicy::default().with_base_delay(Duration::from_millis(1)))
        .token_in_memory()
        .build()
        .await
        .unwrap()
}

/// The requests the fake server received, without the token issuance.
fn calls(server: &FakeServer) -> Vec<Received> {
    server
        .requests()
        .into_iter()
        .filter(|request| !request.target.starts_with("/oauth2/"))
        .collect()
}

fn brokers() -> RawQuery {
    RawQuery::new(INFO_PATH, BROKERS_API, &json!({"stk_cd": "005930"})).unwrap()
}

fn credit_buy() -> RawMutation {
    RawMutation::new(
        CREDIT_PATH,
        CREDIT_BUY_API,
        &json!({"stk_cd": "005930", "ord_qty": "1", "memo": ACCOUNT}),
    )
    .unwrap()
}

fn success(fields: &serde_json::Value) -> Reply {
    let mut body = fields.clone();
    body["return_code"] = json!(0);
    body["return_msg"] = json!("정상적으로 처리되었습니다");
    Reply::json(200, &body.to_string())
}

fn rejected() -> Reply {
    Reply::json(
        200,
        r#"{"return_code":20,"return_msg":"[2000](571489:장이 열리지않는 날입니다.)"}"#,
    )
}

struct Broken;

impl Serialize for Broken {
    fn serialize<S: serde::Serializer>(&self, _: S) -> std::result::Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom("no"))
    }
}

#[derive(Debug, Deserialize)]
struct Brokers<'a> {
    sel_trde_ori_nm_1: &'a str,
}

#[tokio::test]
async fn kiwoom_raw_1_a_query_is_a_post_with_its_api_id_and_the_body_as_json() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, []).await;

    kiwoom.raw_query(brokers()).await.unwrap();

    let calls = calls(&server);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "POST");
    assert_eq!(calls[0].target, INFO_PATH);
    assert_eq!(calls[0].header("api-id"), Some(BROKERS_API));
    assert_eq!(calls[0].header("cont-yn"), None);
    let body: serde_json::Value = serde_json::from_slice(&calls[0].body).unwrap();
    assert_eq!(body, json!({"stk_cd": "005930"}));
    assert_eq!(
        RawQuery::new(INFO_PATH, BROKERS_API, &Broken)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidRequest
    );
}

#[tokio::test]
async fn kiwoom_raw_2_the_next_page_is_asked_for_with_the_key_of_the_response() {
    let server = FakeServer::start().await;
    let first = success(&json!({}))
        .with_header("cont-yn", "Y")
        .with_header("next-key", "page-2");
    let kiwoom = client(&server, [first]).await;

    let page = kiwoom
        .raw_query(brokers())
        .await
        .unwrap()
        .next_page()
        .unwrap();
    kiwoom.raw_query(brokers().next_page(page)).await.unwrap();

    let calls = calls(&server);
    assert_eq!(calls[1].header("cont-yn"), Some("Y"));
    assert_eq!(calls[1].header("next-key"), Some("page-2"));
}

#[tokio::test]
async fn kiwoom_raw_3_a_mutation_is_a_post_with_the_body_as_json() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, []).await;

    kiwoom.raw_mutation(credit_buy()).await.unwrap();

    let calls = calls(&server);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "POST");
    assert_eq!(calls[0].target, CREDIT_PATH);
    assert_eq!(calls[0].header("api-id"), Some(CREDIT_BUY_API));
    let body: serde_json::Value = serde_json::from_slice(&calls[0].body).unwrap();
    assert_eq!(body["ord_qty"], "1");

    let error = RawMutation::new(CREDIT_PATH, CREDIT_BUY_API, &Broken).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(error.order_definitely_not_placed());
}

#[tokio::test]
async fn kiwoom_raw_5_a_path_without_a_leading_slash_is_not_sent() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, []).await;

    let query = kiwoom
        .raw_query(RawQuery::new("api/dostk/stkinfo", BROKERS_API, &json!({})).unwrap())
        .await
        .unwrap_err();
    let mutation = kiwoom
        .raw_mutation(
            RawMutation::new("https://example.com/x", CREDIT_BUY_API, &json!({})).unwrap(),
        )
        .await
        .unwrap_err();

    assert_eq!(query.kind(), ErrorKind::InvalidRequest);
    assert_eq!(mutation.kind(), ErrorKind::InvalidRequest);
    assert!(mutation.order_definitely_not_placed());
    assert!(calls(&server).is_empty());
}

#[tokio::test]
async fn kiwoom_raw_6_requests_and_pages_do_not_show_what_they_carry() {
    let server = FakeServer::start().await;
    let first = success(&json!({}))
        .with_header("cont-yn", "Y")
        .with_header("next-key", "page-2");
    let kiwoom = client(&server, [first]).await;
    let page = kiwoom
        .raw_query(brokers())
        .await
        .unwrap()
        .next_page()
        .unwrap();

    let query = format!("{:?}", brokers());
    let mutation = format!("{:?}", credit_buy());

    assert!(query.contains(INFO_PATH) && query.contains(BROKERS_API));
    assert!(mutation.contains(CREDIT_PATH) && mutation.contains(CREDIT_BUY_API));
    assert!(!query.contains("005930"));
    assert!(!mutation.contains(ACCOUNT) && !mutation.contains("ord_qty"));
    assert!(!format!("{page:?}").contains("page-2"));
}

#[tokio::test]
async fn kiwoom_raw_7_a_query_carries_the_token_and_is_retried() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [Reply::Close, success(&json!({}))]).await;

    kiwoom.raw_query(brokers()).await.unwrap();

    let calls = calls(&server);
    assert_eq!(calls.len(), 2);
    assert!(
        calls[1]
            .header("authorization")
            .unwrap()
            .starts_with("Bearer ")
    );
}

#[tokio::test]
async fn kiwoom_raw_8_an_order_api_is_never_sent_as_a_query() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, []).await;

    for api_id in ORDER_APIS {
        let query = RawQuery::new("/api/dostk/ordr", api_id, &json!({})).unwrap();
        let error = kiwoom.raw_query(query).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidRequest, "{api_id}");
        assert!(error.to_string().contains("raw_mutation"));
    }
    // An account query that shares the `kt` prefix is not an order.
    let balance = RawQuery::new("/api/dostk/acnt", "kt00001", &json!({})).unwrap();
    kiwoom.raw_query(balance).await.unwrap();

    assert_eq!(calls(&server).len(), 1);
}

#[tokio::test]
async fn kiwoom_raw_9_a_mutation_is_sent_once_even_when_the_connection_drops() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [Reply::Close]).await;

    let error = kiwoom.raw_mutation(credit_buy()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
    assert_eq!(calls(&server).len(), 1);
}

#[tokio::test]
async fn kiwoom_raw_11_a_failure_is_classified_and_says_whether_the_order_was_placed() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [rejected(), rejected(), Reply::Close]).await;

    let query = kiwoom.raw_query(brokers()).await.unwrap_err();
    let refused = kiwoom.raw_mutation(credit_buy()).await.unwrap_err();
    let cut = kiwoom.raw_mutation(credit_buy()).await.unwrap_err();

    assert_eq!(
        query.broker().unwrap().code(),
        refused.broker().unwrap().code()
    );
    assert!(refused.order_definitely_not_placed());
    assert!(!cut.order_definitely_not_placed());
    assert!(cut.order_sent_at().is_some());
}

#[tokio::test]
async fn kiwoom_raw_12_the_response_is_decoded_into_the_callers_type() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [
            success(&json!({"sel_trde_ori_nm_1": "키움증권"})),
            success(&json!({"acnt": ACCOUNT})),
        ],
    )
    .await;

    let fits = kiwoom.raw_query(brokers()).await.unwrap();
    let does_not = kiwoom.raw_query(brokers()).await.unwrap();

    assert_eq!(
        fits.decode::<Brokers<'_>>().unwrap().sel_trde_ori_nm_1,
        "키움증권"
    );
    let error = does_not.decode::<Brokers<'_>>().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
    let shown = format!("{error} {error:?}");
    assert!(shown.contains(INFO_PATH));
    assert!(!shown.contains(ACCOUNT));
}

#[tokio::test]
async fn kiwoom_raw_13_the_response_gives_its_text() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&json!({"n": 7}))]).await;

    let response = kiwoom.raw_query(brokers()).await.unwrap();

    let text: serde_json::Value = serde_json::from_str(response.text().unwrap()).unwrap();
    assert_eq!(text["n"], 7);
}

#[tokio::test]
async fn kiwoom_raw_14_a_response_without_a_next_key_has_no_next_page() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [
            success(&json!({}))
                .with_header("cont-yn", "N")
                .with_header("next-key", "x"),
            success(&json!({})),
        ],
    )
    .await;

    assert!(
        kiwoom
            .raw_query(brokers())
            .await
            .unwrap()
            .next_page()
            .is_none()
    );
    assert!(
        kiwoom
            .raw_query(brokers())
            .await
            .unwrap()
            .next_page()
            .is_none()
    );
}

#[tokio::test]
async fn kiwoom_raw_15_only_a_mutation_has_a_sending_time() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, []).await;
    let before = Timestamp::now();

    let query = kiwoom.raw_query(brokers()).await.unwrap();
    let mutation = kiwoom.raw_mutation(credit_buy()).await.unwrap();

    assert_eq!(query.sent_at(), None);
    assert!(mutation.sent_at().unwrap() >= before);
}

#[tokio::test]
async fn kiwoom_raw_17_the_response_does_not_show_its_body_and_the_types_are_send() {
    fn assert_send_sync<T: Send + Sync>() {}
    fn assert_send<T: Send>(_: &T) {}
    assert_send_sync::<RawQuery>();
    assert_send_sync::<RawMutation>();
    assert_send_sync::<RawResponse>();
    assert_send_sync::<RawPage>();

    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&json!({"acnt": ACCOUNT}))]).await;
    let query = kiwoom.raw_query(brokers());
    assert_send(&query);
    let response = query.await.unwrap();
    assert_send(&kiwoom.raw_mutation(credit_buy()));

    assert!(!format!("{response:?}").contains(ACCOUNT));
}
