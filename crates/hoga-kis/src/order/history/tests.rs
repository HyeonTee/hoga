//! Tests for today's orders. `kis_order_N` in a test name refers to `KIS-ORDER-N` in the spec.
//!
//! The fixtures are responses received from the paper server on 2026-12-21, reduced to their
//! field names and the form of their values. The account numbers and order numbers are made up.

use std::time::Duration;

use hoga_core::{
    AccountId, Amount, LiveReadOnly, LiveTrading, Order, OrderKind, OrderRecord, OrderRef, Paper,
    Quantity, RateLimiter, Routing, Venue,
};
use serde_json::{Value, json};

use super::*;
use crate::Kis;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Received, Reply};
use crate::test_log::capture_log;

const NUMBER: &str = "50123456";
const ACCOUNT: &str = "50123456-01";
const BLANK: &str = "                                                                                                    ";

fn account() -> AccountId {
    AccountId::new(ACCOUNT).unwrap()
}

/// The row of an unfilled limit buy order. Fields that are not read are kept.
fn resting(number: &str) -> Value {
    json!({
        "ord_dt": "20261221",
        "ord_gno_brno": "00950",
        "odno": number,
        "orgn_odno": "0000000000",
        "ord_dvsn_name": "보통가",
        "sll_buy_dvsn_cd": "02",
        "sll_buy_dvsn_cd_name": "매수",
        "pdno": "005930",
        "prdt_name": "삼성전자",
        "ord_qty": "3",
        "ord_unpr": "124700",
        "ord_tmd": "091153",
        "tot_ccld_qty": "0",
        "avg_prvs": "0",
        "cncl_yn": "N",
        "tot_ccld_amt": "0",
        "loan_dt": "",
        "ord_dvsn_cd": "00",
        "cncl_cfrm_qty": "0",
        "rmn_qty": "3",
        "rjct_qty": "0",
        "ccld_cndt_name": "",
        "infm_tmd": "091153",
        "excg_dvsn_cd": "",
        "excg_id_dvsn_cd": "KRX",
        "stpm_cndt_pric": "0"
    })
}

fn with(mut row: Value, changes: &[(&str, Value)]) -> Value {
    for (name, value) in changes {
        row[*name] = value.clone();
    }
    row
}

/// The row of a filled market buy order.
fn filled(number: &str) -> Value {
    with(
        resting(number),
        &[
            ("ord_dvsn_name", json!("시장가")),
            ("ord_dvsn_cd", json!("01")),
            ("ord_qty", json!("1")),
            ("ord_unpr", json!("0")),
            ("ord_tmd", json!("091434")),
            ("tot_ccld_qty", json!("1")),
            ("avg_prvs", json!("178500")),
            ("tot_ccld_amt", json!("178500")),
            ("rmn_qty", json!("0")),
        ],
    )
}

fn body(rows: &[Value], fk100: &str, nk100: &str) -> Value {
    json!({
        "ctx_area_fk100": fk100,
        "ctx_area_nk100": nk100,
        "output1": rows,
        "output2": {
            "tot_ord_qty": "3",
            "tot_ccld_qty": "0",
            "tot_ccld_amt": "0",
            "prsm_tlex_smtl": "0",
            "pchs_avg_pric": "0.0000"
        },
        "rt_cd": "0",
        "msg_cd": "20310000",
        "msg1": "모의투자 조회가 완료되었습니다.                                                 "
    })
}

fn reply(body: &Value, tr_cont: &str) -> Reply {
    Reply::json(200, &body.to_string()).with_header("tr_cont", tr_cont)
}

fn last(rows: &[Value]) -> Reply {
    reply(&body(rows, BLANK, BLANK), "D")
}

fn more(rows: &[Value], fk100: &str, nk100: &str) -> Reply {
    reply(&body(rows, fk100, nk100), "F")
}

async fn client_with(
    server: &FakeServer,
    retry: RetryPolicy,
    replies: impl IntoIterator<Item = Reply>,
) -> Kis<Paper> {
    server.script(std::iter::once(issued()).chain(replies));
    paper(server)
        .rate_limiter(RateLimiter::unlimited())
        .retry(retry)
        .token_in_memory()
        .build()
        .await
        .unwrap()
}

async fn client(server: &FakeServer, replies: impl IntoIterator<Item = Reply>) -> Kis<Paper> {
    client_with(server, RetryPolicy::none(), replies).await
}

fn queries(server: &FakeServer) -> Vec<Received> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.method == "GET")
        .collect()
}

fn query_pairs(target: &str) -> Vec<(String, String)> {
    let url = reqwest::Url::parse(&format!("http://localhost{target}")).unwrap();
    url.query_pairs()
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect()
}

async fn orders_of(replies: impl IntoIterator<Item = Reply>) -> Result<Vec<OrderRecord>> {
    let server = FakeServer::start().await;
    let kis = client(&server, replies).await;
    kis.account(account()).unwrap().orders().await
}

async fn decode_error(row: Value) -> Error {
    let error = orders_of([last(&[resting("0000000001"), row])])
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode, "{error}");
    error
}

fn timestamp(text: &str) -> Timestamp {
    text.parse().unwrap()
}

#[test]
fn kis_order_50_every_mode_can_list_its_orders() {
    fn check<M: Mode>(kis: &Kis<M>, account: &AccountId) {
        drop(kis.account(account.clone()).unwrap().orders());
    }

    // Compiling is passing. Modes without order permission have the method too.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[test]
fn kis_order_50_today_is_the_date_in_korea() {
    // December 21 08:59 and December 22 00:00 in Korean time (KST).
    assert_eq!(date_of(timestamp("2026-12-20T23:59:59Z")), "20261221");
    assert_eq!(date_of(timestamp("2026-12-21T14:59:59Z")), "20261221");
    assert_eq!(date_of(timestamp("2026-12-21T15:00:00Z")), "20261222");
    assert_eq!(date_of(timestamp("2027-01-01T00:00:00Z")), "20270101");
}

#[tokio::test]
async fn kis_order_50_orders_come_in_the_order_the_broker_gave() {
    let records = orders_of([last(&[filled("0000000002"), resting("0000000001")])])
        .await
        .unwrap();

    let numbers: Vec<_> = records.iter().map(|record| record.order.number()).collect();
    assert_eq!(numbers, ["0000000002", "0000000001"]);
}

#[tokio::test]
async fn kis_order_51_the_request_asks_for_all_of_todays_orders() {
    let server = FakeServer::start().await;
    let kis = client(&server, [last(&[])]).await;
    let before = date_of(Timestamp::now());

    kis.account(account()).unwrap().orders().await.unwrap();

    let after = date_of(Timestamp::now());
    let requests = queries(&server);
    assert_eq!(requests.len(), 1);
    assert!(requests[0].target.starts_with(&format!("{PATH}?")));
    assert_eq!(requests[0].header("tr_id"), Some("VTTC0081R"));
    assert_eq!(requests[0].header("tr_cont"), None);
    let pairs = query_pairs(&requests[0].target);
    let today = pairs[2].1.clone();
    assert!(today == before || today == after, "{today}");
    let expected = [
        ("CANO", NUMBER),
        ("ACNT_PRDT_CD", "01"),
        ("INQR_STRT_DT", today.as_str()),
        ("INQR_END_DT", today.as_str()),
        ("SLL_BUY_DVSN_CD", "00"),
        ("PDNO", ""),
        ("CCLD_DVSN", "00"),
        ("INQR_DVSN", "00"),
        ("INQR_DVSN_3", "00"),
        ("ORD_GNO_BRNO", ""),
        ("ODNO", ""),
        ("INQR_DVSN_1", ""),
        ("CTX_AREA_FK100", ""),
        ("CTX_AREA_NK100", ""),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(pairs, expected);
    assert_eq!(tr_id(Site::Live), "TTTC0081R");
}

#[tokio::test]
async fn kis_order_52_later_pages_are_asked_for_with_the_position_the_broker_gave() {
    let server = FakeServer::start().await;
    let nk100 = format!("{:<100}", "202612210000000004");
    let retry = RetryPolicy::default()
        .with_base_delay(Duration::from_millis(1))
        .with_max_delay(Duration::from_millis(1));
    let limited = Reply::json(
        500,
        r#"{"rt_cd":"1","msg_cd":"EGW00201","msg1":"초당 거래건수를 초과하였습니다."}"#,
    );
    let kis = client_with(
        &server,
        retry,
        [
            more(
                &[resting("0000000003"), resting("0000000002")],
                BLANK,
                &nk100,
            ),
            limited,
            last(&[resting("0000000001")]),
        ],
    )
    .await;

    let records = kis.account(account()).unwrap().orders().await.unwrap();

    let numbers: Vec<_> = records.iter().map(|record| record.order.number()).collect();
    assert_eq!(numbers, ["0000000003", "0000000002", "0000000001"]);
    let requests = queries(&server);
    // The second page was rejected once and then sent again as the policy says.
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].header("tr_cont"), None);
    for request in &requests[1..] {
        assert_eq!(request.header("tr_cont"), Some("N"));
        let pairs = query_pairs(&request.target);
        assert!(pairs.contains(&("CTX_AREA_FK100".to_owned(), BLANK.to_owned())));
        assert!(pairs.contains(&("CTX_AREA_NK100".to_owned(), nk100.clone())));
    }
}

#[tokio::test]
async fn kis_order_52_pages_that_never_end_or_lose_their_place_are_decode_errors() {
    let server = FakeServer::start().await;
    let pages =
        (0..MAX_PAGES + 5).map(|page| more(&[resting("0000000001")], "fk", &format!("nk{page}")));
    let kis = client(&server, pages).await;

    let endless = kis.account(account()).unwrap().orders().await.unwrap_err();

    assert_eq!(endless.kind(), ErrorKind::Decode);
    assert_eq!(queries(&server).len(), MAX_PAGES);

    let server = FakeServer::start().await;
    let pages = (0..5).map(|_| more(&[resting("0000000001")], "fk", "nk"));
    let kis = client(&server, pages).await;

    let stuck = kis.account(account()).unwrap().orders().await.unwrap_err();

    assert_eq!(stuck.kind(), ErrorKind::Decode);
    assert!(stuck.to_string().contains("same position"), "{stuck}");
    assert_eq!(queries(&server).len(), 2);

    let mut lost = body(&[resting("0000000001")], "fk", "nk");
    lost.as_object_mut().unwrap().remove("ctx_area_nk100");
    let lost = orders_of([reply(&lost, "M"), last(&[])]).await.unwrap_err();

    assert_eq!(lost.kind(), ErrorKind::Decode);
    assert!(lost.to_string().contains("ctx_area_nk100"), "{lost}");
}

#[tokio::test]
async fn kis_order_53_a_row_is_read_into_a_record() {
    let records = orders_of([last(&[filled("0000000002"), resting("0000000001")])])
        .await
        .unwrap();

    let resting = &records[1];
    assert_eq!(resting.order.symbol(), samsung());
    assert_eq!(resting.order.branch(), Some("00950"));
    assert_eq!(resting.order.number(), "0000000001");
    assert_eq!(resting.original, None);
    // 09:11:53 Korean time (KST).
    assert_eq!(resting.ordered_at, timestamp("2026-12-21T00:11:53Z"));
    assert_eq!(resting.symbol, Symbol::kr("005930").unwrap());
    assert_eq!(resting.name.as_deref(), Some("삼성전자"));
    assert_eq!(resting.side, Side::Buy);
    assert_eq!(resting.quantity, Quantity::from(3_u32));
    assert_eq!(resting.price, Some(Price::from(124_700_u32)));
    assert_eq!(resting.filled_quantity, Quantity::from(0_u32));
    assert_eq!(resting.average_fill_price, None);
    assert_eq!(resting.filled_amount, Some(Amount::from(0_i64)));
    assert_eq!(resting.remaining_quantity, Quantity::from(3_u32));
    assert_eq!(resting.canceled_quantity, Some(Quantity::from(0_u32)));
    assert_eq!(resting.rejected_quantity, Some(Quantity::from(0_u32)));

    let filled = &records[0];
    assert_eq!(filled.price, None);
    assert_eq!(filled.filled_quantity, Quantity::from(1_u32));
    assert_eq!(filled.average_fill_price, Some(Price::from(178_500_u32)));
    assert_eq!(filled.filled_amount, Some(Amount::from(178_500_i64)));
    assert_eq!(filled.remaining_quantity, Quantity::from(0_u32));
}

#[tokio::test]
async fn kis_order_53_sells_and_padded_names_are_read() {
    let row = with(
        resting("0000000001"),
        &[
            ("sll_buy_dvsn_cd", json!("01")),
            ("prdt_name", json!("  삼성전자우   ")),
            ("pdno", json!("005935")),
        ],
    );

    let records = orders_of([last(&[row])]).await.unwrap();

    assert_eq!(records[0].side, Side::Sell);
    assert_eq!(records[0].name.as_deref(), Some("삼성전자우"));
}

#[tokio::test]
async fn kis_order_53_no_orders_is_an_empty_list() {
    let nothing = json!({
        "ctx_area_fk100": BLANK,
        "ctx_area_nk100": BLANK,
        "output1": [],
        "output2": {"tot_ord_qty": "0"},
        "rt_cd": "0",
        "msg_cd": "70070000",
        "msg1": "모의투자 조회할 내역(자료)이 없습니다.                                          "
    });
    let mut absent = nothing.clone();
    absent.as_object_mut().unwrap().remove("output1");

    let empty = orders_of([reply(&nothing, "E")]).await.unwrap();
    let missing = orders_of([reply(&absent, "E")]).await.unwrap();

    assert!(empty.is_empty());
    assert!(missing.is_empty());
}

#[tokio::test]
async fn kis_order_54_amendments_and_cancellations_point_at_their_original() {
    // Order 1 was amended into 2, and 3 is the cancel of 2.
    let cancel = with(
        resting("0000000003"),
        &[
            ("orgn_odno", json!("0000000002")),
            ("cncl_yn", json!("Y")),
            ("ord_unpr", json!("0")),
            ("rmn_qty", json!("0")),
        ],
    );
    let amend = with(
        resting("0000000002"),
        &[
            ("orgn_odno", json!("0000000001")),
            ("ord_unpr", json!("124800")),
            ("rmn_qty", json!("0")),
            ("cncl_cfrm_qty", json!("3")),
        ],
    );
    let original = with(resting("0000000001"), &[("rmn_qty", json!("0"))]);

    let records = orders_of([last(&[cancel, amend, original])]).await.unwrap();

    let seen: Vec<_> = records
        .iter()
        .map(|record| (record.kind, record.original.as_deref()))
        .collect();
    assert_eq!(
        seen,
        [
            (OrderKind::Cancel, Some("0000000002")),
            (OrderKind::Amend, Some("0000000001")),
            (OrderKind::New, None),
        ]
    );
    assert_eq!(records[0].price, None);
    assert_eq!(records[1].canceled_quantity, Some(Quantity::from(3_u32)));
}

#[tokio::test]
async fn kis_order_54_an_empty_original_number_means_a_new_order() {
    for blank in ["", "0", "          "] {
        let row = with(resting("0000000001"), &[("orgn_odno", json!(blank))]);

        let records = orders_of([last(&[row])]).await.unwrap();

        assert_eq!(records[0].kind, OrderKind::New, "{blank:?}");
        assert_eq!(records[0].original, None, "{blank:?}");
    }
}

#[tokio::test]
async fn kis_order_55_the_reference_in_a_record_can_be_used_to_cancel() {
    let rows = [
        with(resting("0000000003"), &[("excg_id_dvsn_cd", json!("SOR"))]),
        with(resting("0000000002"), &[("excg_id_dvsn_cd", json!("NXT"))]),
        resting("0000000001"),
    ];
    let accepted = Reply::json(
        200,
        r#"{"rt_cd":"0","msg_cd":"40630000","output":{"KRX_FWDG_ORD_ORGNO":"00950","ODNO":"0000000004"}}"#,
    );
    let server = FakeServer::start().await;
    let kis = client(&server, [last(&rows), accepted]).await;

    let records = kis.account(account()).unwrap().orders().await.unwrap();
    kis.account(account())
        .unwrap()
        .cancel(&records[1].order)
        .await
        .unwrap();

    let routings: Vec<_> = records
        .iter()
        .map(|record| record.order.routing())
        .collect();
    assert_eq!(
        routings,
        [
            Routing::Smart,
            Routing::Venue(Venue::Nxt),
            Routing::Venue(Venue::Krx)
        ]
    );
    let sent = server.requests().pop().unwrap();
    let sent: Value = serde_json::from_slice(&sent.body).unwrap();
    assert_eq!(sent["ORGN_ODNO"], "0000000002");
    assert_eq!(sent["KRX_FWDG_ORD_ORGNO"], "00950");
    assert_eq!(sent["EXCG_ID_DVSN_CD"], "NXT");
    assert_eq!(sent["CANO"], NUMBER);
}

#[tokio::test]
async fn kis_order_56_a_field_that_cannot_be_read_fails_the_whole_query() {
    for name in [
        "ord_dt",
        "ord_tmd",
        "ord_gno_brno",
        "odno",
        "orgn_odno",
        "excg_id_dvsn_cd",
        "cncl_yn",
        "pdno",
        "prdt_name",
        "sll_buy_dvsn_cd",
        "ord_qty",
        "ord_unpr",
        "tot_ccld_qty",
        "avg_prvs",
        "tot_ccld_amt",
        "rmn_qty",
        "cncl_cfrm_qty",
        "rjct_qty",
    ] {
        let mut missing = resting("0000000002");
        missing.as_object_mut().unwrap().remove(name);
        let wrong_type = with(resting("0000000002"), &[(name, json!(12345))]);
        for broken in [missing, wrong_type] {
            let error = decode_error(broken).await;
            assert!(error.to_string().contains(name), "{name}: {error}");
        }
    }
    let not_object = orders_of([last(&[json!("order")])]).await.unwrap_err();
    assert_eq!(not_object.kind(), ErrorKind::Decode);
}

#[tokio::test]
async fn kis_order_56_unknown_codes_and_garbled_values_name_the_field_but_not_the_value() {
    let cases = [
        ("sll_buy_dvsn_cd", "03"),
        ("excg_id_dvsn_cd", "XKRX"),
        ("ord_dt", "2026-12-21"),
        ("ord_dt", "20261340"),
        ("ord_tmd", "9:11:53"),
        ("ord_tmd", "256199"),
        ("odno", "number987"),
        ("ord_gno_brno", ""),
        ("pdno", "삼성전자우선주"),
        ("ord_qty", "987654321 shares"),
        ("ord_unpr", "-124700"),
    ];
    for (name, value) in cases {
        let error = decode_error(with(resting("0000000002"), &[(name, json!(value))])).await;

        let shown = format!("{error} {error:?}");
        assert!(shown.contains(name), "{name}: {shown}");
        assert!(
            value.is_empty() || !shown.contains(value),
            "{name}: {shown}"
        );
    }
}

#[tokio::test]
async fn kis_order_56_unknown_fields_are_ignored() {
    let mut row = with(
        resting("0000000001"),
        &[("a_new_field", json!({"inner": [1]}))],
    );
    row["ord_dvsn_cd"] = json!("99");
    let mut page = body(&[row], BLANK, BLANK);
    page["output3"] = json!([1, 2, 3]);
    page["output2"] = json!("total");

    let records = orders_of([reply(&page, "E")]).await.unwrap();

    assert_eq!(records.len(), 1);
}

#[tokio::test]
async fn kis_order_57_numbers_keep_every_digit() {
    let row = with(
        filled("0000000001"),
        &[
            ("avg_prvs", json!("178500.1234")),
            ("tot_ccld_amt", json!("900719925474099312")),
        ],
    );

    let records = orders_of([last(&[row])]).await.unwrap();

    assert_eq!(
        records[0].average_fill_price.unwrap().to_string(),
        "178500.1234"
    );
    // An f64 cannot hold this value.
    assert_eq!(
        records[0].filled_amount.map(|amount| amount.to_string()),
        Some("900719925474099312".to_owned())
    );
}

#[tokio::test]
async fn kis_order_58_records_are_plain_values_that_can_be_serialized() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + serde::Serialize + Send + Sync>() {}
    assert_value::<OrderRecord>();
    assert_value::<OrderKind>();

    let records = orders_of([last(&[resting("0000000001")])]).await.unwrap();
    let value = serde_json::to_value(&records).unwrap();

    assert_eq!(value[0]["order"]["number"], json!("0000000001"));
    assert_eq!(value[0]["order"]["symbol"], json!("KR:005930"));
    assert_eq!(value[0]["order"]["routing"], json!("krx"));
    assert!(!value.to_string().contains(NUMBER), "{value}");
}

#[tokio::test]
async fn kis_order_59_the_future_is_send_and_nothing_about_the_orders_is_logged() {
    fn assert_send<T: Send>(_: &T) {}
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    let slow = last(&[resting("0000000001")]).after(Duration::from_millis(300));
    let broken = with(resting("0000000777"), &[("ord_qty", json!("many"))]);
    let kis = client(
        &server,
        [slow, last(&[filled("0000000002")]), last(&[broken])],
    )
    .await;
    let account = account();
    assert_send(&kis.account(account.clone()).unwrap().orders());

    let abandoned = tokio::time::timeout(
        Duration::from_millis(30),
        kis.account(account.clone()).unwrap().orders(),
    )
    .await;
    assert!(abandoned.is_err());
    let records = kis
        .account(account.clone())
        .unwrap()
        .orders()
        .await
        .unwrap();
    let error = kis
        .account(account.clone())
        .unwrap()
        .orders()
        .await
        .unwrap_err();

    assert_eq!(records.len(), 1);
    let shown = format!("{} {error} {error:?}", log.text());
    assert!(
        shown.contains(PATH),
        "check that the log was captured: {shown}"
    );
    for hidden in [
        NUMBER,
        "CANO",
        "0000000002",
        "0000000777",
        "178500",
        "삼성전자",
    ] {
        assert!(!shown.contains(hidden), "{hidden}: {shown}");
    }
}

// ---- Reconciling an order with an unknown outcome ----

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn limit_buy() -> Order {
    Order::buy(samsung(), Quantity::from(3_u32))
        .limit(Price::from(124_700_u32))
        .unwrap()
}

/// Two seconds before the order time of `resting` (09:11:53 Korean time).
fn sent() -> Timestamp {
    timestamp("2026-12-21T00:11:51Z")
}

async fn found(rows: &[Value], order: &Order, since: Timestamp) -> Vec<String> {
    let server = FakeServer::start().await;
    let kis = client(&server, [last(rows)]).await;
    let records = kis
        .account(account())
        .unwrap()
        .find_orders(order, since)
        .await
        .unwrap();
    records
        .iter()
        .map(|record| record.order.number().to_owned())
        .collect()
}

#[tokio::test]
async fn kis_order_60_an_unknown_outcome_says_when_the_order_was_sent() {
    let accepted_without_numbers = Reply::json(200, r#"{"rt_cd":"0","output":{}}"#);
    let refused = Reply::json(
        200,
        r#"{"rt_cd":"1","msg_cd":"40250000","msg1":"모의투자 주문가능금액이 부족합니다."}"#,
    );
    let server = FakeServer::start().await;
    let kis = client(&server, [Reply::Close, accepted_without_numbers, refused]).await;
    let placed = OrderRef::new(samsung(), "0000000001", Routing::default())
        .unwrap()
        .with_branch("00950")
        .unwrap();
    let before = Timestamp::now();

    let cut = kis
        .account(account())
        .unwrap()
        .place(&limit_buy())
        .await
        .unwrap_err();
    let unreadable = kis
        .account(account())
        .unwrap()
        .amend(&placed, Price::from(124_800_u32))
        .await
        .unwrap_err();
    let refused = kis
        .account(account())
        .unwrap()
        .cancel(&placed)
        .await
        .unwrap_err();
    let unsent = kis
        .account(account())
        .unwrap()
        .amend(&placed, Price::from(0_u32))
        .await
        .unwrap_err();

    let after = Timestamp::now();
    for unknown in [&cut, &unreadable] {
        assert_eq!(unknown.kind(), ErrorKind::OrderOutcomeUnknown);
        let at = unknown.order_sent_at().unwrap();
        assert!(before <= at && at <= after, "{at}");
    }
    assert!(unreadable.order_sent_at() >= cut.order_sent_at());
    // An error that is certain the order was not accepted has nothing to reconcile.
    assert_eq!(refused.order_sent_at(), None);
    assert_eq!(unsent.order_sent_at(), None);
}

#[tokio::test]
async fn kis_order_61_candidates_are_new_orders_with_the_same_terms() {
    let rows = [
        resting("0000000009"),
        with(resting("0000000008"), &[("pdno", json!("000660"))]),
        with(resting("0000000007"), &[("sll_buy_dvsn_cd", json!("01"))]),
        with(resting("0000000006"), &[("ord_qty", json!("4"))]),
        with(resting("0000000005"), &[("ord_unpr", json!("124800"))]),
        with(resting("0000000004"), &[("ord_unpr", json!("0"))]),
        with(resting("0000000003"), &[("orgn_odno", json!("0000000001"))]),
        with(
            resting("0000000002"),
            &[("orgn_odno", json!("0000000001")), ("cncl_yn", json!("Y"))],
        ),
        // It is the same order even after it fills.
        with(
            resting("0000000001"),
            &[("tot_ccld_qty", json!("3")), ("rmn_qty", json!("0"))],
        ),
    ];

    let limit = found(&rows, &limit_buy(), sent()).await;
    let market = Order::buy(Symbol::kr("005930").unwrap(), Quantity::from(3_u32))
        .market()
        .unwrap();
    let market = found(&rows, &market, sent()).await;

    assert_eq!(limit, ["0000000009", "0000000001"]);
    assert_eq!(market, ["0000000004"]);
}

#[tokio::test]
async fn kis_order_66_a_market_order_has_no_price_whatever_the_row_says() {
    let rows = [
        // A market order whose row carries a price, as a fill price would be.
        with(resting("0000000003"), &[("ord_dvsn_cd", json!("01"))]),
        resting("0000000002"),
        // Without the code, the price alone decides.
        {
            let mut row = with(resting("0000000001"), &[("ord_unpr", json!("0"))]);
            row.as_object_mut().unwrap().remove("ord_dvsn_cd");
            row
        },
    ];
    let market = Order::buy(Symbol::kr("005930").unwrap(), Quantity::from(3_u32))
        .market()
        .unwrap();

    let records = orders_of([last(&rows)]).await.unwrap();
    let prices: Vec<_> = records.iter().map(|record| record.price).collect();
    let as_market = found(&rows, &market, sent()).await;
    let as_limit = found(&rows, &limit_buy(), sent()).await;

    assert_eq!(prices, [None, Some(Price::from(124_700_u32)), None]);
    assert_eq!(as_market, ["0000000003", "0000000001"]);
    assert_eq!(as_limit, ["0000000002"]);
}

#[tokio::test]
async fn kis_order_62_orders_from_well_before_the_send_are_left_out() {
    // The order time is 09:11:53 Korean time (KST).
    let rows = [resting("0000000001")];
    let ordered = timestamp("2026-12-21T00:11:53Z");
    let seconds = |seconds: i64| Timestamp::from_second(ordered.as_second() + seconds).unwrap();

    // A send time up to 60 seconds later than the order time is put down to clock difference.
    assert_eq!(found(&rows, &limit_buy(), seconds(-5)).await.len(), 1);
    assert_eq!(found(&rows, &limit_buy(), seconds(0)).await.len(), 1);
    assert_eq!(found(&rows, &limit_buy(), seconds(60)).await.len(), 1);
    assert_eq!(found(&rows, &limit_buy(), seconds(61)).await.len(), 0);
    assert_eq!(found(&rows, &limit_buy(), seconds(3600)).await.len(), 0);
}

#[tokio::test]
async fn kis_order_63_the_routing_is_not_compared() {
    // The paper server records an order sent through smart order routing (SOR) as a KRX order.
    let rows = [resting("0000000001")];

    let candidates = found(&rows, &limit_buy().smart(), sent()).await;

    assert_eq!(candidates, ["0000000001"]);
}

#[tokio::test]
async fn kis_order_64_the_answer_is_a_list_of_candidates_from_one_query() {
    fn check<M: Mode>(kis: &Kis<M>, account: &AccountId, order: &Order) {
        drop(
            kis.account(account.clone())
                .unwrap()
                .find_orders(order, Timestamp::now()),
        );
    }
    let _ = check::<LiveReadOnly>;

    let twins = [resting("0000000002"), resting("0000000001")];
    let server = FakeServer::start().await;
    let kis = client(&server, [last(&twins), last(&[])]).await;

    let account = kis.account(account()).unwrap();
    let two = account.find_orders(&limit_buy(), sent()).await.unwrap();
    let none = account.find_orders(&limit_buy(), sent()).await.unwrap();

    assert_eq!(two.len(), 2);
    assert!(none.is_empty());
    let requests = queries(&server);
    assert_eq!(requests.len(), 2);
    assert!(requests[0].target.starts_with(&format!("{PATH}?")));
}
