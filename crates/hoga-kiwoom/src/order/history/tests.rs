//! Tests for today's orders. `kiwoom_order_N` in a test name refers to `KIWOOM-ORDER-N` in the
//! spec.
//!
//! The fixtures follow responses received from the paper server on 2026-12-23. The order
//! numbers are made up.

use hoga_core::jiff::civil::Time;
use hoga_core::jiff::tz;
use hoga_core::{
    LiveReadOnly, LiveTrading, Order, OrderKind, OrderRecord, Paper, Quantity, RateLimiter,
    Routing, Symbol, Venue,
};
use serde_json::{Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Received, Reply};
use crate::test_log::capture_log;

const NEXT_KEY: &str = "0000000000000000000000000000000000000001";

/// A market buy that was filled, as measured.
fn market_buy() -> Value {
    json!({
        "ord_no": "0057751",
        "stk_cd": "A005930",
        "trde_tp": "시장가",
        "crd_tp": "보통매매",
        "ord_qty": "0000000001",
        "ord_uv": "0000000000",
        "cnfm_qty": "0000000001",
        "acpt_tp": "주문완료",
        "rsrv_tp": "",
        "ord_tm": "09:37:37",
        "ori_ord": "0000000",
        "stk_nm": "삼성전자",
        "io_tp_nm": "현금매수",
        "loan_dt": "",
        "cntr_qty": "0000000001",
        "cntr_uv": "0000185250",
        "ord_remnq": "0000000000",
        "comm_ord_tp": "모의투자",
        "mdfy_cncl": "일반",
        "cnfm_tm": "09:37:37",
        "dmst_stex_tp": "KRX",
        "cond_uv": "0000000000"
    })
}

/// A limit buy that is still open, as measured.
fn limit_buy() -> Value {
    let mut row = market_buy();
    for (name, value) in [
        ("ord_no", "0194428"),
        ("trde_tp", "보통가"),
        ("ord_uv", "0000160000"),
        ("ord_tm", "14:18:13"),
        ("cntr_qty", "0000000000"),
        ("cntr_uv", "0000000000"),
        ("ord_remnq", "0000000001"),
    ] {
        row = with(row, name, json!(value));
    }
    row
}

/// The amendment of that order, as measured.
fn amendment() -> Value {
    let mut row = limit_buy();
    for (name, value) in [
        ("ord_no", "0194466"),
        ("ord_uv", "0000160100"),
        ("ord_tm", "14:18:22"),
        ("ori_ord", "0194428"),
        ("mdfy_cncl", "정정"),
    ] {
        row = with(row, name, json!(value));
    }
    row
}

/// The cancellation of the amended order, as measured.
fn cancellation() -> Value {
    let mut row = limit_buy();
    for (name, value) in [
        ("ord_no", "0194530"),
        ("ord_uv", "0000000000"),
        ("ord_tm", "14:18:33"),
        ("ori_ord", "0194466"),
        ("ord_remnq", "0000000000"),
        ("mdfy_cncl", "취소"),
    ] {
        row = with(row, name, json!(value));
    }
    row
}

/// A market sell that was filled, as measured.
fn market_sell() -> Value {
    let mut row = market_buy();
    for (name, value) in [
        ("ord_no", "0194669"),
        ("ord_tm", "14:18:51"),
        ("io_tp_nm", "현금매도"),
        ("cntr_uv", "0000180800"),
    ] {
        row = with(row, name, json!(value));
    }
    row
}

fn with(mut object: Value, name: &str, value: Value) -> Value {
    object
        .as_object_mut()
        .unwrap()
        .insert(name.to_owned(), value);
    object
}

fn without(mut object: Value, name: &str) -> Value {
    object.as_object_mut().unwrap().remove(name);
    object
}

fn history(rows: &[Value]) -> Reply {
    Reply::json(
        200,
        &json!({
            "acnt_ord_cntr_prps_dtl": rows,
            "return_code": 0,
            "return_msg": "모의투자 조회완료"
        })
        .to_string(),
    )
}

fn more(reply: Reply, key: &str) -> Reply {
    reply
        .with_header("cont-yn", "Y")
        .with_header("next-key", key)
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

/// The requests the fake server received, without the token issuance.
fn requests(server: &FakeServer) -> Vec<Received> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.target != "/oauth2/token")
        .collect()
}

fn sent(request: &Received) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

async fn listed(rows: &[Value]) -> Result<Vec<OrderRecord>> {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [history(rows)]).await;
    kiwoom.orders().await
}

async fn one(row: Value) -> OrderRecord {
    let text = row.to_string();
    let mut records = listed(&[row]).await.expect(&text);
    assert_eq!(records.len(), 1);
    records.remove(0)
}

fn assert_names(error: &Error, field: &str) {
    assert_eq!(error.kind(), ErrorKind::Decode);
    let message = error.to_string();
    assert!(message.contains("order history response"), "{message}");
    assert!(message.contains(&format!("`{field}`")), "{message}");
}

/// The time of day in Korea at an instant.
fn time_of(at: Timestamp) -> Time {
    tz::offset(9).to_datetime(at).time()
}

/// Noon today in Korean time, the send time the tests of `find_orders` use.
///
/// A row carries a time without a date and is read as today's, so a time taken from the clock
/// would put "two minutes ago" on the wrong day in the first minutes after midnight.
fn noon() -> Timestamp {
    kst::on(kst::today(Timestamp::now()), "12:00:00").unwrap()
}

/// A limit buy row placed at the given instant.
fn limit_buy_at(at: Timestamp) -> Value {
    let time = time_of(at);
    let text = format!(
        "{:02}:{:02}:{:02}",
        time.hour(),
        time.minute(),
        time.second()
    );
    with(limit_buy(), "ord_tm", json!(text))
}

fn order() -> Order {
    Order::buy(Symbol::kr("005930").unwrap(), Quantity::from(1_u32))
        .limit(Price::from(160_000_u32))
        .unwrap()
}

#[test]
fn kiwoom_order_50_every_mode_can_list_orders_and_kiwoom_order_64_find_them() {
    fn check<M: Mode>(kiwoom: &Kiwoom<M>, order: &Order) {
        drop(kiwoom.orders());
        drop(kiwoom.find_orders(order, Timestamp::UNIX_EPOCH));
    }

    // Compiling is passing. All three modes have the methods.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kiwoom_order_50_orders_come_in_the_order_the_broker_gives() {
    let records = listed(&[market_sell(), cancellation(), amendment(), limit_buy()])
        .await
        .unwrap();

    let numbers: Vec<&str> = records.iter().map(|record| record.order.number()).collect();
    assert_eq!(numbers, ["0194669", "0194530", "0194466", "0194428"]);
}

#[tokio::test]
async fn kiwoom_order_51_the_request_asks_for_todays_stock_orders_newest_first() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [history(&[])]).await;
    let before = kst::today(Timestamp::now());

    kiwoom.orders().await.unwrap();

    let after = kst::today(Timestamp::now());
    let requests = requests(&server);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].target, "/api/dostk/acnt");
    assert_eq!(requests[0].header("api-id"), Some("kt00007"));
    assert_eq!(requests[0].header("cont-yn"), None);
    let body = sent(&requests[0]);
    let date = body["ord_dt"].as_str().unwrap();
    assert!(
        [before, after]
            .map(|day| kst::compact(day).unwrap())
            .contains(&date.to_owned()),
        "{date}"
    );
    assert_eq!(
        without(body, "ord_dt"),
        json!({
            "qry_tp": "2",
            "stk_bond_tp": "1",
            "sell_tp": "0",
            "stk_cd": "",
            "fr_ord_no": "",
            "dmst_stex_tp": "%"
        })
    );
}

#[tokio::test]
async fn kiwoom_order_52_pages_are_followed_and_a_query_is_retried() {
    let server = FakeServer::start().await;
    server.script([
        issued(),
        Reply::json(503, "busy"),
        more(history(&[market_sell()]), NEXT_KEY),
        history(&[limit_buy()])
            .with_header("cont-yn", "N")
            .with_header("next-key", ""),
    ]);
    let kiwoom = paper(&server)
        .rate_limiter(RateLimiter::unlimited())
        .retry(
            RetryPolicy::default()
                .with_base_delay(std::time::Duration::from_millis(1))
                .with_max_delay(std::time::Duration::from_millis(1)),
        )
        .token_in_memory()
        .build()
        .await
        .unwrap();

    let records = kiwoom.orders().await.unwrap();

    assert_eq!(records.len(), 2);
    let requests = requests(&server);
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[2].header("cont-yn"), Some("Y"));
    assert_eq!(requests[2].header("next-key"), Some(NEXT_KEY));
    assert_eq!(sent(&requests[2]), sent(&requests[1]));
}

#[tokio::test]
async fn kiwoom_order_52_a_history_that_never_finishes_or_does_not_advance_is_an_error() {
    let server = FakeServer::start().await;
    let endless = (0..120).map(|page| more(history(&[limit_buy()]), &format!("{page:040}")));
    let kiwoom = client(&server, endless).await;
    let error = kiwoom.orders().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("100 requests"), "{error}");
    assert_eq!(requests(&server).len(), 100);

    let server = FakeServer::start().await;
    let stuck = (0..5).map(|_| more(history(&[limit_buy()]), NEXT_KEY));
    let kiwoom = client(&server, stuck).await;
    let error = kiwoom.orders().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
    assert_eq!(requests(&server).len(), 2);
}

#[tokio::test]
async fn kiwoom_order_53_the_measured_rows_become_records() {
    let buy = one(market_buy()).await;
    assert_eq!(buy.order.number(), "0057751");
    assert_eq!(buy.order.symbol(), Symbol::kr("005930").unwrap());
    assert_eq!(buy.kind, OrderKind::New);
    assert_eq!(buy.original, None);
    assert_eq!(time_of(buy.ordered_at), Time::constant(9, 37, 37, 0));
    assert_eq!(buy.symbol, Symbol::kr("005930").unwrap());
    assert_eq!(buy.name.as_deref(), Some("삼성전자"));
    assert_eq!(buy.side, Side::Buy);
    assert_eq!(buy.quantity, Quantity::from(1_u32));
    assert_eq!(buy.price, None);
    assert_eq!(buy.filled_quantity, Quantity::from(1_u32));
    assert_eq!(buy.average_fill_price, Some(Price::from(185_250_u32)));
    assert_eq!(buy.remaining_quantity, Quantity::from(0_u32));

    let open = one(limit_buy()).await;
    assert_eq!(open.price, Some(Price::from(160_000_u32)));
    assert_eq!(open.filled_quantity, Quantity::from(0_u32));
    assert_eq!(open.average_fill_price, None);
    assert_eq!(open.remaining_quantity, Quantity::from(1_u32));

    let sell = one(market_sell()).await;
    assert_eq!(sell.side, Side::Sell);
    assert_eq!(sell.average_fill_price, Some(Price::from(180_800_u32)));
}

#[tokio::test]
async fn kiwoom_order_53_the_time_is_read_on_the_date_that_was_asked_for() {
    let before = kst::today(Timestamp::now());
    let record = one(market_buy()).await;
    let after = kst::today(Timestamp::now());

    let day = kst::today(record.ordered_at);
    assert!(day == before || day == after, "{day}");
}

#[tokio::test]
async fn kiwoom_order_53_no_orders_is_an_empty_list() {
    assert!(listed(&[]).await.unwrap().is_empty());
    for body in [
        r#"{"return_code":0,"return_msg":"모의투자 해당조회내역이 없습니다."}"#,
        r#"{"acnt_ord_cntr_prps_dtl":null,"return_code":0}"#,
    ] {
        let server = FakeServer::start().await;
        let kiwoom = client(&server, [Reply::json(200, body)]).await;
        assert!(kiwoom.orders().await.unwrap().is_empty());
    }
    let error = listed(&[json!("0057751")]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
}

#[tokio::test]
async fn kiwoom_order_53_a_name_is_trimmed_and_an_original_of_zeros_is_none() {
    let record = one(with(market_buy(), "stk_nm", json!(" 삼성전자  "))).await;
    assert_eq!(record.name.as_deref(), Some("삼성전자"));

    for empty in ["0000000", "", "  ", "0"] {
        let record = one(with(amendment(), "ori_ord", json!(empty))).await;
        assert_eq!(record.original, None, "{empty:?}");
    }
}

#[tokio::test]
async fn kiwoom_order_54_the_kind_follows_the_amend_or_cancel_field() {
    let amended = one(amendment()).await;
    assert_eq!(amended.kind, OrderKind::Amend);
    assert_eq!(amended.original.as_deref(), Some("0194428"));
    assert_eq!(amended.price, Some(Price::from(160_100_u32)));

    let cancelled = one(cancellation()).await;
    assert_eq!(cancelled.kind, OrderKind::Cancel);
    assert_eq!(cancelled.original.as_deref(), Some("0194466"));
    assert_eq!(cancelled.price, None);

    assert_eq!(one(limit_buy()).await.kind, OrderKind::New);
    assert_eq!(
        serde_json::to_value(OrderKind::Amend).unwrap(),
        json!("amend")
    );
}

#[tokio::test]
async fn kiwoom_order_55_the_routing_is_read_and_the_reference_can_be_used() {
    for (code, routing) in [
        ("KRX", Routing::Venue(Venue::Krx)),
        ("NXT", Routing::Venue(Venue::Nxt)),
        ("SOR", Routing::Smart),
    ] {
        let record = one(with(limit_buy(), "dmst_stex_tp", json!(code))).await;
        assert_eq!(record.order.routing(), routing);
    }

    // The reference of a row goes to `cancel` as it is.
    let server = FakeServer::start().await;
    let done = Reply::json(200, r#"{"ord_no":"0194530","return_code":0}"#);
    let kiwoom = client(&server, [history(&[limit_buy()]), done]).await;
    let records = kiwoom.orders().await.unwrap();
    kiwoom.cancel(&records[0].order).await.unwrap();
    let cancel = sent(&requests(&server)[1]);
    assert_eq!(cancel["orig_ord_no"], json!("0194428"));
    assert_eq!(cancel["stk_cd"], json!("005930"));
}

#[tokio::test]
async fn kiwoom_order_56_a_missing_or_unreadable_field_is_a_decode_error_that_names_it() {
    for field in [
        "ord_no",
        "stk_cd",
        "ord_qty",
        "ord_uv",
        "ord_tm",
        "ori_ord",
        "stk_nm",
        "io_tp_nm",
        "cntr_qty",
        "cntr_uv",
        "ord_remnq",
        "mdfy_cncl",
        "dmst_stex_tp",
    ] {
        for row in [
            without(limit_buy(), field),
            with(limit_buy(), field, json!(["secret-value"])),
        ] {
            let error = listed(&[market_buy(), row]).await.unwrap_err();
            assert_names(&error, field);
            assert!(!error.to_string().contains("secret-value"));
        }
    }
    for (field, value) in [
        ("ord_no", "12a45"),
        ("ord_no", ""),
        ("stk_cd", "005930"),
        ("stk_cd", "AA005930"),
        ("ord_qty", "-000000001"),
        ("ord_uv", "secret-value"),
        ("ord_tm", "141813"),
        ("ord_tm", "25:00:00"),
        ("io_tp_nm", "현금"),
        ("io_tp_nm", "매수매도"),
        ("mdfy_cncl", "secret-value"),
        ("dmst_stex_tp", "XXX"),
        ("dmst_stex_tp", "%"),
    ] {
        let error = listed(&[with(limit_buy(), field, json!(value))])
            .await
            .unwrap_err();
        assert_names(&error, field);
        assert!(!error.to_string().contains("secret-value"), "{error}");
    }
}

#[tokio::test]
async fn kiwoom_order_56_the_side_is_read_from_text_of_any_kind_of_order() {
    for (text, side) in [
        ("현금매수", Side::Buy),
        ("현금매도", Side::Sell),
        ("신용매수", Side::Buy),
        ("+매수", Side::Buy),
        ("-매도", Side::Sell),
    ] {
        let record = one(with(limit_buy(), "io_tp_nm", json!(text))).await;
        assert_eq!(record.side, side, "{text}");
    }
}

#[tokio::test]
async fn kiwoom_order_56_fields_that_are_not_read_may_have_any_shape() {
    let row = with(
        with(without(limit_buy(), "crd_tp"), "cnfm_tm", json!({"a": [1]})),
        "added",
        json!(1),
    );

    assert_eq!(one(row).await.order.number(), "0194428");
}

#[tokio::test]
async fn kiwoom_order_58_a_record_is_a_plain_value() {
    fn assert_value<T: Clone + std::fmt::Debug + PartialEq + Eq>() {}
    assert_value::<OrderRecord>();
    assert_value::<OrderKind>();

    let record = one(limit_buy()).await;
    assert_eq!(record.clone(), record);
}

#[tokio::test]
async fn kiwoom_order_59_the_future_is_send_and_nothing_of_the_orders_is_logged() {
    fn assert_send<T: Send>(value: T) -> T {
        value
    }
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [history(&[market_buy(), limit_buy()])]).await;

    // Dropped before it is polled: nothing is sent.
    drop(assert_send(kiwoom.orders()));
    drop(assert_send(kiwoom.find_orders(&order(), Timestamp::now())));
    assert_send(kiwoom.orders()).await.unwrap();

    assert_eq!(requests(&server).len(), 1);
    let log = log.text();
    assert!(log.contains("/api/dostk/acnt"), "{log}");
    for part in [
        "삼성전자",
        "0057751",
        "0194428",
        "185250",
        "160000",
        "005930",
    ] {
        assert!(!log.contains(part), "{part}: {log}");
    }
}

// ---- Reconciling ----

#[tokio::test]
async fn kiwoom_order_60_an_unknown_outcome_carries_when_the_order_was_sent() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [Reply::Close]).await;
    let before = Timestamp::now();

    let error = kiwoom.place(&order()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
    let sent_at = error.order_sent_at().unwrap();
    assert!(sent_at >= before && sent_at <= Timestamp::now());
    let text = format!("{error} {error:?}");
    assert!(!text.contains("160000"), "{text}");
}

async fn found(rows: &[Value], order: &Order, since: Timestamp) -> Vec<String> {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [history(rows)]).await;
    kiwoom
        .find_orders(order, since)
        .await
        .unwrap()
        .iter()
        .map(|record| record.order.number().to_owned())
        .collect()
}

#[tokio::test]
async fn kiwoom_order_61_only_new_orders_with_the_same_terms_are_candidates() {
    let now = noon();
    let same = limit_buy_at(now);
    let rows = [
        with(same.clone(), "ord_no", json!("0000001")),
        with(
            with(same.clone(), "ord_no", json!("0000002")),
            "stk_cd",
            json!("A000660"),
        ),
        with(
            with(same.clone(), "ord_no", json!("0000003")),
            "io_tp_nm",
            json!("현금매도"),
        ),
        with(
            with(same.clone(), "ord_no", json!("0000004")),
            "ord_qty",
            json!("0000000002"),
        ),
        with(
            with(same.clone(), "ord_no", json!("0000005")),
            "ord_uv",
            json!("0000160100"),
        ),
        with(
            with(
                with(same.clone(), "ord_no", json!("0000006")),
                "mdfy_cncl",
                json!("정정"),
            ),
            "ori_ord",
            json!("0000001"),
        ),
        with(
            with(same.clone(), "ord_no", json!("0000007")),
            "trde_tp",
            json!("시장가"),
        ),
        with(same, "ord_no", json!("0000008")),
    ];

    assert_eq!(found(&rows, &order(), now).await, ["0000001", "0000008"]);
}

#[tokio::test]
async fn kiwoom_order_66_a_market_row_has_no_price_whatever_the_price_field_holds() {
    let now = noon();
    let priced = with(limit_buy_at(now), "trde_tp", json!("시장가"));
    assert_eq!(one(priced.clone()).await.price, None);

    let market = Order::buy(Symbol::kr("005930").unwrap(), Quantity::from(1_u32))
        .market()
        .unwrap();
    assert_eq!(found(&[priced], &market, now).await.len(), 1);

    // Without the field the price alone decides.
    let bare = without(limit_buy_at(now), "trde_tp");
    assert_eq!(
        one(bare.clone()).await.price,
        Some(Price::from(160_000_u32))
    );
    let unpriced = with(bare, "ord_uv", json!("0000000000"));
    assert_eq!(found(&[unpriced], &market, now).await.len(), 1);
}

#[tokio::test]
async fn kiwoom_order_62_orders_from_well_before_the_send_time_are_left_out() {
    let now = noon();
    let seconds = |seconds: i64| Timestamp::from_second(now.as_second() + seconds).unwrap();
    let rows = [
        with(limit_buy_at(seconds(-120)), "ord_no", json!("0000001")),
        with(limit_buy_at(seconds(-30)), "ord_no", json!("0000002")),
        with(limit_buy_at(now), "ord_no", json!("0000003")),
    ];

    assert_eq!(found(&rows, &order(), now).await, ["0000002", "0000003"]);
}

#[tokio::test]
async fn kiwoom_order_63_the_routing_is_not_compared() {
    let now = noon();
    let rows = [with(limit_buy_at(now), "dmst_stex_tp", json!("KRX"))];

    assert_eq!(found(&rows, &order().smart(), now).await.len(), 1);
}

#[tokio::test]
async fn kiwoom_order_64_there_may_be_no_candidate_and_errors_are_those_of_orders() {
    let now = noon();
    assert!(found(&[], &order(), now).await.is_empty());

    let server = FakeServer::start().await;
    let kiwoom = client(&server, [history(&[json!(1)])]).await;
    let error = kiwoom.find_orders(&order(), now).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
}
