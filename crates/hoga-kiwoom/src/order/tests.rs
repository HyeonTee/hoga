//! Tests for placing, amending and cancelling orders. `kiwoom_order_N` in a test name refers
//! to `KIWOOM-ORDER-N` in the spec.
//!
//! The fixtures follow responses received from the paper server on 2026-12-23. The order
//! numbers are made up.

use std::collections::HashSet;
use std::time::Duration;

use hoga_core::{LiveTrading, Order, OrderRef, OrderType, Paper, Quantity, RateLimiter};
use serde_json::{Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Received, Reply};
use crate::test_log::capture_log;

const PATH: &str = "/api/dostk/ordr";
const NUMBER: &str = "0012345";
const AMENDED: &str = "0012399";

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn shares(count: u32) -> Quantity {
    Quantity::from(count)
}

fn won(price: u32) -> Price {
    Price::from(price)
}

fn limit_buy() -> Order {
    Order::buy(samsung(), shares(1))
        .limit(won(160_000))
        .unwrap()
}

fn placed() -> OrderRef {
    OrderRef::new(samsung(), NUMBER, Routing::default()).unwrap()
}

/// The answer to an accepted buy, as measured.
fn accepted() -> Reply {
    Reply::json(
        200,
        &json!({
            "ord_no": NUMBER,
            "dmst_stex_tp": "KRX",
            "return_code": 0,
            "return_msg": "모의투자 매수주문완료"
        })
        .to_string(),
    )
}

/// The answer to an accepted amendment, as measured.
fn amended() -> Reply {
    Reply::json(
        200,
        &json!({
            "ord_no": AMENDED,
            "base_orig_ord_no": NUMBER,
            "mdfy_qty": "000000000001",
            "dmst_stex_tp": "KRX",
            "return_code": 0,
            "return_msg": "모의투자 정정주문완료"
        })
        .to_string(),
    )
}

/// The answer to an accepted cancellation, as measured.
fn cancelled() -> Reply {
    Reply::json(
        200,
        &json!({
            "ord_no": "0012400",
            "base_orig_ord_no": NUMBER,
            "cncl_qty": "000000000001",
            "return_code": 0,
            "return_msg": "모의투자 취소주문완료"
        })
        .to_string(),
    )
}

/// A refusal, as measured: buying more than the cash covers.
fn refused() -> Reply {
    Reply::json(
        200,
        r#"{"return_msg":"[2000](RC4025:모의투자 매수증거금이 부족합니다.)","return_code":20}"#,
    )
}

/// A client that already holds a token. The rate limit is turned off.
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

/// The order requests the fake server received.
fn mutations(server: &FakeServer) -> Vec<Received> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.target == PATH)
        .collect()
}

fn body_of(request: &Received) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

// ---- Order values ----

#[test]
fn kiwoom_order_1_an_order_has_a_side_and_a_type() {
    let buy = limit_buy();
    let sell = Order::sell(samsung(), shares(3)).market().unwrap();

    assert_eq!(buy.symbol(), samsung());
    assert_eq!(buy.side(), Side::Buy);
    assert_eq!(buy.quantity(), shares(1));
    assert_eq!(buy.order_type(), OrderType::Limit(won(160_000)));
    assert_eq!(sell.side(), Side::Sell);
    assert_eq!(sell.order_type(), OrderType::Market);
}

#[test]
fn kiwoom_order_2_the_quantity_must_be_a_positive_whole_number() {
    for bad in ["0", "0.5", "1.5"] {
        let quantity: Quantity = bad.parse().unwrap();
        let limit = Order::buy(samsung(), quantity).limit(won(1)).unwrap_err();
        let market = Order::sell(samsung(), quantity).market().unwrap_err();
        assert_eq!(limit.kind(), ErrorKind::InvalidRequest, "{bad}");
        assert_eq!(market.kind(), ErrorKind::InvalidRequest, "{bad}");
    }
    let whole: Quantity = "2.0".parse().unwrap();
    assert!(Order::buy(samsung(), whole).market().is_ok());
}

#[test]
fn kiwoom_order_3_a_limit_price_must_be_above_zero_but_ticks_are_not_checked() {
    let error = Order::buy(samsung(), shares(1)).limit(won(0)).unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    // Off the tick size and above any price limit: the broker decides.
    assert!(Order::buy(samsung(), shares(1)).limit(won(160_001)).is_ok());
    assert!(
        Order::buy(samsung(), shares(1))
            .limit(won(9_999_999))
            .is_ok()
    );
}

#[test]
fn kiwoom_order_4_an_order_names_no_routing_unless_told_otherwise() {
    let order = limit_buy();

    assert_eq!(order.routing(), None);
    assert_eq!(
        order.clone().on(Venue::Nxt).routing(),
        Some(Routing::Venue(Venue::Nxt))
    );
    assert_eq!(order.smart().routing(), Some(Routing::Smart));
}

#[test]
fn kiwoom_order_5_an_order_is_a_plain_value() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}
    assert_value::<Order>();

    assert_eq!(limit_buy(), limit_buy());
    assert_ne!(limit_buy(), limit_buy().smart());
}

#[test]
fn kiwoom_order_6_a_side_is_buy_or_sell() {
    // No `_` arm: the match stops compiling if a side is added.
    fn name(side: Side) -> &'static str {
        match side {
            Side::Buy => "buy",
            Side::Sell => "sell",
        }
    }

    assert_eq!(name(Side::Buy), "buy");
    assert_eq!(name(Side::Sell), "sell");
    assert_eq!(serde_json::to_value(Side::Sell).unwrap(), json!("sell"));
}

// ---- Placing ----

#[test]
fn kiwoom_order_10_modes_that_may_order_have_the_three_methods() {
    fn check<M: OrdersAllowed>(kiwoom: &Kiwoom<M>, order: &Order, placed: &OrderRef, price: Price) {
        drop(kiwoom.place(order));
        drop(kiwoom.amend(placed, price));
        drop(kiwoom.cancel(placed));
    }

    // Compiling is passing. `LiveReadOnly` is covered by the `compile_fail` example of `place`.
    let _ = check::<Paper>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kiwoom_order_12_the_request_carries_the_order() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [accepted(), accepted(), accepted()]).await;

    kiwoom.place(&limit_buy()).await.unwrap();
    let sell = Order::sell(samsung(), shares(7)).market().unwrap().smart();
    kiwoom.place(&sell).await.unwrap();
    kiwoom.place(&limit_buy().on(Venue::Nxt)).await.unwrap();

    let requests = mutations(&server);
    assert_eq!(requests.len(), 3);
    for request in &requests {
        assert_eq!(request.method, "POST");
        assert_eq!(request.header("cont-yn"), None);
    }
    assert_eq!(requests[0].header("api-id"), Some("kt10000"));
    assert_eq!(
        body_of(&requests[0]),
        json!({
            "dmst_stex_tp": "KRX",
            "stk_cd": "005930",
            "ord_qty": "1",
            "ord_uv": "160000",
            "trde_tp": "0",
            "cond_uv": ""
        })
    );
    assert_eq!(requests[1].header("api-id"), Some("kt10001"));
    assert_eq!(
        body_of(&requests[1]),
        json!({
            "dmst_stex_tp": "SOR",
            "stk_cd": "005930",
            "ord_qty": "7",
            "ord_uv": "",
            "trde_tp": "3",
            "cond_uv": ""
        })
    );
    assert_eq!(body_of(&requests[2])["dmst_stex_tp"], json!("NXT"));
}

#[tokio::test]
async fn kiwoom_order_24_numbers_are_sent_without_trailing_zeros() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [accepted(), amended()]).await;
    let price: Price = "160000.0000".parse().unwrap();
    let quantity: Quantity = "3.00".parse().unwrap();

    let order = Order::buy(samsung(), quantity).limit(price).unwrap();
    let placed = kiwoom.place(&order).await.unwrap();
    kiwoom
        .amend(&placed, "160100.00".parse().unwrap())
        .await
        .unwrap();

    let requests = mutations(&server);
    assert_eq!(body_of(&requests[0])["ord_qty"], json!("3"));
    assert_eq!(body_of(&requests[0])["ord_uv"], json!("160000"));
    assert_eq!(body_of(&requests[1])["mdfy_uv"], json!("160100"));
}

#[tokio::test]
async fn kiwoom_order_13_an_order_is_sent_once_whatever_happens() {
    for failure in [
        Reply::json(503, "busy"),
        Reply::json(
            429,
            r#"{"return_msg":"허용된 요청 개수를 초과하였습니다[1700:허용된 API 요청 개수를 초과하였습니다. 유량=kt10000, API ID={1}]","return_code":"5"}"#,
        ),
        Reply::json(200, "not json"),
        Reply::Close,
    ] {
        let server = FakeServer::start().await;
        let kiwoom = client(&server, [failure, accepted()]).await;

        kiwoom.place(&limit_buy()).await.unwrap_err();

        assert_eq!(mutations(&server).len(), 1);
    }
}

#[tokio::test]
async fn kiwoom_order_14_an_accepted_order_comes_back_as_a_reference() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [accepted()]).await;
    let order = limit_buy().smart();

    let placed = kiwoom.place(&order).await.unwrap();

    assert_eq!(placed.number(), NUMBER);
    assert_eq!(placed.symbol(), samsung());
    // The routing that was sent, whatever the answer says.
    assert_eq!(placed.routing(), Routing::Smart);
}

#[tokio::test]
async fn kiwoom_order_15_an_accepted_order_without_a_readable_number_has_an_unknown_outcome() {
    for ord_no in [
        json!(null),
        json!(12345),
        json!(""),
        json!("12a45"),
        json!("123456789012345678901"),
    ] {
        let server = FakeServer::start().await;
        let body = json!({"ord_no": ord_no, "return_code": 0, "return_msg": "ok"});
        let kiwoom = client(&server, [Reply::json(200, &body.to_string())]).await;

        let error = kiwoom.place(&limit_buy()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown, "{ord_no}");
        assert!(!error.order_definitely_not_placed());
        assert!(error.order_sent_at().is_some());
    }
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [Reply::json(200, r#"{"return_code":0}"#)]).await;
    let error = kiwoom.place(&limit_buy()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
}

#[tokio::test]
async fn kiwoom_order_16_a_refusal_is_an_order_rejection_that_keeps_the_brokers_words() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [refused()]).await;

    let error = kiwoom.place(&limit_buy()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::OrderRejected);
    assert!(error.order_definitely_not_placed());
    assert!(error.order_sent_at().is_none());
    let broker = error.broker().unwrap();
    assert_eq!(broker.code(), "20");
    assert_eq!(
        broker.message(),
        "[2000](RC4025:모의투자 매수증거금이 부족합니다.)"
    );

    // A code of the common classification keeps its kind, and the order was still not placed.
    let server = FakeServer::start().await;
    let invalid_token = Reply::json(
        200,
        r#"{"return_msg":"인증에 실패했습니다[8005:Token이 유효하지 않습니다]","return_code":3}"#,
    );
    let kiwoom = client(&server, [invalid_token, accepted()]).await;
    let error = kiwoom.place(&limit_buy()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Auth);
    assert!(error.order_definitely_not_placed());
    assert_eq!(mutations(&server).len(), 1);
}

#[tokio::test]
async fn kiwoom_order_18_the_futures_are_send_and_an_unsent_order_can_be_dropped() {
    fn assert_send<T: Send>(_: &T) {}
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [accepted().after(Duration::from_millis(300))]).await;
    let (order, placed) = (limit_buy(), placed());
    assert_send(&kiwoom.place(&order));
    assert_send(&kiwoom.amend(&placed, won(1)));
    assert_send(&kiwoom.cancel(&placed));

    // Dropping a future that was never polled sends nothing.
    drop(kiwoom.place(&order));
    tokio::time::sleep(Duration::from_millis(50)).await;

    assert!(mutations(&server).is_empty());
}

#[tokio::test]
async fn kiwoom_order_19_an_abandoned_order_that_was_accepted_leaves_its_number_in_the_log() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [accepted().after(Duration::from_millis(200))]).await;
    let order = limit_buy();

    let mut pending = Box::pin(kiwoom.place(&order));
    tokio::select! {
        _ = &mut pending => panic!("the response has not arrived yet"),
        () = server.wait_until("the order arrived", |server| mutations(server).len() == 1) => {}
    }
    drop(pending);

    for _ in 0..400 {
        if log.text().contains("a mutation nobody was waiting for") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let text = log.text();
    assert!(
        text.contains(&format!("order_number=\"{NUMBER}\"")),
        "{text}"
    );
    assert!(text.contains("outcome=\"success\""), "{text}");
}

#[tokio::test]
async fn kiwoom_order_19_orders_that_are_waited_for_are_not_logged() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [accepted(), amended()]).await;

    let placed = kiwoom.place(&limit_buy()).await.unwrap();
    kiwoom.amend(&placed, won(160_100)).await.unwrap();

    let text = log.text();
    assert!(
        text.contains(PATH),
        "check that the log was captured: {text}"
    );
    for hidden in [NUMBER, AMENDED, "160000", "160100", "005930"] {
        assert!(!text.contains(hidden), "{hidden}: {text}");
    }
}

// ---- Order references ----

#[test]
fn kiwoom_order_20_a_reference_holds_what_amend_and_cancel_need() {
    let order = OrderRef::new(samsung(), NUMBER, Routing::Smart).unwrap();

    assert_eq!(order.symbol(), samsung());
    assert_eq!(order.number(), NUMBER);
    assert_eq!(order.routing(), Routing::Smart);
}

#[tokio::test]
async fn kiwoom_order_21_a_number_kiwoom_did_not_issue_is_not_sent() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [accepted()]).await;

    for number in [
        "12a45",
        "123456789012345678901",
        "-1",
        "an-order-id_of-another-broker",
    ] {
        let foreign = OrderRef::new(samsung(), number, Routing::default()).unwrap();

        let amend = kiwoom.amend(&foreign, won(160_100)).await.unwrap_err();
        let cancel = kiwoom.cancel(&foreign).await.unwrap_err();

        for error in [amend, cancel] {
            assert_eq!(error.kind(), ErrorKind::InvalidRequest, "{number}");
            assert!(error.order_definitely_not_placed());
            assert!(!error.to_string().contains(number), "{error}");
        }
    }
    assert!(mutations(&server).is_empty());
    assert!(OrderRef::new(samsung(), "", Routing::default()).is_err());
}

#[test]
fn kiwoom_order_22_the_number_is_kept_as_given() {
    let padded = OrderRef::new(samsung(), "0012345", Routing::default()).unwrap();
    let bare = OrderRef::new(samsung(), "12345", Routing::default()).unwrap();

    assert_eq!(padded.number(), "0012345");
    assert_ne!(padded, bare);
    assert_ne!(
        padded,
        OrderRef::new(samsung(), "0012345", Routing::Smart).unwrap()
    );
    assert_ne!(
        padded,
        OrderRef::new(Symbol::kr("000660").unwrap(), "0012345", Routing::default()).unwrap()
    );
    assert_eq!(padded, placed());
}

#[test]
fn kiwoom_order_23_a_reference_is_a_key_and_prints_in_full() {
    let mut set = HashSet::new();
    set.insert(placed());
    set.insert(placed().clone());
    assert_eq!(set.len(), 1);

    let text = format!("{:?}", placed());
    assert!(text.contains(NUMBER), "{text}");
    assert!(text.contains("005930"), "{text}");
}

// ---- Amending ----

#[tokio::test]
async fn kiwoom_order_30_an_amendment_needs_a_price_above_zero() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [amended()]).await;

    let error = kiwoom.amend(&placed(), won(0)).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(error.order_definitely_not_placed());
    assert!(mutations(&server).is_empty());
}

#[tokio::test]
async fn kiwoom_order_31_amend_and_cancel_name_the_order_and_ask_for_all_that_remains() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [amended(), cancelled()]).await;
    let order = OrderRef::new(samsung(), NUMBER, Routing::Venue(Venue::Nxt)).unwrap();

    kiwoom.amend(&order, won(160_100)).await.unwrap();
    kiwoom.cancel(&order).await.unwrap();

    let requests = mutations(&server);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].header("api-id"), Some("kt10002"));
    assert_eq!(
        body_of(&requests[0]),
        json!({
            "dmst_stex_tp": "NXT",
            "orig_ord_no": NUMBER,
            "stk_cd": "005930",
            "mdfy_qty": "0",
            "mdfy_uv": "160100",
            "mdfy_cond_uv": ""
        })
    );
    assert_eq!(requests[1].header("api-id"), Some("kt10003"));
    assert_eq!(
        body_of(&requests[1]),
        json!({
            "dmst_stex_tp": "NXT",
            "orig_ord_no": NUMBER,
            "stk_cd": "005930",
            "cncl_qty": "0"
        })
    );
}

#[tokio::test]
async fn kiwoom_order_32_an_amendment_comes_back_as_a_new_reference() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [amended()]).await;
    let order = OrderRef::new(samsung(), NUMBER, Routing::Smart).unwrap();

    let new = kiwoom.amend(&order, won(160_100)).await.unwrap();

    assert_eq!(new.number(), AMENDED);
    assert_eq!(new.symbol(), samsung());
    assert_eq!(new.routing(), Routing::Smart);
}

#[tokio::test]
async fn kiwoom_order_34_an_amendment_fails_the_way_an_order_does() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [refused(), amended()]).await;
    let error = kiwoom.amend(&placed(), won(160_100)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OrderRejected);
    assert!(error.order_definitely_not_placed());
    assert_eq!(mutations(&server).len(), 1);

    let server = FakeServer::start().await;
    let kiwoom = client(&server, [Reply::json(200, r#"{"return_code":0}"#)]).await;
    let error = kiwoom.amend(&placed(), won(160_100)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(error.order_sent_at().is_some());

    let server = FakeServer::start().await;
    let kiwoom = client(&server, [Reply::Close, amended()]).await;
    let error = kiwoom.amend(&placed(), won(160_100)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(!error.order_definitely_not_placed());
    assert_eq!(mutations(&server).len(), 1);
}

// ---- Cancelling ----

#[tokio::test]
async fn kiwoom_order_40_cancel_sends_one_request_for_the_order() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [cancelled()]).await;

    kiwoom.cancel(&placed()).await.unwrap();

    let requests = mutations(&server);
    assert_eq!(requests.len(), 1);
    assert_eq!(body_of(&requests[0])["orig_ord_no"], json!(NUMBER));
}

#[tokio::test]
async fn kiwoom_order_41_an_accepted_cancellation_is_just_ok() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [cancelled()]).await;

    let () = kiwoom.cancel(&placed()).await.unwrap();
}

#[tokio::test]
async fn kiwoom_order_43_a_cancellation_is_judged_without_reading_the_answer() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [Reply::json(200, r#"{"return_code":0}"#)]).await;
    kiwoom.cancel(&placed()).await.unwrap();

    let server = FakeServer::start().await;
    let kiwoom = client(&server, [refused(), cancelled()]).await;
    let error = kiwoom.cancel(&placed()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OrderRejected);
    assert!(error.order_definitely_not_placed());
    assert_eq!(mutations(&server).len(), 1);

    let server = FakeServer::start().await;
    let kiwoom = client(&server, [Reply::Close, cancelled()]).await;
    let error = kiwoom.cancel(&placed()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(error.order_sent_at().is_some());
    assert_eq!(mutations(&server).len(), 1);
}
