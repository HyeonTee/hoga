//! Tests for the buying power query. `kiwoom_power_N` in a test name refers to
//! `KIWOOM-POWER-N` in the spec.
//!
//! The fixtures follow responses received from the paper server on 2026-12-22.

use hoga_core::{
    Amount, BuyingPower, LiveReadOnly, LiveTrading, OrderType, Paper, Quantity, RateLimiter,
};
use serde_json::{Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Received, Reply};
use crate::test_log::capture_log;

/// The response for Samsung Electronics at a price of 178900, as measured, without the
/// reuse amounts that are not read.
fn power() -> Value {
    json!({
        "stk_profa_rt": "20%",
        "profa_rt": "40%",
        "aplc_rt": "20%",
        "profa_20ord_alow_amt": "000050000000",
        "profa_20ord_alowq": "000000000279",
        "profa_20pred_reu_amt": "000000000000",
        "profa_30ord_alow_amt": "000033333333",
        "profa_30ord_alowq": "000000000186",
        "profa_40ord_alow_amt": "000025000000",
        "profa_40ord_alowq": "000000000139",
        "profa_50ord_alow_amt": "000020000000",
        "profa_50ord_alowq": "000000000111",
        "profa_60ord_alow_amt": "000016666666",
        "profa_60ord_alowq": "000000000093",
        "profa_100ord_alow_amt": "000010000000",
        "profa_100ord_alowq": "000000000055",
        "min_ord_alow_amt": "000009965000",
        "min_ord_alowq": "000000000055",
        "entr": "000010000000",
        "repl_amt": "000000000000",
        "uncla": "000000000000",
        "ord_alowa": "000009965000",
        "return_code": 0,
        "return_msg": "모의투자 조회완료"
    })
}

/// The quote of a symbol whose upper price limit is 241000.
fn quote() -> Reply {
    Reply::json(
        200,
        &json!({
            "stk_cd": "005930", "high_pric": "185600", "open_pric": "-183900",
            "low_pric": "-178000", "upl_pric": "+241000", "lst_pric": "-130000",
            "base_pric": "185600", "cur_prc": "-178100", "pred_pre": "-7500",
            "flu_rt": "-4.04", "trde_qty": "12075970", "return_code": 0
        })
        .to_string(),
    )
}

/// The quote response for a symbol that does not exist.
fn no_quote() -> Reply {
    Reply::json(200, r#"{"stk_cd":"","cur_prc":"","return_code":0}"#)
}

/// What the paper server answers for a symbol it does not know.
fn failed() -> Reply {
    Reply::json(
        200,
        r#"{"return_msg":"[2000](RC7006:모의투자 조회실패)","return_code":20}"#,
    )
}

fn success(body: &Value) -> Reply {
    Reply::json(200, &body.to_string())
}

fn with(mut body: Value, name: &str, value: Value) -> Value {
    body.as_object_mut().unwrap().insert(name.to_owned(), value);
    body
}

fn without(mut body: Value, name: &str) -> Value {
    body.as_object_mut().unwrap().remove(name);
    body
}

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn limit(price: u32) -> OrderType {
    OrderType::Limit(Price::from(price))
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

async fn power_error(body: Value) -> Error {
    let body = &body;
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(body)]).await;
    kiwoom
        .buying_power(samsung(), limit(178_900))
        .await
        .expect_err(&body.to_string())
}

#[test]
fn kiwoom_power_1_every_mode_can_ask_for_buying_power() {
    fn assert_send<T: Send>(_: &T) {}
    fn check<M: Mode>(kiwoom: &Kiwoom<M>) {
        assert_send(&kiwoom.buying_power(Symbol::kr("005930").unwrap(), OrderType::Market));
    }

    // Compiling is passing. All three modes have the method, and its future is `Send`.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kiwoom_power_2_a_limit_price_of_zero_is_refused_without_a_request() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, []).await;

    let error = kiwoom.buying_power(samsung(), limit(0)).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(requests(&server).is_empty());
}

#[tokio::test]
async fn kiwoom_power_3_the_request_is_a_query_with_the_code_and_the_price() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&power()), success(&power())]).await;
    // A price keeps the scale it was written with. The zeros are not sent.
    let scaled: Price = "178900.0000".parse().unwrap();

    kiwoom
        .buying_power(samsung(), limit(178_900))
        .await
        .unwrap();
    kiwoom
        .buying_power(samsung(), OrderType::Limit(scaled))
        .await
        .unwrap();

    let requests = requests(&server);
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/api/dostk/acnt");
        assert_eq!(request.header("api-id"), Some("kt00011"));
        assert_eq!(sent(request), json!({"stk_cd": "005930", "uv": "178900"}));
    }
}

#[tokio::test]
async fn kiwoom_power_4_the_request_is_retried_like_any_query() {
    let server = FakeServer::start().await;
    server.script([issued(), Reply::json(503, "busy"), success(&power())]);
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

    kiwoom
        .buying_power(samsung(), limit(178_900))
        .await
        .unwrap();

    assert_eq!(requests(&server).len(), 2);
}

#[tokio::test]
async fn kiwoom_power_5_the_measured_response_becomes_buying_power() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&power())]).await;

    let power = kiwoom
        .buying_power(samsung(), limit(178_900))
        .await
        .unwrap();

    assert_eq!(power.symbol, samsung());
    assert_eq!(power.cash, Some(Amount::from(9_965_000_i64)));
    assert_eq!(power.amount, Amount::from(9_965_000_i64));
    assert_eq!(power.quantity, Some(Quantity::from(55_u32)));
    assert_eq!(power.unit_price, Some(Price::from(178_900_u32)));
    assert_eq!(power.margin_amount, Some(Amount::from(50_000_000_i64)));
    assert_eq!(power.margin_quantity, Some(Quantity::from(279_u32)));
}

#[tokio::test]
async fn kiwoom_power_5_missing_or_malformed_fields_are_decode_errors_that_hide_the_value() {
    for name in [
        "aplc_rt",
        "ord_alowa",
        "min_ord_alow_amt",
        "min_ord_alowq",
        "profa_20ord_alow_amt",
        "profa_20ord_alowq",
    ] {
        let error = power_error(without(power(), name)).await;

        assert_eq!(error.kind(), ErrorKind::Decode, "{name}");
        assert!(error.to_string().contains(name), "{name}: {error}");
    }

    let cases = [
        ("ord_alowa", json!(9_965_000)),
        ("ord_alowa", json!("")),
        ("min_ord_alow_amt", json!("-00009965000")),
        ("min_ord_alowq", json!("-00000000055")),
        ("min_ord_alowq", json!("55주")),
        ("profa_20ord_alow_amt", json!(null)),
        ("profa_20ord_alowq", json!("0000000279주")),
        ("aplc_rt", json!("25%")),
        ("aplc_rt", json!("20")),
        ("aplc_rt", json!("")),
        ("aplc_rt", json!(20)),
    ];
    for (name, value) in &cases {
        let error = power_error(with(power(), name, value.clone())).await;

        assert_eq!(error.kind(), ErrorKind::Decode, "{name} = {value}");
        let message = format!("{error} {error:?}");
        assert!(message.contains(name), "{message}");
        if let Some(text) = value.as_str().filter(|text| text.len() > 3) {
            assert!(!message.contains(text), "{message}");
        }
    }
}

#[tokio::test]
async fn kiwoom_power_5_fields_of_other_margin_rates_do_not_matter() {
    let mut odd = power();
    for name in [
        "profa_30ord_alow_amt",
        "profa_30ord_alowq",
        "profa_100ord_alow_amt",
        "profa_100ord_alowq",
        "entr",
        "stk_profa_rt",
    ] {
        odd = with(odd, name, json!({"unexpected": true}));
    }
    odd = without(odd, "profa_60ord_alowq");
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&odd), success(&power())]).await;

    let from_odd = kiwoom
        .buying_power(samsung(), limit(178_900))
        .await
        .unwrap();
    let plain = kiwoom
        .buying_power(samsung(), limit(178_900))
        .await
        .unwrap();

    assert_eq!(from_odd, plain);
}

#[tokio::test]
async fn kiwoom_power_6_a_rejection_for_a_symbol_that_does_not_exist_is_not_found() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [failed(), no_quote()]).await;

    let error = kiwoom
        .buying_power(samsung(), limit(178_900))
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::NotFound);
    let requests = requests(&server);
    assert_eq!(requests[1].header("api-id"), Some("ka10001"));
    assert_eq!(sent(&requests[1]), json!({"stk_cd": "005930"}));
}

#[tokio::test]
async fn kiwoom_power_6_a_rejection_for_a_symbol_that_exists_is_returned_as_it_is() {
    let server = FakeServer::start().await;
    // The second check fails outright: the first error still stands.
    let kiwoom = client(
        &server,
        [failed(), quote(), failed(), Reply::json(500, "oops")],
    )
    .await;

    for _ in 0..2 {
        let error = kiwoom
            .buying_power(samsung(), limit(178_900))
            .await
            .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Other);
        assert_eq!(error.broker().unwrap().code(), "20");
    }
}

#[tokio::test]
async fn kiwoom_power_6_a_classified_error_is_not_checked_against_the_quote() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [
            Reply::json(
                200,
                r#"{"return_msg":"입력 값 오류입니다[1511:필수 입력 값에 값이 존재하지 않습니다. 필수입력 파라미터=stk_cd]","return_code":2}"#,
            ),
            Reply::json(
                429,
                r#"{"return_msg":"허용된 요청 개수를 초과하였습니다[1700:허용된 API 요청 개수를 초과하였습니다. 유량=1, API ID=kt00011]","return_code":5}"#,
            ),
        ],
    )
    .await;

    let invalid = kiwoom
        .buying_power(samsung(), limit(178_900))
        .await
        .unwrap_err();
    let limited = kiwoom
        .buying_power(samsung(), limit(178_900))
        .await
        .unwrap_err();

    assert_eq!(invalid.kind(), ErrorKind::InvalidRequest);
    assert_eq!(limited.kind(), ErrorKind::RateLimited);
    assert_eq!(requests(&server).len(), 2);
}

#[tokio::test]
async fn kiwoom_power_7_nothing_of_the_answer_is_logged() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&power())]).await;

    kiwoom
        .buying_power(samsung(), limit(178_900))
        .await
        .unwrap();

    let log = log.text();
    assert!(log.contains("/api/dostk/acnt"), "{log}");
    for figure in ["9965000", "50000000", "000000000279"] {
        assert!(!log.contains(figure), "{log}");
    }
}

#[test]
fn kiwoom_power_8_buying_power_is_a_plain_value() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}
    fn assert_key<T: Copy + std::hash::Hash + Eq>() {}

    assert_value::<BuyingPower>();
    assert_key::<OrderType>();
}

#[tokio::test]
async fn kiwoom_power_9_a_market_order_is_asked_about_at_the_krx_upper_price_limit() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [quote(), success(&power())]).await;

    let power = kiwoom
        .buying_power(samsung(), OrderType::Market)
        .await
        .unwrap();

    assert_eq!(power.unit_price, Some(Price::from(241_000_u32)));
    let requests = requests(&server);
    assert_eq!(requests[0].header("api-id"), Some("ka10001"));
    assert_eq!(sent(&requests[0]), json!({"stk_cd": "005930"}));
    assert_eq!(requests[1].header("api-id"), Some("kt00011"));
    assert_eq!(
        sent(&requests[1]),
        json!({"stk_cd": "005930", "uv": "241000"})
    );
}

#[tokio::test]
async fn kiwoom_power_9_a_market_order_for_a_missing_symbol_stops_at_the_quote() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [no_quote()]).await;

    let error = kiwoom
        .buying_power(samsung(), OrderType::Market)
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(requests(&server).len(), 1);
}

#[tokio::test]
async fn kiwoom_power_9_an_upper_price_limit_of_zero_is_a_decode_error() {
    let server = FakeServer::start().await;
    let no_limit = json!({
        "stk_cd": "005930", "high_pric": "0", "open_pric": "0", "low_pric": "0",
        "upl_pric": "0", "lst_pric": "0", "base_pric": "0", "cur_prc": "0",
        "pred_pre": "0", "flu_rt": "0.00", "trde_qty": "0", "return_code": 0
    });
    let kiwoom = client(&server, [success(&no_limit)]).await;

    let error = kiwoom
        .buying_power(samsung(), OrderType::Market)
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert_eq!(requests(&server).len(), 1);
}

#[tokio::test]
async fn kiwoom_power_10_the_margin_values_are_those_of_the_applied_rate() {
    let cases = [
        ("20%", 50_000_000_i64, 279_u32),
        ("30%", 33_333_333, 186),
        ("40%", 25_000_000, 139),
        ("50%", 20_000_000, 111),
        ("60%", 16_666_666, 93),
        ("100%", 10_000_000, 55),
    ];
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        cases.map(|(rate, _, _)| success(&with(power(), "aplc_rt", json!(rate)))),
    )
    .await;

    for (rate, amount, quantity) in cases {
        let power = kiwoom
            .buying_power(samsung(), limit(178_900))
            .await
            .unwrap();

        assert_eq!(power.margin_amount, Some(Amount::from(amount)), "{rate}");
        assert_eq!(
            power.margin_quantity,
            Some(Quantity::from(quantity)),
            "{rate}"
        );
        // The values without margin buying do not depend on the rate.
        assert_eq!(power.quantity, Some(Quantity::from(55_u32)));
    }
}
