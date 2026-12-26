//! Tests for the symbol list. `kiwoom_symbol_N` in a test name refers to `KIWOOM-SYMBOL-N` in
//! the spec.
//!
//! The fixtures follow responses received from the paper server on 2026-12-23.

use hoga_core::jiff::civil::date;
use hoga_core::{LiveReadOnly, LiveTrading, Paper, RateLimiter};
use serde_json::{Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Received, Reply};
use crate::test_log::capture_log;

const NEXT_KEY: &str = "0000000000000000000000000000000000000001";

/// The row of Samsung Electronics, as measured.
fn samsung() -> Value {
    json!({
        "code": "005930",
        "name": "삼성전자",
        "listCount": "0000005846278608",
        "auditInfo": "정상",
        "regDay": "19750611",
        "lastPrice": "00185600",
        "state": "증거금20%|담보대출|신용가능",
        "marketCode": "0",
        "marketName": "거래소",
        "upName": "전기/전자",
        "upSizeName": "대형주",
        "companyClassName": "",
        "orderWarning": "0",
        "nxtEnable": "Y",
        "kind": "A"
    })
}

/// An ETF listed on KOSPI whose code has a letter, as measured.
fn etf() -> Value {
    json!({
        "code": "0000D0",
        "name": "TIGER 엔비디아미국채커버드콜밸런스(합성)",
        "listCount": "0000000006400000",
        "auditInfo": "정상",
        "regDay": "20241217",
        "lastPrice": "00007520",
        "state": "증거금40%|담보대출|신용가능",
        "marketCode": "8",
        "marketName": "ETF",
        "upName": "",
        "upSizeName": "",
        "companyClassName": "",
        "orderWarning": "0",
        "nxtEnable": "N",
        "kind": "A"
    })
}

/// A KOSDAQ company, as measured.
fn kosdaq() -> Value {
    json!({
        "code": "0001A0",
        "name": "덕양에너젠",
        "listCount": "0000000025468962",
        "auditInfo": "정상",
        "regDay": "20260130",
        "lastPrice": "00007000",
        "state": "증거금40%|담보대출|신용가능",
        "marketCode": "10",
        "marketName": "코스닥",
        "upName": "",
        "upSizeName": "중형주",
        "companyClassName": "중견기업",
        "orderWarning": "0",
        "nxtEnable": "N",
        "kind": "A"
    })
}

/// A KONEX company, as measured.
fn konex() -> Value {
    json!({
        "code": "0061P0",
        "name": "에이치스틸",
        "listCount": "0000000005093000",
        "auditInfo": "정상",
        "regDay": "20261127",
        "lastPrice": "00002635",
        "state": "증거금100%",
        "marketCode": "50",
        "marketName": "KONEX",
        "upName": "",
        "upSizeName": "",
        "companyClassName": "",
        "orderWarning": "0",
        "nxtEnable": "N",
        "kind": "A"
    })
}

fn with(mut row: Value, name: &str, value: Value) -> Value {
    row.as_object_mut().unwrap().insert(name.to_owned(), value);
    row
}

fn without(mut row: Value, name: &str) -> Value {
    row.as_object_mut().unwrap().remove(name);
    row
}

/// The answer for one market.
fn market(rows: &[Value]) -> Reply {
    Reply::json(
        200,
        &json!({
            "return_msg": "정상적으로 처리되었습니다",
            "list": rows,
            "return_code": 0
        })
        .to_string(),
    )
}

/// What Kiwoom answers for a market that has no rows.
fn empty() -> Reply {
    Reply::json(
        200,
        r#"{"return_msg":"정상적으로 처리되었습니다","list":null,"return_code":0}"#,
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

/// The list when KOSPI holds one row and the other markets none.
async fn listed(row: Value) -> Result<Vec<ListedSymbol>> {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [market(&[row]), empty(), empty()]).await;
    kiwoom.symbols().await
}

async fn one(row: Value) -> ListedSymbol {
    let text = row.to_string();
    let mut symbols = listed(row).await.expect(&text);
    assert_eq!(symbols.len(), 1);
    symbols.remove(0)
}

async fn row_error(row: Value) -> Error {
    let text = row.to_string();
    listed(row).await.expect_err(&text)
}

#[test]
fn kiwoom_symbol_1_every_mode_can_list_symbols() {
    fn assert_send<T: Send>(_: &T) {}
    fn check<M: Mode>(kiwoom: &Kiwoom<M>) {
        assert_send(&kiwoom.symbols());
    }

    // Compiling is passing. All three modes have the method, and its future is `Send`.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kiwoom_symbol_2_three_markets_are_asked_for_in_order() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [empty(), empty(), empty()]).await;

    kiwoom.symbols().await.unwrap();

    let requests = requests(&server);
    let markets: Vec<Value> = requests.iter().map(sent).collect();
    assert_eq!(
        markets,
        [
            json!({"mrkt_tp": "0"}),
            json!({"mrkt_tp": "10"}),
            json!({"mrkt_tp": "50"})
        ]
    );
    for request in &requests {
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/api/dostk/stkinfo");
        assert_eq!(request.header("api-id"), Some("ka10099"));
        assert_eq!(request.header("cont-yn"), None);
        assert_eq!(request.header("next-key"), None);
    }
}

#[tokio::test]
async fn kiwoom_symbol_4_a_request_is_retried_like_any_query() {
    let server = FakeServer::start().await;
    server.script([
        issued(),
        market(&[samsung()]),
        Reply::json(503, "busy"),
        market(&[kosdaq()]),
        empty(),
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

    let symbols = kiwoom.symbols().await.unwrap();

    assert_eq!(symbols.len(), 2);
    assert_eq!(requests(&server).len(), 4);
}

#[tokio::test]
async fn kiwoom_symbol_4_a_failed_market_fails_the_whole_call() {
    let server = FakeServer::start().await;
    let refused = Reply::json(
        200,
        r#"{"return_msg":"입력 값 오류입니다[1511:필수 입력 값에 값이 존재하지 않습니다. 필수입력 파라미터=mrkt_tp]","return_code":2}"#,
    );
    let kiwoom = client(&server, [market(&[samsung()]), refused]).await;

    let error = kiwoom.symbols().await.unwrap_err();

    assert_eq!(error.broker().unwrap().code(), "1511");
    assert_eq!(requests(&server).len(), 2);
}

#[tokio::test]
async fn kiwoom_symbol_7_the_measured_row_becomes_a_listed_symbol() {
    let listed = one(samsung()).await;

    assert_eq!(
        listed,
        ListedSymbol::new(
            Symbol::kr("005930").unwrap(),
            "삼성전자".to_owned(),
            Listing::Kospi,
            SecurityKind::Stock,
            true,
        )
        .with_listed_on(date(1975, 6, 11))
        .with_shares("5846278608".parse().unwrap())
        .with_base_price("185600".parse().unwrap())
        .with_state(SymbolState::new(false, false, None))
    );
    assert_eq!(listed.isin, None);
}

#[tokio::test]
async fn kiwoom_symbol_7_a_missing_or_null_list_contributes_nothing() {
    let server = FakeServer::start().await;
    let missing = Reply::json(200, r#"{"return_code":0}"#);
    let kiwoom = client(&server, [missing, empty(), market(&[konex()])]).await;

    let symbols = kiwoom.symbols().await.unwrap();

    assert_eq!(symbols.len(), 1);
    assert_eq!(symbols[0].listing, Listing::Konex);
}

#[tokio::test]
async fn kiwoom_symbol_7_a_name_is_stripped_and_a_code_may_hold_letters() {
    let listed = one(with(etf(), "name", json!("  TIGER 200 "))).await;

    assert_eq!(listed.name, "TIGER 200");
    assert_eq!(listed.symbol, Symbol::kr("0000D0").unwrap());
    assert!(!listed.nxt);
}

#[tokio::test]
async fn kiwoom_symbol_8_the_kind_follows_the_market_code() {
    let kinds = [
        ("0", SecurityKind::Stock),
        ("10", SecurityKind::Stock),
        ("50", SecurityKind::Stock),
        ("8", SecurityKind::Etf),
        ("60", SecurityKind::Etn),
        ("70", SecurityKind::Etn),
        ("90", SecurityKind::Etn),
        ("6", SecurityKind::Reit),
        ("2", SecurityKind::InfrastructureFund),
        ("4", SecurityKind::MutualFund),
        ("3", SecurityKind::Other),
        ("999", SecurityKind::Other),
        ("", SecurityKind::Other),
    ];
    let rows: Vec<Value> = kinds
        .iter()
        .map(|(code, _)| with(samsung(), "marketCode", json!(code)))
        .collect();
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [market(&rows), empty(), empty()]).await;

    let symbols = kiwoom.symbols().await.unwrap();

    let read: Vec<SecurityKind> = symbols.iter().map(|listed| listed.kind).collect();
    let expected: Vec<SecurityKind> = kinds.iter().map(|(_, kind)| *kind).collect();
    assert_eq!(read, expected);
}

#[tokio::test]
async fn kiwoom_symbol_9_rows_keep_their_order_and_take_the_listing_of_their_request() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [
            market(&[etf(), samsung()]),
            market(&[kosdaq()]),
            market(&[konex()]),
        ],
    )
    .await;

    let symbols = kiwoom.symbols().await.unwrap();

    let read: Vec<(&str, Listing, SecurityKind)> = symbols
        .iter()
        .map(|listed| (listed.symbol.code(), listed.listing, listed.kind))
        .collect();
    assert_eq!(
        read,
        [
            ("0000D0", Listing::Kospi, SecurityKind::Etf),
            ("005930", Listing::Kospi, SecurityKind::Stock),
            ("0001A0", Listing::Kosdaq, SecurityKind::Stock),
            ("0061P0", Listing::Konex, SecurityKind::Stock),
        ]
    );
}

#[tokio::test]
async fn kiwoom_symbol_10_a_row_that_cannot_be_read_fails_the_call() {
    let bad = [
        ("code", json!("")),
        ("code", json!("005930!")),
        ("code", json!(5930)),
        ("name", json!("")),
        ("name", json!("   ")),
        ("nxtEnable", json!("")),
        ("nxtEnable", json!("y")),
        ("regDay", json!("20261301")),
        ("regDay", json!("2026-12-23")),
        ("regDay", json!("")),
        ("listCount", json!("")),
        ("listCount", json!("-0000000000000001")),
        ("listCount", json!("many")),
        ("lastPrice", json!("")),
        ("lastPrice", json!("+0185600")),
        ("auditInfo", json!(null)),
        ("state", json!(["관리종목"])),
        ("marketCode", json!(0)),
        ("orderWarning", json!(null)),
    ];
    for (name, value) in bad {
        let error = row_error(with(samsung(), name, value.clone())).await;

        assert_eq!(error.kind(), ErrorKind::Decode, "{name} = {value}");
        let message = error.to_string();
        assert!(message.contains("KOSPI symbol list"), "{message}");
        assert!(message.contains(name), "{message}");
        assert!(!message.contains("삼성전자"), "{message}");
        assert!(!message.contains("5846278608"), "{message}");
    }
}

#[tokio::test]
async fn kiwoom_symbol_10_a_missing_field_or_a_row_that_is_no_object_fails_the_call() {
    for name in [
        "code",
        "name",
        "listCount",
        "auditInfo",
        "regDay",
        "lastPrice",
        "state",
        "marketCode",
        "orderWarning",
        "nxtEnable",
    ] {
        let error = row_error(without(samsung(), name)).await;

        assert_eq!(error.kind(), ErrorKind::Decode, "{name}");
        assert!(error.to_string().contains(name), "{error}");
    }

    let error = row_error(json!("005930")).await;
    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("KOSPI symbol list"), "{error}");
}

#[tokio::test]
async fn kiwoom_symbol_10_an_error_names_the_market_of_the_row() {
    let server = FakeServer::start().await;
    let bad = with(kosdaq(), "regDay", json!(""));
    let kiwoom = client(&server, [market(&[samsung()]), market(&[bad])]).await;

    let error = kiwoom.symbols().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("KOSDAQ symbol list"), "{error}");
}

#[tokio::test]
async fn kiwoom_symbol_11_a_listed_symbol_serializes_with_its_field_names() {
    let row = with(
        with(samsung(), "auditInfo", json!("거래정지")),
        "orderWarning",
        json!("5"),
    );
    let listed = one(with(row, "marketCode", json!("2"))).await;

    assert_eq!(
        serde_json::to_string(&listed).unwrap(),
        concat!(
            r#"{"symbol":"KR:005930","name":"삼성전자","listing":"kospi","#,
            r#""kind":"infrastructure_fund","nxt":true,"isin":null,"#,
            r#""listed_on":"1975-06-11","shares":"5846278608","base_price":"185600","#,
            r#""state":{"halted":true,"administrative_issue":false,"#,
            r#""warning":"investment_warning"}}"#
        )
    );
    assert_eq!(
        serde_json::to_value(Listing::Kosdaq).unwrap(),
        json!("kosdaq")
    );
    assert_eq!(
        serde_json::to_value(TradingWarning::EtfCaution).unwrap(),
        json!("etf_caution")
    );
}

#[tokio::test]
async fn kiwoom_symbol_12_pages_of_a_market_are_followed() {
    let server = FakeServer::start().await;
    let first = market(&[samsung()])
        .with_header("cont-yn", "Y")
        .with_header("next-key", NEXT_KEY);
    let last = market(&[etf()])
        .with_header("cont-yn", "N")
        .with_header("next-key", "");
    let kiwoom = client(&server, [first, last, market(&[kosdaq()]), empty()]).await;

    let symbols = kiwoom.symbols().await.unwrap();

    let listings: Vec<Listing> = symbols.iter().map(|listed| listed.listing).collect();
    assert_eq!(listings, [Listing::Kospi, Listing::Kospi, Listing::Kosdaq]);
    let requests = requests(&server);
    assert_eq!(requests.len(), 4);
    assert_eq!(sent(&requests[1]), json!({"mrkt_tp": "0"}));
    assert_eq!(requests[1].header("cont-yn"), Some("Y"));
    assert_eq!(requests[1].header("next-key"), Some(NEXT_KEY));
    assert_eq!(requests[2].header("cont-yn"), None);
}

#[tokio::test]
async fn kiwoom_symbol_12_a_market_that_never_finishes_is_an_error() {
    let server = FakeServer::start().await;
    let endless = (0..30).map(|_| {
        market(&[samsung()])
            .with_header("cont-yn", "Y")
            .with_header("next-key", NEXT_KEY)
    });
    let kiwoom = client(&server, endless).await;

    let error = kiwoom.symbols().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("20 requests"), "{error}");
    assert_eq!(requests(&server).len(), 20);
}

#[tokio::test]
async fn kiwoom_symbol_13_a_base_price_of_zero_is_none() {
    // A halted symbol, as measured.
    let listed = one(with(samsung(), "lastPrice", json!("00000000"))).await;

    assert_eq!(listed.base_price, None);
    assert!(listed.state.is_some());
}

#[tokio::test]
async fn kiwoom_symbol_14_a_halt_and_an_administrative_issue_are_read_from_both_fields() {
    // (auditInfo, state, halted, administrative issue), each combination as measured.
    let cases = [
        ("정상", "증거금20%|담보대출|신용가능", false, false),
        ("관리종목", "증거금100%|관리종목", false, true),
        ("거래정지", "증거금100%|관리종목", true, true),
        ("거래정지", "증거금100%|거래정지", true, false),
        ("투자경고", "증거금100%", false, false),
        ("단기과열", "증거금40%|담보대출|신용가능", false, false),
        ("투자주의환기종목", "증거금100%", false, false),
        // Not measured: the state alone, and labels hoga does not know.
        ("정상", "거래정지", true, false),
        ("정상", "증거금100%|관리종목|거래정지", true, true),
        ("새 구분", "새 상태|증거금100%", false, false),
        ("", "", false, false),
        ("거래정지 예정", "비관리종목", false, false),
    ];
    for (audit, state, halted, administrative_issue) in cases {
        let row = with(samsung(), "auditInfo", json!(audit));
        let listed = one(with(row, "state", json!(state))).await;

        let found = listed.state.unwrap();
        assert_eq!(found.halted, halted, "{audit} / {state}");
        assert_eq!(
            found.administrative_issue, administrative_issue,
            "{audit} / {state}"
        );
    }
}

#[tokio::test]
async fn kiwoom_symbol_15_the_warning_follows_the_code() {
    let cases = [
        ("0", None),
        ("1", Some(TradingWarning::EtfCaution)),
        ("2", Some(TradingWarning::Liquidation)),
        ("3", Some(TradingWarning::Overheated)),
        ("4", Some(TradingWarning::InvestmentRisk)),
        ("5", Some(TradingWarning::InvestmentWarning)),
        ("6", Some(TradingWarning::Other)),
        ("", Some(TradingWarning::Other)),
        ("00", Some(TradingWarning::Other)),
    ];
    for (code, warning) in cases {
        let listed = one(with(samsung(), "orderWarning", json!(code))).await;

        assert_eq!(listed.state.unwrap().warning, warning, "{code}");
    }

    // A warning is reported for a halted symbol too, as measured.
    let row = with(samsung(), "auditInfo", json!("거래정지"));
    let listed = one(with(row, "orderWarning", json!("5"))).await;
    let state = listed.state.unwrap();
    assert!(state.halted);
    assert_eq!(state.warning, Some(TradingWarning::InvestmentWarning));
}

#[tokio::test]
async fn kiwoom_symbol_16_fields_that_are_not_read_may_have_any_shape() {
    let mut row = samsung();
    for name in ["upName", "upSizeName", "companyClassName", "marketName"] {
        row = without(row, name);
    }
    let row = with(row, "kind", json!({"letter": "A"}));
    let row = with(row, "added_later", json!([1, 2, 3]));

    let listed = one(row).await;

    assert_eq!(listed.name, "삼성전자");
}

#[tokio::test]
async fn kiwoom_symbol_17_nothing_of_the_answer_is_logged() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [market(&[samsung()]), empty(), empty()]).await;

    kiwoom.symbols().await.unwrap();

    let log = log.text();
    assert!(log.contains("/api/dostk/stkinfo"), "{log}");
    for part in ["삼성전자", "5846278608", "185600"] {
        assert!(!log.contains(part), "{log}");
    }
}
