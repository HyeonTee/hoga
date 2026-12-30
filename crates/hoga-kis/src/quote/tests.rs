//! Tests for the quote query. `kis_quote_N` in a test name refers to `KIS-QUOTE-N` in the spec.
//!
//! The fixtures are responses received from the paper server on 2026-12-18, reduced to their
//! values.

use std::num::NonZeroU32;
use std::time::Duration;

use hoga_core::{
    Amount, LiveReadOnly, LiveTrading, Paper, Percent, Price, PriceChange, Quantity, RateLimiter,
};
use serde_json::{Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Reply};

/// The KRX response for Samsung Electronics. A few fields that are not read are kept.
fn samsung_output() -> Value {
    json!({
        "iscd_stat_cls_code": "55",
        "rprs_mrkt_kor_name": "KOSPI200",
        "stck_prpr": "180800",
        "prdy_vrss": "6800",
        "prdy_vrss_sign": "2",
        "prdy_ctrt": "3.91",
        "acml_tr_pbmn": "3130572104020",
        "acml_vol": "17556721",
        "stck_oprc": "180700",
        "stck_hgpr": "181000",
        "stck_lwpr": "176200",
        "stck_mxpr": "226000",
        "stck_llam": "121800",
        "stck_sdpr": "174000",
        "wghn_avrg_stck_prc": "178311.97",
        "per": "27.54",
        "stck_shrn_iscd": "005930"
    })
}

/// The response for a missing symbol. The symbol code and sign fields are absent and every value
/// is 0.
fn missing_output() -> Value {
    json!({
        "rprs_mrkt_kor_name": "KOSPI",
        "stck_prpr": "0",
        "prdy_vrss": "0",
        "prdy_ctrt": "0.00",
        "acml_tr_pbmn": "0",
        "acml_vol": "0",
        "stck_oprc": "0",
        "stck_hgpr": "0",
        "stck_lwpr": "0",
        "stck_mxpr": "0",
        "stck_llam": "0",
        "stck_sdpr": "0"
    })
}

fn success(output: &Value) -> Reply {
    let body = json!({
        "output": output,
        "rt_cd": "0",
        "msg_cd": "MCA00000",
        "msg1": "정상처리 되었습니다."
    });
    Reply::json(200, &body.to_string())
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

/// The targets (path and query string) of the queries the fake server received. Token issuance
/// requests are left out.
fn quote_targets(server: &FakeServer) -> Vec<String> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.method == "GET")
        .map(|request| request.target)
        .collect()
}

async fn quote_error(output: Value) -> Error {
    let server = FakeServer::start().await;
    let kis = client(&server, [success(&output)]).await;
    kis.quote(samsung()).await.unwrap_err()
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
fn kis_quote_1_every_mode_can_ask_for_a_quote() {
    fn assert_send<T: Send>(_: &T) {}
    fn check<M: Mode>(kis: &Kis<M>) {
        assert_send(&kis.quote(Symbol::kr("005930").unwrap()));
        assert_send(&kis.quote_on(Symbol::kr("005930").unwrap(), Venue::Nxt));
    }

    // Compiling is passing. All three modes have the methods.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kis_quote_6_the_future_is_send_and_can_be_dropped_midway() {
    fn assert_send<T: Send>(_: &T) {}
    let server = FakeServer::start().await;
    let slow = success(&samsung_output()).after(Duration::from_millis(300));
    let kis = client(&server, [slow, success(&samsung_output())]).await;
    assert_send(&kis.quote(samsung()));

    // Drop a query that is waiting for its response.
    let abandoned = tokio::time::timeout(Duration::from_millis(30), kis.quote(samsung())).await;
    assert!(abandoned.is_err());

    // The client is still usable.
    let quote = kis.quote(samsung()).await.unwrap();
    assert_eq!(quote.symbol, samsung());
}

#[tokio::test]
async fn kis_quote_2_quote_asks_krx() {
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [success(&samsung_output()), success(&samsung_output())],
    )
    .await;

    let plain = kis.quote(samsung()).await.unwrap();
    let explicit = kis.quote_on(samsung(), Venue::Krx).await.unwrap();

    assert_eq!(plain, explicit);
    assert_eq!(plain.source, QuoteSource::Venue(Venue::Krx));
    let targets = quote_targets(&server);
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0], targets[1]);
}

#[tokio::test]
async fn kis_quote_3_the_request_is_a_query_with_the_quote_tr_id() {
    let server = FakeServer::start().await;
    let kis = client(&server, [success(&samsung_output())]).await;

    kis.quote(samsung()).await.unwrap();

    let requests = server.requests();
    let request = requests
        .iter()
        .find(|request| request.method == "GET")
        .unwrap();
    assert!(
        request
            .target
            .starts_with("/uapi/domestic-stock/v1/quotations/inquire-price?"),
        "{}",
        request.target
    );
    assert_eq!(request.header("tr_id"), Some("FHKST01010100"));
    assert!(
        request
            .header("authorization")
            .is_some_and(|value| value.starts_with("Bearer "))
    );
    assert!(request.body.is_empty());
}

#[tokio::test]
async fn kis_quote_3_a_failed_query_is_retried_by_the_configured_policy() {
    let server = FakeServer::start().await;
    let limited = Reply::json(
        500,
        r#"{"rt_cd":"1","msg_cd":"EGW00201","msg1":"초당 거래건수를 초과하였습니다."}"#,
    );
    let kis = client_with(&server, retrying(2), [limited, success(&samsung_output())]).await;

    let quote = kis.quote(samsung()).await.unwrap();

    assert_eq!(quote.price, Price::from(180_800_u32));
    assert_eq!(quote_targets(&server).len(), 2);
}

#[tokio::test]
async fn kis_quote_4_the_query_carries_the_code_and_the_market_division() {
    let server = FakeServer::start().await;
    let etf = Symbol::kr("0000J0").unwrap();
    let etf_output = with(samsung_output(), "stck_shrn_iscd", json!("0000J0"));
    let kis = client(
        &server,
        [
            success(&samsung_output()),
            success(&samsung_output()),
            success(&samsung_output()),
            success(&etf_output),
        ],
    )
    .await;

    kis.quote_on(samsung(), Venue::Krx).await.unwrap();
    kis.quote_on(samsung(), Venue::Nxt).await.unwrap();
    kis.quote_on(samsung(), QuoteSource::Consolidated)
        .await
        .unwrap();
    kis.quote(etf).await.unwrap();

    let path = "/uapi/domestic-stock/v1/quotations/inquire-price";
    assert_eq!(
        quote_targets(&server),
        [
            format!("{path}?FID_COND_MRKT_DIV_CODE=J&FID_INPUT_ISCD=005930"),
            format!("{path}?FID_COND_MRKT_DIV_CODE=NX&FID_INPUT_ISCD=005930"),
            format!("{path}?FID_COND_MRKT_DIV_CODE=UN&FID_INPUT_ISCD=005930"),
            format!("{path}?FID_COND_MRKT_DIV_CODE=J&FID_INPUT_ISCD=0000J0"),
        ]
    );
}

#[test]
fn kis_quote_5_every_source_that_exists_today_becomes_a_request() {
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
async fn kis_quote_10_the_measured_response_becomes_a_quote() {
    let server = FakeServer::start().await;
    let kis = client(&server, [success(&samsung_output())]).await;

    let quote = kis.quote(samsung()).await.unwrap();

    assert_eq!(quote.price, Price::from(180_800_u32));
    assert_eq!(quote.change, Some(PriceChange::from(6_800_i32)));
    assert_eq!(quote.change_rate, Some("3.91".parse().unwrap()));
    assert_eq!(quote.open, Some(Price::from(180_700_u32)));
    assert_eq!(quote.high, Some(Price::from(181_000_u32)));
    assert_eq!(quote.low, Some(Price::from(176_200_u32)));
    assert_eq!(quote.base_price, Some(Price::from(174_000_u32)));
    assert_eq!(quote.upper_limit, Some(Price::from(226_000_u32)));
    assert_eq!(quote.lower_limit, Some(Price::from(121_800_u32)));
    assert_eq!(quote.volume, Some(Quantity::from(17_556_721_u32)));
    assert_eq!(quote.turnover, Some(Amount::from(3_130_572_104_020_i64)));
    assert_eq!(Some(quote.price - quote.base_price.unwrap()), quote.change);
}

#[tokio::test]
async fn kis_quote_10_fields_that_are_not_read_do_not_matter() {
    let odd = with(
        with(samsung_output(), "per", json!(null)),
        "wghn_avrg_stck_prc",
        json!({"unexpected": ["shape"]}),
    );
    let bare = json!({
        "stck_shrn_iscd": "005930", "stck_prpr": "1", "prdy_vrss": "0", "prdy_ctrt": "0.00",
        "stck_oprc": "1", "stck_hgpr": "1", "stck_lwpr": "1", "stck_sdpr": "1",
        "stck_mxpr": "1", "stck_llam": "1", "acml_vol": "0", "acml_tr_pbmn": "0"
    });
    let server = FakeServer::start().await;
    let kis = client(&server, [success(&odd), success(&bare)]).await;

    let first = kis.quote(samsung()).await.unwrap();
    let second = kis.quote(samsung()).await.unwrap();

    assert_eq!(first.price, Price::from(180_800_u32));
    assert_eq!(second.price, Price::from(1_u32));
}

#[tokio::test]
async fn kis_quote_11_decimal_values_are_kept_exactly() {
    let output = with(
        with(samsung_output(), "stck_prpr", json!("12.30")),
        "prdy_ctrt",
        json!("-0.10"),
    );
    let server = FakeServer::start().await;
    let kis = client(&server, [success(&output)]).await;

    let quote = kis.quote(samsung()).await.unwrap();

    assert_eq!(quote.price.to_string(), "12.30");
    assert_eq!(quote.change_rate.unwrap().to_string(), "-0.10");
}

#[tokio::test]
async fn kis_quote_12_a_fall_is_a_negative_change_whatever_the_sign_field_says() {
    // The measured response for a symbol that fell had prdy_vrss "-110" and the sign field "5".
    let fallen = with(
        with(samsung_output(), "prdy_vrss", json!("-110")),
        "prdy_ctrt",
        json!("-0.55"),
    );
    let contradicting = with(fallen.clone(), "prdy_vrss_sign", json!("2"));
    let unsigned = without(fallen.clone(), "prdy_vrss_sign");
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            success(&fallen),
            success(&contradicting),
            success(&unsigned),
        ],
    )
    .await;

    for _ in 0..3 {
        let quote = kis.quote(samsung()).await.unwrap();
        assert_eq!(quote.change, Some(PriceChange::from(-110_i32)));
        assert!(quote.change_rate < Some(Percent::ZERO));
    }
}

#[tokio::test]
async fn kis_quote_13_the_quote_carries_the_requested_symbol_and_source() {
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [success(&samsung_output()), success(&samsung_output())],
    )
    .await;

    let nxt = kis.quote_on(samsung(), Venue::Nxt).await.unwrap();
    let all = kis
        .quote_on(samsung(), QuoteSource::Consolidated)
        .await
        .unwrap();

    assert_eq!(nxt.symbol, samsung());
    assert_eq!(nxt.source, QuoteSource::Venue(Venue::Nxt));
    assert_eq!(all.source, QuoteSource::Consolidated);
}

#[tokio::test]
async fn kis_quote_14_a_missing_symbol_is_not_found_instead_of_a_zero_quote() {
    let error = quote_error(missing_output()).await;

    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(error.to_string().contains("venue"), "{error}");
}

#[tokio::test]
async fn kis_quote_14_an_empty_or_non_text_symbol_code_is_not_found() {
    for code in [json!(""), json!(null), json!(5930)] {
        let output = with(samsung_output(), "stck_shrn_iscd", code.clone());

        let error = quote_error(output).await;

        assert_eq!(error.kind(), ErrorKind::NotFound, "{code}");
    }
}

#[tokio::test]
async fn kis_quote_15_a_response_for_another_symbol_is_rejected() {
    let other = with(samsung_output(), "stck_shrn_iscd", json!("000660"));

    let error = quote_error(other).await;

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(!error.to_string().contains("000660"), "{error}");
}

#[tokio::test]
async fn kis_quote_16_each_field_is_required() {
    let fields = [
        "stck_prpr",
        "prdy_vrss",
        "prdy_ctrt",
        "stck_oprc",
        "stck_hgpr",
        "stck_lwpr",
        "stck_sdpr",
        "stck_mxpr",
        "stck_llam",
        "acml_vol",
        "acml_tr_pbmn",
    ];
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        fields.map(|name| success(&without(samsung_output(), name))),
    )
    .await;

    for name in fields {
        let error = kis.quote(samsung()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{name}");
        assert!(error.to_string().contains(name), "{name}: {error}");
    }
}

#[tokio::test]
async fn kis_quote_16_malformed_values_are_decode_errors_that_hide_the_value() {
    let cases = [
        ("stck_prpr", json!("-180800")),
        ("stck_prpr", json!("18O8OO")),
        ("stck_prpr", json!(180_800)),
        ("stck_prpr", json!("")),
        ("stck_prpr", json!(null)),
        ("stck_prpr", json!("1e5")),
        ("stck_prpr", json!(" 180800")),
        ("acml_vol", json!("-1")),
        ("acml_vol", json!("1,000")),
        ("prdy_ctrt", json!("3.91%")),
        ("prdy_vrss", json!("+6800")),
        ("acml_tr_pbmn", json!(["3130572104020"])),
        ("stck_mxpr", json!("99999999999999999999")),
    ];
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        cases
            .iter()
            .map(|(name, value)| success(&with(samsung_output(), name, value.clone()))),
    )
    .await;

    for (name, value) in &cases {
        let error = kis.quote(samsung()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{name} = {value}");
        let message = format!("{error} {error:?}");
        assert!(message.contains(name), "{message}");
        if let Some(text) = value.as_str().filter(|text| text.trim().len() > 3) {
            assert!(!message.contains(text.trim()), "{message}");
        }
    }
}

#[tokio::test]
async fn kis_quote_17_a_missing_or_odd_output_is_a_decode_error() {
    let bodies = [
        json!({"rt_cd": "0", "msg_cd": "MCA00000", "msg1": "ok"}),
        json!({"rt_cd": "0", "output": null}),
        json!({"rt_cd": "0", "output": []}),
        json!({"rt_cd": "0", "output": [samsung_output()]}),
        json!({"rt_cd": "0", "output": "005930"}),
        // An array that lists the values in field order is not read as an object either.
        json!({"rt_cd": "0", "output": [
            "005930", "1", "0", "0.00", "1", "1", "1", "1", "1", "1", "0", "0"
        ]}),
    ];
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        bodies
            .iter()
            .map(|body| Reply::json(200, &body.to_string())),
    )
    .await;

    for body in &bodies {
        let error = kis.quote(samsung()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{body}");
    }
}

// ---- Order of checks ----

#[tokio::test]
async fn kis_quote_20_broker_errors_keep_their_classification() {
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            Reply::json(
                200,
                r#"{"rt_cd":"2","msg_cd":"OPSQ2001","msg1":"ERROR INVALID FID_COND_MRKT_DIV_CODE"}"#,
            ),
            Reply::json(
                500,
                r#"{"rt_cd":"1","msg_cd":"EGW00201","msg1":"초당 거래건수를 초과하였습니다."}"#,
            ),
        ],
    )
    .await;

    let invalid = kis.quote(samsung()).await.unwrap_err();
    let limited = kis.quote(samsung()).await.unwrap_err();

    assert_eq!(invalid.kind(), ErrorKind::InvalidRequest);
    assert_eq!(invalid.broker().unwrap().code(), "OPSQ2001");
    assert_eq!(limited.kind(), ErrorKind::RateLimited);
}

#[tokio::test]
async fn kis_quote_21_a_missing_symbol_code_wins_over_malformed_fields() {
    let broken = with(
        without(missing_output(), "stck_prpr"),
        "acml_vol",
        json!("not a number"),
    );

    let error = quote_error(broken).await;

    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn kis_quote_22_not_found_is_not_retried() {
    let server = FakeServer::start().await;
    let kis = client_with(
        &server,
        retrying(3),
        [success(&missing_output()), success(&samsung_output())],
    )
    .await;

    let error = kis.quote(samsung()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(!error.is_retryable());
    assert_eq!(quote_targets(&server).len(), 1);
}

#[test]
fn kis_quote_23_a_quote_is_a_plain_value() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}

    assert_value::<Quote>();
}
