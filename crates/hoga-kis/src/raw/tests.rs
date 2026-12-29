//! Tests for raw calls. `kis_raw_N` in a test name refers to `KIS-RAW-N` in the spec.

use std::time::Duration;

use hoga_core::{Paper, RateLimiter};
use serde::Deserialize;
use serde_json::json;

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Received, Reply};

const MEMBER_PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-member";
const MEMBER_TR: &str = "FHKST01010600";
const RESERVE_PATH: &str = "/uapi/domestic-stock/v1/trading/order-resv";
const RESERVE_TR: &str = "CTSC0008U";
/// An account number, to check that it is not shown.
const ACCOUNT: &str = "12345678";

async fn client(server: &FakeServer, replies: impl IntoIterator<Item = Reply>) -> Kis<Paper> {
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

fn members() -> RawQuery {
    RawQuery::get(MEMBER_PATH, MEMBER_TR)
        .param("FID_COND_MRKT_DIV_CODE", "J")
        .param("FID_INPUT_ISCD", "005930")
}

fn reserve() -> RawMutation {
    RawMutation::post(
        RESERVE_PATH,
        RESERVE_TR,
        &json!({"CANO": ACCOUNT, "PDNO": "005930", "ORD_QTY": "1"}),
    )
    .unwrap()
}

fn success(output: &serde_json::Value) -> Reply {
    Reply::json(
        200,
        &json!({"rt_cd": "0", "msg_cd": "MCA00000", "msg1": "ok", "output": output}).to_string(),
    )
}

fn rejected() -> Reply {
    Reply::json(
        200,
        r#"{"rt_cd":"1","msg_cd":"APBK0919","msg1":"주문가능금액을 초과 했습니다"}"#,
    )
}

#[derive(Debug, Deserialize)]
struct Members<'a> {
    #[serde(borrow)]
    output: Member<'a>,
}

#[derive(Debug, Deserialize)]
struct Member<'a> {
    seln_mbcr_name1: &'a str,
}

#[tokio::test]
async fn kis_raw_1_a_query_is_a_get_with_its_tr_id_and_parameters_in_order() {
    let server = FakeServer::start().await;
    let kis = client(&server, []).await;

    kis.raw_query(members().param("NOTE", "a b&c"))
        .await
        .unwrap();

    let calls = calls(&server);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "GET");
    assert_eq!(
        calls[0].target,
        format!("{MEMBER_PATH}?FID_COND_MRKT_DIV_CODE=J&FID_INPUT_ISCD=005930&NOTE=a+b%26c")
    );
    assert_eq!(calls[0].header("tr_id"), Some(MEMBER_TR));
    assert_eq!(calls[0].header("tr_cont"), None);
}

#[tokio::test]
async fn kis_raw_2_the_next_page_is_asked_for_with_tr_cont() {
    let server = FakeServer::start().await;
    let kis = client(&server, []).await;

    kis.raw_query(members().next_page().param("CTX_AREA_NK100", "after"))
        .await
        .unwrap();

    let calls = calls(&server);
    assert_eq!(calls[0].header("tr_cont"), Some("N"));
    assert!(calls[0].target.ends_with("&CTX_AREA_NK100=after"));
}

#[tokio::test]
async fn kis_raw_3_a_mutation_is_a_post_with_the_body_as_json() {
    let server = FakeServer::start().await;
    let kis = client(&server, []).await;

    kis.raw_mutation(reserve()).await.unwrap();

    let calls = calls(&server);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "POST");
    assert_eq!(calls[0].target, RESERVE_PATH);
    assert_eq!(calls[0].header("tr_id"), Some(RESERVE_TR));
    let body: serde_json::Value = serde_json::from_slice(&calls[0].body).unwrap();
    assert_eq!(
        body,
        json!({"CANO": ACCOUNT, "PDNO": "005930", "ORD_QTY": "1"})
    );
}

#[test]
fn kis_raw_3_a_body_that_cannot_be_serialized_is_not_placed() {
    struct Broken;
    impl Serialize for Broken {
        fn serialize<S: serde::Serializer>(&self, _: S) -> std::result::Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("no"))
        }
    }

    let error = RawMutation::post(RESERVE_PATH, RESERVE_TR, &Broken).unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(error.order_definitely_not_placed());
}

#[tokio::test]
async fn kis_raw_5_a_path_without_a_leading_slash_is_not_sent() {
    let server = FakeServer::start().await;
    let kis = client(&server, []).await;

    let query = kis
        .raw_query(RawQuery::get("uapi/quote", MEMBER_TR))
        .await
        .unwrap_err();
    let mutation = kis
        .raw_mutation(RawMutation::post("https://example.com/x", RESERVE_TR, &json!({})).unwrap())
        .await
        .unwrap_err();

    assert_eq!(query.kind(), ErrorKind::InvalidRequest);
    assert_eq!(mutation.kind(), ErrorKind::InvalidRequest);
    assert!(mutation.order_definitely_not_placed());
    assert!(calls(&server).is_empty());
}

#[test]
fn kis_raw_6_requests_do_not_show_values_that_can_hold_an_account_number() {
    let query = format!("{:?}", members().param("CANO", ACCOUNT));
    let mutation = format!("{:?}", reserve());

    assert!(query.contains(MEMBER_PATH) && query.contains(MEMBER_TR) && query.contains("CANO"));
    assert!(mutation.contains(RESERVE_PATH) && mutation.contains(RESERVE_TR));
    assert!(!query.contains(ACCOUNT) && !query.contains("005930"));
    assert!(!mutation.contains(ACCOUNT) && !mutation.contains("PDNO"));
}

#[tokio::test]
async fn kis_raw_7_a_query_carries_the_credentials_and_is_retried() {
    let server = FakeServer::start().await;
    let kis = client(&server, [Reply::Close, success(&json!({"n": 1}))]).await;

    kis.raw_query(members()).await.unwrap();

    let calls = calls(&server);
    assert_eq!(calls.len(), 2);
    assert!(
        calls[1]
            .header("authorization")
            .unwrap()
            .starts_with("Bearer ")
    );
    assert!(calls[1].header("appkey").is_some());
    assert!(calls[1].header("appsecret").is_some());
    assert_eq!(calls[1].header("custtype"), Some("P"));
}

#[tokio::test]
async fn kis_raw_8_a_mutation_is_sent_once_even_when_the_connection_drops() {
    let server = FakeServer::start().await;
    let kis = client(&server, [Reply::Close]).await;

    let error = kis.raw_mutation(reserve()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
    assert_eq!(calls(&server).len(), 1);
}

#[tokio::test]
async fn kis_raw_10_a_failure_is_classified_and_says_whether_the_order_was_placed() {
    let server = FakeServer::start().await;
    let kis = client(&server, [rejected(), rejected(), Reply::Close]).await;

    let query = kis.raw_query(members()).await.unwrap_err();
    let refused = kis.raw_mutation(reserve()).await.unwrap_err();
    let cut = kis.raw_mutation(reserve()).await.unwrap_err();

    assert_eq!(query.broker().unwrap().code(), "APBK0919");
    assert_eq!(refused.broker().unwrap().code(), "APBK0919");
    assert!(refused.order_definitely_not_placed());
    assert!(!cut.order_definitely_not_placed());
    assert!(cut.order_sent_at().is_some());
}

#[tokio::test]
async fn kis_raw_11_the_response_is_decoded_into_the_callers_type() {
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            success(&json!({"seln_mbcr_name1": "키움증권"})),
            success(&json!({"acnt": ACCOUNT})),
        ],
    )
    .await;

    let fits = kis.raw_query(members()).await.unwrap();
    let does_not = kis.raw_query(members()).await.unwrap();

    assert_eq!(
        fits.decode::<Members<'_>>().unwrap().output.seln_mbcr_name1,
        "키움증권"
    );
    let error = does_not.decode::<Members<'_>>().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
    let shown = format!("{error} {error:?}");
    assert!(shown.contains(MEMBER_PATH));
    assert!(!shown.contains(ACCOUNT));
}

#[tokio::test]
async fn kis_raw_12_the_response_gives_its_text() {
    let server = FakeServer::start().await;
    let kis = client(&server, [success(&json!({"n": 7}))]).await;

    let response = kis.raw_query(members()).await.unwrap();

    let text: serde_json::Value = serde_json::from_str(response.text().unwrap()).unwrap();
    assert_eq!(text["output"]["n"], 7);
}

#[tokio::test]
async fn kis_raw_13_the_response_says_whether_there_is_a_next_page() {
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            success(&json!({})).with_header("tr_cont", "M"),
            success(&json!({})).with_header("tr_cont", "F"),
            success(&json!({})).with_header("tr_cont", "D"),
            success(&json!({})),
        ],
    )
    .await;

    let mut pages = Vec::new();
    for _ in 0..4 {
        pages.push(kis.raw_query(members()).await.unwrap().has_next_page());
    }

    assert_eq!(pages, [true, true, false, false]);
}

#[tokio::test]
async fn kis_raw_14_only_a_mutation_has_a_sending_time() {
    let server = FakeServer::start().await;
    let kis = client(&server, []).await;
    let before = Timestamp::now();

    let query = kis.raw_query(members()).await.unwrap();
    let mutation = kis.raw_mutation(reserve()).await.unwrap();

    assert_eq!(query.sent_at(), None);
    assert!(mutation.sent_at().unwrap() >= before);
}

#[tokio::test]
async fn kis_raw_16_the_response_does_not_show_its_body_and_the_types_are_send() {
    fn assert_send_sync<T: Send + Sync>() {}
    fn assert_send<T: Send>(_: &T) {}
    assert_send_sync::<RawQuery>();
    assert_send_sync::<RawMutation>();
    assert_send_sync::<RawResponse>();

    let server = FakeServer::start().await;
    let kis = client(&server, [success(&json!({"acnt": ACCOUNT}))]).await;
    let query = kis.raw_query(members());
    assert_send(&query);
    let response = query.await.unwrap();
    assert_send(&kis.raw_mutation(reserve()));

    assert!(!format!("{response:?}").contains(ACCOUNT));
}
