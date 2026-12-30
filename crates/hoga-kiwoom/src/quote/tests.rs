//! Tests for the quote query. `kiwoom_quote_N` in a test name refers to `KIWOOM-QUOTE-N` in the spec.
//!
//! The fixtures are responses received from the paper server on 2026-12-22, reduced to the
//! fields that matter.

use std::num::NonZeroU32;
use std::time::Duration;

use hoga_core::{
    LiveReadOnly, LiveTrading, Paper, Percent, Price, PriceChange, Quantity, RateLimiter,
};
use serde_json::{Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Reply};

/// The KRX response for Samsung Electronics. A few fields that are not read are kept.
fn samsung_output() -> Value {
    json!({
        "stk_cd": "005930",
        "stk_nm": "삼성전자",
        "per": "27.13",
        "250hgst": "+374500",
        "high_pric": "185600",
        "open_pric": "-183900",
        "low_pric": "-178000",
        "upl_pric": "+241000",
        "lst_pric": "-130000",
        "base_pric": "185600",
        "exp_cntr_pric": "",
        "cur_prc": "-178100",
        "pre_sig": "5",
        "pred_pre": "-7500",
        "flu_rt": "-4.04",
        "trde_qty": "12075970",
        "trde_pre": "-60.71",
        "return_code": 0,
        "return_msg": "정상적으로 처리되었습니다"
    })
}

/// The response for a missing symbol: a success in which every field is an empty string.
fn missing_output() -> Value {
    json!({
        "stk_cd": "",
        "stk_nm": "",
        "high_pric": "",
        "open_pric": "",
        "low_pric": "",
        "upl_pric": "",
        "lst_pric": "",
        "base_pric": "",
        "cur_prc": "",
        "pre_sig": "",
        "pred_pre": "",
        "flu_rt": "",
        "trde_qty": "",
        "return_code": 0,
        "return_msg": "정상적으로 처리되었습니다"
    })
}

fn success(output: &Value) -> Reply {
    Reply::json(200, &output.to_string())
}

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn retrying(max_attempts: u32) -> RetryPolicy {
    RetryPolicy::default()
        .with_max_attempts(NonZeroU32::new(max_attempts).unwrap())
        .with_base_delay(Duration::from_millis(1))
        .with_max_delay(Duration::from_millis(1))
}

/// A client that already holds a token. The rate limit is turned off.
async fn client_with(
    server: &FakeServer,
    retry: RetryPolicy,
    replies: impl IntoIterator<Item = Reply>,
) -> Kiwoom<Paper> {
    server.script(std::iter::once(issued()).chain(replies));
    paper(server)
        .rate_limiter(RateLimiter::unlimited())
        .retry(retry)
        .token_in_memory()
        .build()
        .await
        .unwrap()
}

async fn client(server: &FakeServer, replies: impl IntoIterator<Item = Reply>) -> Kiwoom<Paper> {
    client_with(server, RetryPolicy::none(), replies).await
}

/// The bodies of the queries the fake server received. Token issuance requests are left out.
fn quote_bodies(server: &FakeServer) -> Vec<Value> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.target == "/api/dostk/stkinfo")
        .map(|request| serde_json::from_slice(&request.body).unwrap())
        .collect()
}

async fn quote_error(output: Value) -> Error {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&output)]).await;
    kiwoom.quote(samsung()).await.unwrap_err()
}

fn without(mut output: Value, name: &str) -> Value {
    output.as_object_mut().unwrap().remove(name);
    output
}

fn with(mut output: Value, name: &str, value: Value) -> Value {
    output
        .as_object_mut()
        .unwrap()
        .insert(name.to_owned(), value);
    output
}

// ---- Requests ----

#[test]
fn kiwoom_quote_1_every_mode_can_ask_for_a_quote() {
    fn assert_send<T: Send>(_: &T) {}
    fn check<M: Mode>(kiwoom: &Kiwoom<M>) {
        assert_send(&kiwoom.quote(Symbol::kr("005930").unwrap()));
        assert_send(&kiwoom.quote_on(Symbol::kr("005930").unwrap(), Venue::Nxt));
    }

    // Compiling is passing. All three modes have the methods.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kiwoom_quote_6_the_future_is_send_and_can_be_dropped_midway() {
    fn assert_send<T: Send>(_: &T) {}
    let server = FakeServer::start().await;
    let slow = success(&samsung_output()).after(Duration::from_millis(300));
    let kiwoom = client(&server, [slow, success(&samsung_output())]).await;
    assert_send(&kiwoom.quote(samsung()));

    // Drop a query that is waiting for its response.
    let abandoned = tokio::time::timeout(Duration::from_millis(30), kiwoom.quote(samsung())).await;
    assert!(abandoned.is_err());

    // The client is still usable.
    let quote = kiwoom.quote(samsung()).await.unwrap();
    assert_eq!(quote.symbol, samsung());
}

#[tokio::test]
async fn kiwoom_quote_2_quote_asks_krx() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [success(&samsung_output()), success(&samsung_output())],
    )
    .await;

    let plain = kiwoom.quote(samsung()).await.unwrap();
    let explicit = kiwoom.quote_on(samsung(), Venue::Krx).await.unwrap();

    assert_eq!(plain, explicit);
    assert_eq!(plain.source, QuoteSource::Venue(Venue::Krx));
    let bodies = quote_bodies(&server);
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[0], bodies[1]);
}

#[tokio::test]
async fn kiwoom_quote_3_the_request_is_a_query_with_the_quote_api_id() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&samsung_output())]).await;

    kiwoom.quote(samsung()).await.unwrap();

    let requests = server.requests();
    let request = requests
        .iter()
        .find(|request| request.target != "/oauth2/token")
        .unwrap();
    assert_eq!(request.method, "POST");
    assert_eq!(request.target, "/api/dostk/stkinfo");
    assert_eq!(request.header("api-id"), Some("ka10001"));
    assert!(
        request
            .header("authorization")
            .is_some_and(|value| value.starts_with("Bearer "))
    );
}

#[tokio::test]
async fn kiwoom_quote_3_a_failed_query_is_retried_by_the_configured_policy() {
    let server = FakeServer::start().await;
    let limited = Reply::json(
        429,
        r#"{"return_msg":"허용된 요청 개수를 초과하였습니다[1700:허용된 API 요청 개수를 초과하였습니다. 유량=1, API ID=ka10001]","return_code":5}"#,
    );
    let kiwoom = client_with(&server, retrying(2), [limited, success(&samsung_output())]).await;

    let quote = kiwoom.quote(samsung()).await.unwrap();

    assert_eq!(quote.price, Price::from(178_100_u32));
    assert_eq!(quote_bodies(&server).len(), 2);
}

#[tokio::test]
async fn kiwoom_quote_4_the_body_carries_the_code_with_the_venue_suffix() {
    let server = FakeServer::start().await;
    let etf = Symbol::kr("0000J0").unwrap();
    let echoing = |code: &str| success(&with(samsung_output(), "stk_cd", json!(code)));
    let kiwoom = client(
        &server,
        [
            echoing("005930"),
            echoing("005930_NX"),
            echoing("005930_AL"),
            echoing("0000J0"),
        ],
    )
    .await;

    kiwoom.quote_on(samsung(), Venue::Krx).await.unwrap();
    kiwoom.quote_on(samsung(), Venue::Nxt).await.unwrap();
    kiwoom
        .quote_on(samsung(), QuoteSource::Consolidated)
        .await
        .unwrap();
    kiwoom.quote(etf).await.unwrap();

    assert_eq!(
        quote_bodies(&server),
        [
            json!({"stk_cd": "005930"}),
            json!({"stk_cd": "005930_NX"}),
            json!({"stk_cd": "005930_AL"}),
            json!({"stk_cd": "0000J0"}),
        ]
    );
}

#[test]
fn kiwoom_quote_5_every_source_that_exists_today_becomes_a_request() {
    // An unknown venue cannot be built until the `#[non_exhaustive]` enum in `hoga-core` gains a
    // variant. Every value that can be built today becomes a request.
    for source in [
        QuoteSource::Venue(Venue::Krx),
        QuoteSource::Venue(Venue::Nxt),
        QuoteSource::Consolidated,
    ] {
        assert!(request(samsung(), source).is_ok(), "{source:?}");
    }
}

// ---- Responses ----

#[tokio::test]
async fn kiwoom_quote_10_the_measured_response_becomes_a_quote() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&samsung_output())]).await;

    let quote = kiwoom.quote(samsung()).await.unwrap();

    assert_eq!(quote.price, Price::from(178_100_u32));
    assert_eq!(quote.change, Some(PriceChange::from(-7_500_i32)));
    assert_eq!(quote.change_rate, Some("-4.04".parse().unwrap()));
    assert_eq!(quote.open, Some(Price::from(183_900_u32)));
    assert_eq!(quote.high, Some(Price::from(185_600_u32)));
    assert_eq!(quote.low, Some(Price::from(178_000_u32)));
    assert_eq!(quote.base_price, Some(Price::from(185_600_u32)));
    assert_eq!(quote.upper_limit, Some(Price::from(241_000_u32)));
    assert_eq!(quote.lower_limit, Some(Price::from(130_000_u32)));
    assert_eq!(quote.volume, Some(Quantity::from(12_075_970_u32)));
    assert_eq!(Some(quote.price - quote.base_price.unwrap()), quote.change);
}

#[tokio::test]
async fn kiwoom_quote_10_fields_that_are_not_read_do_not_matter() {
    let odd = with(
        with(samsung_output(), "per", json!(null)),
        "250hgst",
        json!({"unexpected": ["shape"]}),
    );
    let bare = json!({
        "stk_cd": "005930", "cur_prc": "1", "pred_pre": "0", "flu_rt": "0.00",
        "open_pric": "1", "high_pric": "1", "low_pric": "1", "base_pric": "1",
        "upl_pric": "1", "lst_pric": "1", "trde_qty": "0", "return_code": 0
    });
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&odd), success(&bare)]).await;

    let first = kiwoom.quote(samsung()).await.unwrap();
    let second = kiwoom.quote(samsung()).await.unwrap();

    assert_eq!(first.price, Price::from(178_100_u32));
    assert_eq!(second.price, Price::from(1_u32));
}

#[tokio::test]
async fn kiwoom_quote_11_decimal_values_are_kept_exactly() {
    let output = with(
        with(samsung_output(), "cur_prc", json!("12.30")),
        "flu_rt",
        json!("-0.10"),
    );
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&output)]).await;

    let quote = kiwoom.quote(samsung()).await.unwrap();

    assert_eq!(quote.price.to_string(), "12.30");
    assert_eq!(quote.change_rate.unwrap().to_string(), "-0.10");
}

#[tokio::test]
async fn kiwoom_quote_12_the_direction_prefix_of_a_price_is_dropped() {
    // Measured: a price below the previous close has `-`, one above it has `+`, and one equal
    // to it has no prefix.
    let risen = with(
        with(
            with(samsung_output(), "cur_prc", json!("+20985")),
            "pred_pre",
            json!("+125"),
        ),
        "flu_rt",
        json!("+0.60"),
    );
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&samsung_output()), success(&risen)]).await;

    let fallen = kiwoom.quote(samsung()).await.unwrap();
    let risen = kiwoom.quote(samsung()).await.unwrap();

    // Prices are never negative.
    assert_eq!(fallen.price, Price::from(178_100_u32));
    assert_eq!(fallen.open, Some(Price::from(183_900_u32)));
    assert_eq!(fallen.lower_limit, Some(Price::from(130_000_u32)));
    assert_eq!(fallen.upper_limit, Some(Price::from(241_000_u32)));
    assert_eq!(risen.price, Price::from(20_985_u32));
    // The change and the change rate keep their sign.
    assert_eq!(fallen.change, Some(PriceChange::from(-7_500_i32)));
    assert!(fallen.change_rate < Some(Percent::ZERO));
    assert_eq!(risen.change, Some(PriceChange::from(125_i32)));
    assert_eq!(risen.change_rate, Some("0.60".parse().unwrap()));
}

#[tokio::test]
async fn kiwoom_quote_13_the_quote_carries_the_requested_symbol_and_source() {
    let server = FakeServer::start().await;
    let echoing = |code: &str| success(&with(samsung_output(), "stk_cd", json!(code)));
    let kiwoom = client(&server, [echoing("005930_NX"), echoing("005930_AL")]).await;

    let nxt = kiwoom.quote_on(samsung(), Venue::Nxt).await.unwrap();
    let all = kiwoom
        .quote_on(samsung(), QuoteSource::Consolidated)
        .await
        .unwrap();

    assert_eq!(nxt.symbol, samsung());
    assert_eq!(nxt.source, QuoteSource::Venue(Venue::Nxt));
    assert_eq!(all.source, QuoteSource::Consolidated);
}

#[tokio::test]
async fn kiwoom_quote_14_a_missing_symbol_is_not_found_instead_of_a_zero_quote() {
    let error = quote_error(missing_output()).await;

    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(error.to_string().contains("venue"), "{error}");
}

#[tokio::test]
async fn kiwoom_quote_14_an_empty_or_non_text_symbol_code_is_not_found() {
    for code in [json!(""), json!(null), json!(5930)] {
        let output = with(samsung_output(), "stk_cd", code.clone());

        let error = quote_error(output).await;

        assert_eq!(error.kind(), ErrorKind::NotFound, "{code}");
    }
}

#[tokio::test]
async fn kiwoom_quote_15_a_response_for_another_symbol_or_venue_is_rejected() {
    for code in ["000660", "005930_NX", "005930_AL"] {
        let other = with(samsung_output(), "stk_cd", json!(code));

        let error = quote_error(other).await;

        assert_eq!(error.kind(), ErrorKind::Decode, "{code}");
        assert!(!error.to_string().contains(code), "{error}");
    }
}

#[tokio::test]
async fn kiwoom_quote_16_each_field_is_required() {
    let fields = [
        "cur_prc",
        "pred_pre",
        "flu_rt",
        "open_pric",
        "high_pric",
        "low_pric",
        "base_pric",
        "upl_pric",
        "lst_pric",
        "trde_qty",
    ];
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        fields.map(|name| success(&without(samsung_output(), name))),
    )
    .await;

    for name in fields {
        let error = kiwoom.quote(samsung()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{name}");
        assert!(error.to_string().contains(name), "{name}: {error}");
    }
}

#[tokio::test]
async fn kiwoom_quote_16_malformed_values_are_decode_errors_that_hide_the_value() {
    let cases = [
        ("cur_prc", json!("--178100")),
        ("cur_prc", json!("+-178100")),
        ("cur_prc", json!("18O8OO")),
        ("cur_prc", json!(178_100)),
        ("cur_prc", json!("")),
        ("cur_prc", json!("-")),
        ("cur_prc", json!(null)),
        ("cur_prc", json!("1e5")),
        ("cur_prc", json!(" 178100")),
        ("trde_qty", json!("-1")),
        ("trde_qty", json!("+1")),
        ("trde_qty", json!("1,000")),
        ("flu_rt", json!("3.91%")),
        ("flu_rt", json!("++3.91")),
        ("pred_pre", json!("-+7500")),
        ("pred_pre", json!("--7500")),
        ("pred_pre", json!(["-7500"])),
        ("upl_pric", json!("99999999999999999999")),
    ];
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        cases
            .iter()
            .map(|(name, value)| success(&with(samsung_output(), name, value.clone()))),
    )
    .await;

    for (name, value) in &cases {
        let error = kiwoom.quote(samsung()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{name} = {value}");
        let message = format!("{error} {error:?}");
        assert!(message.contains(name), "{message}");
        if let Some(text) = value.as_str().filter(|text| text.trim().len() > 3) {
            assert!(!message.contains(text.trim()), "{message}");
        }
    }
}

#[tokio::test]
async fn kiwoom_quote_16_a_success_without_the_fields_is_a_decode_error() {
    let bodies = [
        r#"{"return_code":0,"stk_cd":"005930"}"#,
        r#"[{"return_code":0}]"#,
    ];
    let server = FakeServer::start().await;
    let kiwoom = client(&server, bodies.map(|body| Reply::json(200, body))).await;

    for body in bodies {
        let error = kiwoom.quote(samsung()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{body}");
    }
}

// ---- Order of checks ----

#[tokio::test]
async fn kiwoom_quote_20_broker_errors_keep_their_classification() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [
            Reply::json(
                200,
                r#"{"return_msg":"입력 값 오류입니다[1511:필수 입력 값에 값이 존재하지 않습니다. 필수항목=stk_cd]","return_code":2}"#,
            ),
            Reply::json(
                429,
                r#"{"return_msg":"허용된 요청 개수를 초과하였습니다[1700:허용된 API 요청 개수를 초과하였습니다. 유량=1, API ID=ka10001]","return_code":5}"#,
            ),
        ],
    )
    .await;

    let invalid = kiwoom.quote(samsung()).await.unwrap_err();
    let limited = kiwoom.quote(samsung()).await.unwrap_err();

    assert_eq!(invalid.kind(), ErrorKind::InvalidRequest);
    assert_eq!(invalid.broker().unwrap().code(), "1511");
    assert_eq!(limited.kind(), ErrorKind::RateLimited);
}

#[tokio::test]
async fn kiwoom_quote_21_a_missing_symbol_code_wins_over_malformed_fields() {
    let broken = with(
        without(missing_output(), "cur_prc"),
        "trde_qty",
        json!("not a number"),
    );

    let error = quote_error(broken).await;

    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn kiwoom_quote_22_not_found_is_not_retried() {
    let server = FakeServer::start().await;
    let kiwoom = client_with(
        &server,
        retrying(3),
        [success(&missing_output()), success(&samsung_output())],
    )
    .await;

    let error = kiwoom.quote(samsung()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(!error.is_retryable());
    assert_eq!(quote_bodies(&server).len(), 1);
}

#[test]
fn kiwoom_quote_23_a_quote_is_a_plain_value() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}

    assert_value::<Quote>();
}
