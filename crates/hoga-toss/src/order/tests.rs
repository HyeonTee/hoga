//! Tests for orders. `toss_order_N` in a name refers to `TOSS-ORDER-N` in the spec.
//!
//! The order IDs and figures are made up. Nothing here is sent to Toss Securities.

use std::time::Duration;

use hoga_core::jiff::Timestamp;
use hoga_core::rust_decimal::Decimal;
use hoga_core::{
    Amount, LiveReadOnly, LiveTrading, OrderKind, OrderRecord, Quantity, RateLimiter, RetryPolicy,
    Venue,
};
use serde_json::{Value, json};

use super::*;
use crate::account::AccountSeq;
use crate::client::tests::{issued, trader, viewer};
use crate::http::test_server::{FakeServer, Reply};
use crate::kst;
use crate::test_log::capture_log;
use hoga_transport::http::test_server::Received;

const ID: &str = "0d5QIHjmtksbsmM-hBRAgP-ExI8iodGm9fAR5txelPfnMM8XQ_swoJdwL5RpGWMo";
const NEW_ID: &str = "5nfzdqmzfnAw3LFXWHPRy0UNi7y_WZlphJh5hRIsi25-NIfm_GtQgXima5QD2hUz";
const SEQ: i64 = 7_654_321;

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn won(price: u32) -> Price {
    Price::from(price)
}

fn shares(quantity: u32) -> Quantity {
    Quantity::from(quantity)
}

fn limit_buy() -> Order {
    Order::buy(samsung(), shares(10))
        .limit(won(70_000))
        .unwrap()
}

fn placed() -> OrderRef {
    OrderRef::new(samsung(), ID, Routing::Smart).unwrap()
}

fn accepted_as(id: &str) -> Reply {
    Reply::json(
        200,
        &json!({"result": {"orderId": id, "clientOrderId": null}}).to_string(),
    )
}

fn refused(status: u16, code: &str) -> Reply {
    Reply::json(
        status,
        &json!({"error": {"requestId": "r", "code": code, "message": "거부되었습니다"}})
            .to_string(),
    )
}

/// An order as the list and the details show it.
fn wire(id: &str, status: &str, quantity: u32, filled: u32) -> Value {
    json!({
        "orderId": id,
        "symbol": "005930",
        "side": "BUY",
        "orderType": "LIMIT",
        "timeInForce": "DAY",
        "status": status,
        "price": "70000",
        "quantity": quantity.to_string(),
        "orderAmount": null,
        "currency": "KRW",
        "orderedAt": "2026-12-30T09:30:00.000+09:00",
        "canceledAt": null,
        "execution": {
            "filledQuantity": filled.to_string(),
            "averageFilledPrice": if filled == 0 { Value::Null } else { json!("69900") },
            "filledAmount": if filled == 0 { Value::Null } else { json!((u64::from(filled) * 69_900).to_string()) },
            "commission": null,
            "tax": null,
            "filledAt": null,
            "settlementDate": null
        }
    })
}

fn details(order: &Value) -> Reply {
    Reply::json(200, &json!({"result": order}).to_string())
}

fn page(orders: &[Value], next: Option<&str>) -> Reply {
    Reply::json(
        200,
        &json!({"result": {"orders": orders, "nextCursor": next, "hasNext": next.is_some()}})
            .to_string(),
    )
}

async fn trading(
    replies: impl IntoIterator<Item = Reply>,
) -> (FakeServer, TossAccount<LiveTrading>) {
    let server = FakeServer::start().await;
    server.script(std::iter::once(issued()).chain(replies));
    let toss = trader(&server)
        .rate_limiter(RateLimiter::unlimited())
        .retry(RetryPolicy::default().with_base_delay(Duration::from_millis(1)))
        .request_timeout(Duration::from_millis(300))
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let account = toss.account(AccountSeq::new(SEQ).unwrap());
    (server, account)
}

async fn viewing(
    replies: impl IntoIterator<Item = Reply>,
) -> (FakeServer, TossAccount<LiveReadOnly>) {
    let server = FakeServer::start().await;
    server.script(std::iter::once(issued()).chain(replies));
    let toss = viewer(&server)
        .rate_limiter(RateLimiter::unlimited())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let account = toss.account(AccountSeq::new(SEQ).unwrap());
    (server, account)
}

/// The requests after the token issuance.
fn sent(server: &FakeServer) -> Vec<Received> {
    server.requests().into_iter().skip(1).collect()
}

fn posts(server: &FakeServer) -> Vec<Received> {
    sent(server)
        .into_iter()
        .filter(|request| request.method == "POST")
        .collect()
}

fn body_of(request: &Received) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

fn assert_no_id(text: &str) {
    for id in [ID, NEW_ID, "0d5QIHjm", "5nfzdqmz"] {
        assert!(!text.contains(id), "an order ID was exposed: {text}");
    }
}

// ---- What can be ordered ----

#[tokio::test]
async fn toss_order_1_the_queries_work_without_order_permission() {
    let (_server, account) = viewing([page(&[], None), page(&[], None)]).await;

    assert!(account.orders().await.unwrap().is_empty());
}

#[tokio::test]
async fn toss_order_2_an_order_outside_the_scope_is_not_sent() {
    let (server, account) = trading([accepted_as(ID), accepted_as(NEW_ID)]).await;
    let on_krx = Order::buy(samsung(), shares(1))
        .limit(won(70_000))
        .unwrap()
        .on(Venue::Krx);
    let on_nxt = Order::sell(samsung(), shares(1))
        .market()
        .unwrap()
        .on(Venue::Nxt);

    for order in [on_krx, on_nxt] {
        let error = account.place(&order).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        assert!(error.order_definitely_not_placed());
    }
    assert!(posts(&server).is_empty());

    // No routing, and smart routing, are what Toss Securities does anyway.
    account.place(&limit_buy()).await.unwrap();
    account.place(&limit_buy().smart()).await.unwrap();
    assert_eq!(posts(&server).len(), 2);
}

#[tokio::test]
async fn toss_order_3_hoga_does_not_confirm_a_high_value_order() {
    let (server, account) = trading([refused(400, "confirm-high-value-required")]).await;
    let large = Order::buy(samsung(), shares(2_000))
        .limit(won(70_000))
        .unwrap();

    let error = account.place(&large).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(error.order_definitely_not_placed());
    let body = body_of(posts(&server).first().unwrap());
    assert!(body.get("confirmHighValueOrder").is_none());
}

#[tokio::test]
async fn toss_order_4_no_client_order_id_is_sent() {
    let (server, account) = trading([accepted_as(ID)]).await;

    account.place(&limit_buy()).await.unwrap();

    let request = posts(&server).pop().unwrap();
    assert!(body_of(&request).get("clientOrderId").is_none());
    assert!(!String::from_utf8_lossy(&request.body).contains("clientOrderId"));
}

#[tokio::test]
async fn toss_order_5_an_order_request_is_sent_once_whatever_happens() {
    for failure in [
        Reply::json(503, "busy"),
        refused(500, "internal-error"),
        refused(429, "rate-limit-exceeded"),
        refused(401, "expired-token"),
        Reply::Close,
        Reply::Stall,
    ] {
        let (server, account) = trading([failure, accepted_as(ID)]).await;

        account.place(&limit_buy()).await.unwrap_err();

        assert_eq!(posts(&server).len(), 1);
    }

    let (server, account) = trading([Reply::Close, accepted_as(ID)]).await;
    account.cancel(&placed()).await.unwrap_err();
    assert_eq!(posts(&server).len(), 1);

    let (server, account) = trading([
        details(&wire(ID, "PENDING", 10, 0)),
        Reply::Close,
        accepted_as(NEW_ID),
    ])
    .await;
    account.amend(&placed(), won(70_100)).await.unwrap_err();
    assert_eq!(posts(&server).len(), 1);
}

#[tokio::test]
async fn toss_order_6_a_dropped_order_still_reaches_the_server() {
    fn assert_send<T: Send>(_: &T) {}
    let (server, account) = trading([accepted_as(ID).after(Duration::from_millis(100))]).await;
    let order = limit_buy();
    let reference = placed();
    assert_send(&account.place(&order));
    assert_send(&account.amend(&reference, won(70_100)));
    assert_send(&account.cancel(&reference));

    let abandoned = tokio::time::timeout(Duration::from_millis(20), account.place(&order)).await;
    assert!(abandoned.is_err());
    tokio::time::sleep(Duration::from_millis(200)).await;

    assert_eq!(posts(&server).len(), 1);
}

#[tokio::test]
async fn toss_order_7_the_order_id_is_kept_whole() {
    let longest = "a".repeat(256);
    for id in [ID, "1", longest.as_str(), "a.b~c=d"] {
        let (_server, account) = trading([accepted_as(id)]).await;

        let order = account.place(&limit_buy()).await.unwrap();

        assert_eq!(order.number(), id);
    }
}

#[tokio::test]
async fn toss_order_8_a_reference_has_smart_routing_and_no_branch() {
    let (_server, account) = trading([accepted_as(ID)]).await;

    let order = account.place(&limit_buy()).await.unwrap();

    assert_eq!(order.routing(), Routing::Smart);
    assert_eq!(order.branch(), None);
    assert_eq!(order.symbol(), samsung());
}

#[tokio::test]
async fn toss_order_9_order_ids_are_not_logged_or_put_in_errors() {
    let (log, _guard) = capture_log();
    let (_server, account) = trading([
        accepted_as(ID),
        details(&wire(ID, "PENDING", 10, 0)),
        accepted_as(NEW_ID),
        refused(409, "already-filled"),
        refused(404, "order-not-found"),
    ])
    .await;

    let order = account.place(&limit_buy()).await.unwrap();
    let amended = account.amend(&order, won(70_100)).await.unwrap();
    let cancel = account.cancel(&amended).await.unwrap_err();
    let amend = account.amend(&order, won(70_200)).await.unwrap_err();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let text = log.text();
    assert!(text.contains("/api/v1/orders/{orderId}/modify"), "{text}");
    assert_no_id(&text);
    assert_no_id(&format!("{cancel} {cancel:?} {amend} {amend:?}"));
}

// ---- Placing ----

#[tokio::test]
async fn toss_order_20_place_sends_the_order_on_the_account() {
    let (log, _guard) = capture_log();
    let (server, account) = trading([accepted_as(ID), accepted_as(NEW_ID)]).await;
    let sell = Order::sell(samsung(), "3.00".parse().unwrap())
        .market()
        .unwrap();

    account.place(&limit_buy()).await.unwrap();
    account.place(&sell).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let requests = posts(&server);
    let first = requests.first().unwrap();
    assert_eq!(first.target, "/api/v1/orders");
    assert_eq!(first.header("x-tossinvest-account"), Some("7654321"));
    assert_eq!(first.header("content-type"), Some("application/json"));
    assert_eq!(
        body_of(first),
        json!({"symbol": "005930", "side": "BUY", "orderType": "LIMIT", "quantity": "10", "price": "70000"})
    );
    assert_eq!(
        body_of(requests.last().unwrap()),
        json!({"symbol": "005930", "side": "SELL", "orderType": "MARKET", "quantity": "3"})
    );
    let text = log.text();
    assert!(text.contains("group=\"ORDER\""), "{text}");
}

#[tokio::test]
async fn toss_order_21_a_limit_price_with_a_fraction_is_not_sent() {
    let (server, account) = trading([accepted_as(ID)]).await;
    let order = Order::buy(samsung(), shares(1))
        .limit("70000.5".parse().unwrap())
        .unwrap();

    let error = account.place(&order).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(error.order_definitely_not_placed());
    assert!(posts(&server).is_empty());
}

#[tokio::test]
async fn toss_order_22_the_answer_becomes_the_reference() {
    let (_server, account) = trading([accepted_as(ID)]).await;

    let order = account.place(&limit_buy()).await.unwrap();

    assert_eq!(order, placed());
}

#[tokio::test]
async fn toss_order_23_an_accepted_order_without_a_usable_id_is_of_unknown_outcome() {
    let too_long = "a".repeat(257);
    let bodies = [
        json!({"result": {}}),
        json!({"result": {"orderId": null}}),
        json!({"result": {"orderId": 12345}}),
        json!({"result": {"orderId": ""}}),
        json!({"result": {"orderId": too_long}}),
        json!({"result": {"orderId": "has a space"}}),
        json!({"result": []}),
        json!({}),
    ];
    for body in bodies {
        let before = Timestamp::now();
        let (_server, account) = trading([Reply::json(200, &body.to_string())]).await;

        let error = account.place(&limit_buy()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown, "{body}");
        assert!(!error.order_definitely_not_placed());
        assert!(error.order_sent_at().unwrap() >= before - Duration::from_secs(1));
    }
}

#[tokio::test]
async fn toss_order_24_a_refusal_keeps_the_brokers_code_and_is_not_placed() {
    let (_server, account) = trading([refused(422, "insufficient-buying-power")]).await;

    let error = account.place(&limit_buy()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::OrderRejected);
    assert!(error.order_definitely_not_placed());
    let broker = error.broker().unwrap();
    assert_eq!(broker.code(), "insufficient-buying-power");
    assert_eq!(broker.message(), "거부되었습니다");
}

#[tokio::test]
async fn toss_order_25_an_answer_that_cannot_be_judged_is_of_unknown_outcome() {
    for failure in [
        Reply::Stall,
        Reply::Close,
        Reply::json(200, "not json"),
        Reply::json(502, "<html>bad gateway</html>"),
        refused(500, "internal-error"),
        refused(503, "maintenance"),
    ] {
        let before = Timestamp::now();
        let (_server, account) = trading([failure]).await;

        let error = account.place(&limit_buy()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
        assert!(!error.order_definitely_not_placed());
        assert!(error.order_sent_at().unwrap() >= before - Duration::from_secs(1));
    }
}

#[tokio::test]
async fn toss_order_26_an_open_order_in_the_other_direction_is_a_rejection() {
    let (_server, account) = trading([refused(422, "opposite-pending-order-exists")]).await;

    let error = account.place(&limit_buy()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::OrderRejected);
    assert!(error.order_definitely_not_placed());
}

#[tokio::test]
async fn toss_order_27_an_account_not_set_to_consolidated_routing_is_a_rejection() {
    let (_server, account) = trading([refused(422, "investor-exchange-not-integrated")]).await;

    let error = account.place(&limit_buy()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::OrderRejected);
    assert_eq!(
        error.broker().unwrap().code(),
        "investor-exchange-not-integrated"
    );
}

#[tokio::test]
async fn toss_order_28_closed_order_hours_are_market_closed() {
    let (_server, account) = trading([refused(422, "order-hours-closed")]).await;

    let error = account.place(&limit_buy()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::MarketClosed);
    assert!(error.order_definitely_not_placed());
}

// ---- Amending ----

#[tokio::test]
async fn toss_order_30_an_amend_needs_a_whole_price_above_zero() {
    let (server, account) = trading([]).await;

    for price in [won(0), "70100.5".parse().unwrap()] {
        let error = account.amend(&placed(), price).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::InvalidRequest);
        assert!(error.order_definitely_not_placed());
    }
    assert!(sent(&server).is_empty());
}

#[tokio::test]
async fn toss_order_31_the_routing_of_a_reference_is_not_looked_at() {
    let (server, account) = trading([
        details(&wire(ID, "PENDING", 10, 0)),
        accepted_as(NEW_ID),
        accepted_as(NEW_ID),
    ])
    .await;
    let stored = OrderRef::new(samsung(), ID, Routing::Venue(Venue::Krx)).unwrap();

    account.amend(&stored, won(70_100)).await.unwrap();
    account.cancel(&stored).await.unwrap();

    assert_eq!(posts(&server).len(), 2);
    // A number that is empty or longer than 256 bytes cannot be put in a reference at all.
    assert!(OrderRef::new(samsung(), "", Routing::Smart).is_err());
    assert!(OrderRef::new(samsung(), &"a".repeat(257), Routing::Smart).is_err());
}

#[tokio::test]
async fn toss_order_32_an_amend_reads_the_order_first_and_sends_nothing_if_that_fails() {
    let (log, _guard) = capture_log();
    let (server, account) =
        trading([details(&wire(ID, "PENDING", 10, 0)), accepted_as(NEW_ID)]).await;
    account.amend(&placed(), won(70_100)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let requests = sent(&server);
    let read = requests.first().unwrap();
    assert_eq!(read.method, "GET");
    assert_eq!(read.target, format!("/api/v1/orders/{ID}"));
    assert_eq!(read.header("x-tossinvest-account"), Some("7654321"));
    assert!(log.text().contains("group=\"ORDER_HISTORY\""));

    for (failure, kind) in [
        (refused(404, "order-not-found"), ErrorKind::NotFound),
        (
            Reply::json(200, r#"{"result":{"quantity":"ten"}}"#),
            ErrorKind::Decode,
        ),
        (Reply::json(200, "not json"), ErrorKind::Decode),
    ] {
        let (server, account) = trading([failure, accepted_as(NEW_ID)]).await;

        let error = account.amend(&placed(), won(70_100)).await.unwrap_err();

        assert_eq!(error.kind(), kind);
        assert!(error.order_definitely_not_placed());
        assert!(posts(&server).is_empty());
    }
}

#[tokio::test]
async fn toss_order_33_the_quantity_sent_is_what_is_left() {
    let (server, account) = trading([
        details(&wire(ID, "PARTIAL_FILLED", 10, 4)),
        accepted_as(NEW_ID),
    ])
    .await;
    account.amend(&placed(), won(70_100)).await.unwrap();
    assert_eq!(
        body_of(posts(&server).first().unwrap())["quantity"],
        json!("6")
    );

    for (quantity, filled) in [(10, 10), (10, 11)] {
        let (server, account) = trading([
            details(&wire(ID, "FILLED", quantity, filled)),
            accepted_as(NEW_ID),
        ])
        .await;

        let error = account.amend(&placed(), won(70_100)).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::OrderRejected);
        assert!(error.order_definitely_not_placed());
        assert!(posts(&server).is_empty());
    }
}

#[tokio::test]
async fn toss_order_34_the_amend_is_a_limit_order_for_the_new_price() {
    let (log, _guard) = capture_log();
    let (server, account) =
        trading([details(&wire(ID, "PENDING", 10, 0)), accepted_as(NEW_ID)]).await;

    account
        .amend(&placed(), "70100.00".parse().unwrap())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let requests = posts(&server);
    assert_eq!(requests.len(), 1);
    let amend = requests.first().unwrap();
    assert_eq!(amend.target, format!("/api/v1/orders/{ID}/modify"));
    assert_eq!(amend.header("x-tossinvest-account"), Some("7654321"));
    assert_eq!(
        body_of(amend),
        json!({"orderType": "LIMIT", "quantity": "10", "price": "70100"})
    );
    assert!(log.text().contains("group=\"ORDER\""));
}

#[tokio::test]
async fn toss_order_35_the_answer_of_an_amend_is_the_new_reference() {
    let (_server, account) =
        trading([details(&wire(ID, "PENDING", 10, 0)), accepted_as(NEW_ID)]).await;

    let amended = account.amend(&placed(), won(70_100)).await.unwrap();

    assert_eq!(
        amended,
        OrderRef::new(samsung(), NEW_ID, Routing::Smart).unwrap()
    );
    assert_ne!(amended, placed());
}

#[tokio::test]
async fn toss_order_36_an_order_filled_after_the_read_is_the_brokers_to_answer() {
    let (server, account) = trading([
        details(&wire(ID, "PENDING", 10, 0)),
        refused(409, "already-filled"),
    ])
    .await;

    let error = account.amend(&placed(), won(70_100)).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::OrderRejected);
    assert_eq!(error.broker().unwrap().code(), "already-filled");
    // One read, one amend, and nothing after the refusal.
    assert_eq!(sent(&server).len(), 2);
}

#[tokio::test]
async fn toss_order_37_an_amend_fails_as_an_order_does() {
    for (answer, kind, placed_unknown) in [
        (
            Reply::json(200, r#"{"result":{}}"#),
            ErrorKind::OrderOutcomeUnknown,
            true,
        ),
        (Reply::Close, ErrorKind::OrderOutcomeUnknown, true),
        (
            refused(500, "internal-error"),
            ErrorKind::OrderOutcomeUnknown,
            true,
        ),
        (
            refused(422, "order-hours-closed"),
            ErrorKind::MarketClosed,
            false,
        ),
        (
            refused(422, "modify-restricted"),
            ErrorKind::OrderRejected,
            false,
        ),
    ] {
        let (_server, account) = trading([details(&wire(ID, "PENDING", 10, 0)), answer]).await;

        let error = account.amend(&placed(), won(70_100)).await.unwrap_err();

        assert_eq!(error.kind(), kind);
        assert_eq!(error.order_definitely_not_placed(), !placed_unknown);
        assert_eq!(error.order_sent_at().is_some(), placed_unknown);
    }
}

// ---- Cancelling ----

#[tokio::test]
async fn toss_order_40_cancel_sends_one_request_with_an_empty_body() {
    let (log, _guard) = capture_log();
    let (server, account) = trading([accepted_as(NEW_ID)]).await;

    account.cancel(&placed()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let requests = sent(&server);
    assert_eq!(requests.len(), 1);
    let cancel = requests.first().unwrap();
    assert_eq!(cancel.method, "POST");
    assert_eq!(cancel.target, format!("/api/v1/orders/{ID}/cancel"));
    assert_eq!(cancel.header("x-tossinvest-account"), Some("7654321"));
    assert_eq!(body_of(cancel), json!({}));
    assert!(log.text().contains("group=\"ORDER\""));
}

#[tokio::test]
async fn toss_order_41_an_id_is_sent_as_one_path_segment() {
    let (server, account) = trading([accepted_as(NEW_ID)]).await;
    let odd = OrderRef::new(samsung(), "a/b?c#d", Routing::Smart).unwrap();

    account.cancel(&odd).await.unwrap();

    let requests = posts(&server);
    assert_eq!(
        requests.first().unwrap().target,
        "/api/v1/orders/a%2Fb%3Fc%23d/cancel"
    );

    let (server, account) = trading([accepted_as(NEW_ID)]).await;
    let dots = OrderRef::new(samsung(), "..", Routing::Smart).unwrap();
    let error = account.cancel(&dots).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(error.order_definitely_not_placed());
    assert!(posts(&server).is_empty());
}

#[tokio::test]
async fn toss_order_42_an_accepted_cancel_returns_nothing() {
    for body in [
        json!({"result": {"orderId": NEW_ID}}),
        json!({"result": {}}),
        json!({"result": null}),
    ] {
        let (_server, account) = trading([Reply::json(200, &body.to_string())]).await;

        account.cancel(&placed()).await.unwrap();
    }
}

#[tokio::test]
async fn toss_order_43_a_refused_cancel_is_classified() {
    for (status, code, kind) in [
        (409, "already-filled", ErrorKind::OrderRejected),
        (409, "already-canceled", ErrorKind::OrderRejected),
        (409, "already-modified", ErrorKind::OrderRejected),
        (409, "already-rejected", ErrorKind::OrderRejected),
        (409, "already-processing", ErrorKind::OrderRejected),
        (422, "cancel-restricted", ErrorKind::OrderRejected),
        (404, "order-not-found", ErrorKind::NotFound),
    ] {
        let (_server, account) = trading([refused(status, code)]).await;

        let error = account.cancel(&placed()).await.unwrap_err();

        assert_eq!(error.kind(), kind, "{code}");
        assert!(error.order_definitely_not_placed(), "{code}");
        assert_eq!(error.broker().unwrap().code(), code);
    }
}

#[tokio::test]
async fn toss_order_44_a_cancel_fails_as_an_order_does() {
    for (answer, kind) in [
        (Reply::Close, ErrorKind::OrderOutcomeUnknown),
        (Reply::Stall, ErrorKind::OrderOutcomeUnknown),
        (
            refused(500, "internal-error"),
            ErrorKind::OrderOutcomeUnknown,
        ),
        (refused(422, "order-hours-closed"), ErrorKind::MarketClosed),
    ] {
        let (_server, account) = trading([answer]).await;

        let error = account.cancel(&placed()).await.unwrap_err();

        assert_eq!(error.kind(), kind);
        assert_eq!(
            error.order_sent_at().is_some(),
            kind == ErrorKind::OrderOutcomeUnknown
        );
    }
}

// ---- Today's orders ----

#[tokio::test]
async fn toss_order_50_today_is_asked_for_open_and_closed_orders() {
    let (log, _guard) = capture_log();
    let before = kst::date_of(Timestamp::now());
    let (server, account) = viewing([page(&[], None), page(&[], None)]).await;

    account.orders().await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let after = kst::date_of(Timestamp::now());

    let requests = sent(&server);
    let targets: Vec<&str> = requests
        .iter()
        .map(|request| request.target.as_str())
        .collect();
    // The date is read once; around midnight it is either side, the same in both requests.
    let expected = |day: hoga_core::jiff::civil::Date| {
        vec![
            format!("/api/v1/orders?status=OPEN&from={day}&to={day}"),
            format!("/api/v1/orders?status=CLOSED&from={day}&to={day}&limit=100"),
        ]
    };
    assert!(
        targets == expected(before) || targets == expected(after),
        "{targets:?}"
    );
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert_eq!(request.header("x-tossinvest-account"), Some("7654321"));
    }
    assert!(log.text().contains("group=\"ORDER_HISTORY\""));
}

#[tokio::test]
async fn toss_order_51_closed_orders_are_read_page_by_page() {
    let (server, account) = viewing([
        page(&[], None),
        page(&[wire("closed-1", "FILLED", 1, 1)], Some("cursor one+/=")),
        page(&[wire("closed-2", "CANCELED", 1, 0)], Some("cursor-two")),
        page(&[wire("closed-3", "FILLED", 1, 1)], None),
    ])
    .await;

    let records = account.orders().await.unwrap();

    assert_eq!(records.len(), 3);
    let requests = sent(&server);
    assert_eq!(requests.len(), 4);
    assert!(
        requests[2]
            .target
            .ends_with("&limit=100&cursor=cursor+one%2B%2F%3D")
    );
    assert!(requests[3].target.ends_with("&limit=100&cursor=cursor-two"));

    // A next page without a cursor, or an unreadable flag.
    for result in [
        json!({"orders": [], "nextCursor": null, "hasNext": true}),
        json!({"orders": [], "nextCursor": "", "hasNext": true}),
        json!({"orders": [], "nextCursor": "c"}),
        json!({"orders": [], "nextCursor": "c", "hasNext": "true"}),
    ] {
        let (_server, account) = viewing([
            page(&[], None),
            Reply::json(200, &json!({"result": result}).to_string()),
        ])
        .await;
        let error = account.orders().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Decode, "{result}");
    }
}

#[tokio::test]
async fn toss_order_51_a_call_reads_at_most_100_pages() {
    let pages = (0..101).map(|_| page(&[], Some("again")));
    let (server, account) = viewing(std::iter::once(page(&[], None)).chain(pages)).await;

    let error = account.orders().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert_eq!(sent(&server).len(), 101);
}

#[tokio::test]
async fn toss_order_52_dollar_orders_are_left_out_and_a_shared_order_comes_once() {
    let mut dollars = wire("us-order", "PENDING", 1, 0);
    dollars["currency"] = "USD".into();
    dollars["symbol"] = "AAPL".into();
    dollars["price"] = "190.25".into();
    let (_server, account) = viewing([
        page(&[dollars, wire(ID, "PENDING", 10, 0)], None),
        // It was filled between the two queries.
        page(&[wire(ID, "FILLED", 10, 10)], None),
    ])
    .await;

    let records = account.orders().await.unwrap();

    assert_eq!(records.len(), 1);
    let record = records.first().unwrap();
    assert_eq!(record.order.number(), ID);
    assert_eq!(record.filled_quantity, shares(10));
    assert_eq!(record.remaining_quantity, shares(0));
}

#[tokio::test]
async fn toss_order_53_the_result_is_oldest_first() {
    let at = |id: &str, time: &str| {
        let mut order = wire(id, "PENDING", 1, 0);
        order["orderedAt"] = time.into();
        order
    };
    let (_server, account) = viewing([
        page(
            &[
                at("open-late", "2026-12-30T10:00:00.000+09:00"),
                at("open-same", "2026-12-30T09:30:00.000+09:00"),
            ],
            None,
        ),
        page(
            &[
                at("closed-same", "2026-12-30T09:30:00.000+09:00"),
                at("closed-early", "2026-12-30T09:00:00.000+09:00"),
            ],
            None,
        ),
    ])
    .await;

    let records = account.orders().await.unwrap();

    let ids: Vec<_> = records.iter().map(|record| record.order.number()).collect();
    assert_eq!(
        ids,
        ["closed-early", "open-same", "closed-same", "open-late"]
    );
}

#[tokio::test]
async fn toss_order_54_an_order_becomes_a_record() {
    let mut market = wire("market-sell", "PENDING", 5, 0);
    market["side"] = "SELL".into();
    market["orderType"] = "MARKET".into();
    market["price"] = Value::Null;
    let (_server, account) = viewing([
        page(&[wire(ID, "PARTIAL_FILLED", 10, 4), market], None),
        page(
            &[
                wire("replaced", "REPLACED", 10, 0),
                wire("cancel-refused", "CANCEL_REJECTED", 10, 0),
                wire("amend-refused", "REPLACE_REJECTED", 10, 0),
                wire("filled", "FILLED", 10, 10),
            ],
            None,
        ),
    ])
    .await;

    let records = account.orders().await.unwrap();

    let find = |id: &str| -> &OrderRecord {
        records
            .iter()
            .find(|record| record.order.number() == id)
            .unwrap()
    };
    let partial = find(ID);
    assert_eq!(
        partial,
        &OrderRecord::new(
            placed(),
            OrderKind::New,
            None,
            kst::instant("2026-12-30T09:30:00+09:00").unwrap(),
            samsung(),
            Side::Buy,
            shares(10),
            Some(won(70_000)),
            shares(4),
            Some(won(69_900)),
            shares(6),
        )
        .with_filled_amount(Amount::new(Decimal::from(279_600)))
    );
    assert_eq!(partial.name, None);
    assert_eq!(partial.canceled_quantity, None);
    assert_eq!(partial.rejected_quantity, None);

    let market = find("market-sell");
    assert_eq!(market.side, Side::Sell);
    assert_eq!(market.price, None);
    assert_eq!(market.average_fill_price, None);
    assert_eq!(market.filled_amount, None);
    assert_eq!(market.remaining_quantity, shares(5));

    assert_eq!(find("replaced").kind, OrderKind::New);
    assert_eq!(find("replaced").remaining_quantity, shares(0));
    assert_eq!(find("cancel-refused").kind, OrderKind::Cancel);
    assert_eq!(find("amend-refused").kind, OrderKind::Amend);
    assert_eq!(find("cancel-refused").original, None);
    assert_eq!(find("filled").remaining_quantity, shares(0));

    for status in ["PENDING_CANCEL", "PENDING_REPLACE"] {
        let (_server, account) =
            viewing([page(&[wire(ID, status, 10, 3)], None), page(&[], None)]).await;
        let records = account.orders().await.unwrap();
        assert_eq!(records.first().unwrap().remaining_quantity, shares(7));
    }
}

#[tokio::test]
async fn toss_order_55_values_added_later_do_not_fail_the_list() {
    let mut later = wire(ID, "A_STATUS_ADDED_LATER", 10, 2);
    later["orderType"] = "STOP".into();
    later["timeInForce"] = "GTC".into();
    let (_server, account) = viewing([page(&[later], None), page(&[], None)]).await;

    let records = account.orders().await.unwrap();

    let record = records.first().unwrap();
    assert_eq!(record.kind, OrderKind::New);
    assert_eq!(record.remaining_quantity, shares(0));

    let mut sideways = wire(ID, "PENDING", 10, 0);
    sideways["side"] = "SHORT".into();
    let (_server, account) = viewing([page(&[sideways], None), page(&[], None)]).await;
    let error = account.orders().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("side"), "{error}");
}

#[tokio::test]
async fn toss_order_56_a_field_that_cannot_be_read_is_a_decode_error() {
    type Edit = fn(&mut Value);
    let cases: [(Edit, &str); 13] = [
        (|order| order["orderId"] = Value::Null, "orderId"),
        (|order| order["orderId"] = "has a space".into(), "orderId"),
        (|order| order["symbol"] = "not a code".into(), "symbol"),
        (|order| order["status"] = 1.into(), "status"),
        (|order| order["currency"] = Value::Null, "currency"),
        (|order| order["price"] = 70_000.into(), "price"),
        (|order| order["quantity"] = "1.5".into(), "quantity"),
        (
            |order| order["orderedAt"] = "2026-12-30 09:30:00".into(),
            "orderedAt",
        ),
        (
            |order| order["execution"] = Value::Null,
            "execution.filledQuantity",
        ),
        (
            |order| order["execution"]["filledQuantity"] = "-1".into(),
            "execution.filledQuantity",
        ),
        // More filled than ordered, on an order that is still open.
        (
            |order| order["execution"]["filledQuantity"] = "11".into(),
            "execution.filledQuantity",
        ),
        (
            |order| order["execution"]["averageFilledPrice"] = "-1".into(),
            "execution.averageFilledPrice",
        ),
        (
            |order| order["execution"]["filledAmount"] = 279_600.into(),
            "execution.filledAmount",
        ),
    ];

    for (edit, field) in cases {
        let mut broken = wire(ID, "PARTIAL_FILLED", 10, 4);
        edit(&mut broken);
        // A good order comes first: nothing is returned in part.
        let (_server, account) = viewing([
            page(&[wire("good", "PENDING", 1, 0), broken], None),
            page(&[], None),
        ])
        .await;

        let error = account.orders().await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{field}");
        let shown = format!("{error} {error:?}");
        assert!(shown.contains(field), "{field} is not named: {shown}");
        assert_no_id(&shown);
        for value in ["70000", "279600", "005930"] {
            assert!(!shown.contains(value), "{value} was exposed: {shown}");
        }
    }

    let (_server, account) = viewing([Reply::json(200, r#"{"result":{"hasNext":false}}"#)]).await;
    assert_eq!(
        account.orders().await.unwrap_err().kind(),
        ErrorKind::Decode
    );
}

#[tokio::test]
async fn toss_order_57_the_fee_the_tax_and_the_settlement_are_not_read() {
    let mut order = wire(ID, "FILLED", 10, 10);
    order["execution"]["commission"] = json!({"unexpected": true});
    order["execution"]["tax"] = "not a number".into();
    order["execution"]["settlementDate"] = 20_261_230.into();
    order["execution"]["filledAt"] = "whenever".into();
    order["canceledAt"] = 0.into();
    order["orderAmount"] = "x".into();
    order["added"] = "later".into();
    let (_server, account) = viewing([page(&[], None), page(&[order], None)]).await;

    assert_eq!(account.orders().await.unwrap().len(), 1);
}

#[tokio::test]
async fn toss_order_58_orders_of_other_clients_are_in_the_list() {
    // An order hoga did not place is a record like any other: the list is the account's.
    let (_server, account) = viewing([
        page(&[wire("placed-in-the-app", "PENDING", 3, 0)], None),
        page(&[], None),
    ])
    .await;

    let records = account.orders().await.unwrap();

    assert_eq!(records.first().unwrap().order.number(), "placed-in-the-app");
}

#[tokio::test]
async fn toss_order_59_nothing_of_the_answers_is_logged() {
    let (log, _guard) = capture_log();
    let (_server, account) = viewing([
        page(&[wire(ID, "PARTIAL_FILLED", 10, 4)], None),
        page(&[wire(NEW_ID, "FILLED", 10, 10)], Some("the-cursor-value")),
        page(&[], None),
    ])
    .await;

    account.orders().await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let text = log.text();
    assert!(text.contains("toss_http"), "{text}");
    assert_no_id(&text);
    for value in [
        "70000",
        "69900",
        "279600",
        "005930",
        "the-cursor-value",
        "7654321",
    ] {
        assert!(!text.contains(value), "{value} was logged: {text}");
    }
}

// ---- Looking for an order ----

fn at(id: &str, time: &str, edit: fn(&mut Value)) -> Value {
    let mut order = wire(id, "PENDING", 10, 0);
    order["orderedAt"] = time.into();
    edit(&mut order);
    order
}

#[tokio::test]
async fn toss_order_60_candidates_have_the_same_terms_and_are_recent_enough() {
    let since = kst::instant("2026-12-30T09:30:00+09:00").unwrap();
    let (_server, account) = viewing([
        page(
            &[
                at("same", "2026-12-30T09:30:01.000+09:00", |_| {}),
                at("within-the-margin", "2026-12-30T09:29:00.000+09:00", |_| {}),
                at("too-early", "2026-12-30T09:28:59.000+09:00", |_| {}),
                at("other-symbol", "2026-12-30T09:30:01.000+09:00", |o| {
                    o["symbol"] = "000660".into()
                }),
                at("other-side", "2026-12-30T09:30:01.000+09:00", |o| {
                    o["side"] = "SELL".into()
                }),
                at("other-quantity", "2026-12-30T09:30:01.000+09:00", |o| {
                    o["quantity"] = "11".into()
                }),
                at("other-price", "2026-12-30T09:30:01.000+09:00", |o| {
                    o["price"] = "70100".into()
                }),
                at("market", "2026-12-30T09:30:01.000+09:00", |o| {
                    o["price"] = Value::Null
                }),
            ],
            None,
        ),
        page(
            &[at("refused-cancel", "2026-12-30T09:30:02.000+09:00", |o| {
                o["status"] = "CANCEL_REJECTED".into();
            })],
            None,
        ),
    ])
    .await;

    let candidates = account.find_orders(&limit_buy(), since).await.unwrap();

    let ids: Vec<_> = candidates
        .iter()
        .map(|record| record.order.number())
        .collect();
    assert_eq!(ids, ["within-the-margin", "same"]);
}

#[tokio::test]
async fn toss_order_60_a_market_order_is_looked_for_without_a_price() {
    let since = kst::instant("2026-12-30T09:30:00+09:00").unwrap();
    let (_server, account) = viewing([
        page(
            &[
                at("limit", "2026-12-30T09:30:01.000+09:00", |_| {}),
                at("market", "2026-12-30T09:30:01.000+09:00", |o| {
                    o["price"] = Value::Null
                }),
            ],
            None,
        ),
        page(&[], None),
    ])
    .await;
    let order = Order::buy(samsung(), shares(10)).market().unwrap();

    let candidates = account.find_orders(&order, since).await.unwrap();

    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates.first().unwrap().order.number(), "market");
}

#[tokio::test]
async fn toss_order_61_the_routing_is_not_compared() {
    let since = kst::instant("2026-12-30T09:30:00+09:00").unwrap();
    for order in [limit_buy(), limit_buy().smart(), limit_buy().on(Venue::Krx)] {
        let (_server, account) = viewing([
            page(&[at("same", "2026-12-30T09:30:01.000+09:00", |_| {})], None),
            page(&[], None),
        ])
        .await;

        assert_eq!(account.find_orders(&order, since).await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn toss_order_62_there_may_be_no_candidate_or_several() {
    let since = kst::instant("2026-12-30T09:30:00+09:00").unwrap();
    let (_server, account) = viewing([
        page(&[], None),
        page(&[], None),
        page(
            &[
                at("first", "2026-12-30T09:30:01.000+09:00", |_| {}),
                at("second", "2026-12-30T09:30:02.000+09:00", |_| {}),
            ],
            None,
        ),
        page(&[], None),
    ])
    .await;

    assert!(
        account
            .find_orders(&limit_buy(), since)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        account
            .find_orders(&limit_buy(), since)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn toss_order_63_the_search_fails_as_the_list_does() {
    let (_server, account) = viewing([refused(404, "account-not-found")]).await;

    let error = account
        .find_orders(&limit_buy(), Timestamp::now())
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn toss_http_69_hogas_own_calls_expect_a_result() {
    let empty = || Reply::json(204, "");
    let (_server, account) = trading([empty(), empty(), empty()]).await;

    let place = account.place(&limit_buy()).await.unwrap_err();
    let read = account.orders().await.unwrap_err();
    account.cancel(&placed()).await.unwrap();

    // The order was accepted and its ID is not known.
    assert_eq!(place.kind(), ErrorKind::OrderOutcomeUnknown);
    assert_eq!(read.kind(), ErrorKind::Decode);
}
