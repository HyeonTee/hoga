//! Tests for the order book query. `kis_book_N` in a test name refers to `KIS-BOOK-N` in the
//! spec.
//!
//! The fixtures are responses received from the paper server during market hours on 2026-12-21,
//! reduced to their values.

use std::time::Duration;

use hoga_core::{LiveReadOnly, LiveTrading, Paper, RateLimiter};
use serde_json::{Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Reply};

const ASK_QUANTITIES: [u32; 10] = [
    1640, 18925, 29892, 20071, 18585, 45935, 20426, 9617, 11652, 20486,
];
const BID_QUANTITIES: [u32; 10] = [7277, 5619, 4891, 4457, 4963, 4145, 4067, 3185, 892, 7092];

/// The KRX `output1` for Samsung Electronics. Asks rise from 181000 in steps of 100 won and bids
/// fall from 180900 in steps of 100 won. Fields that are not read are kept.
fn samsung_levels() -> Value {
    let mut output = json!({
        "aspr_acpt_hour": "120103",
        "total_askp_rsqn": "197229",
        "total_bidp_rsqn": "46588",
        "total_askp_rsqn_icdc": "37",
        "total_bidp_rsqn_icdc": "-33",
        "ovtm_total_askp_rsqn": "0",
        "ovtm_total_bidp_rsqn": "0",
        "ntby_aspr_rsqn": "-150641",
        "new_mkop_cls_code": "20"
    });
    let fields = output.as_object_mut().unwrap();
    for (index, (ask, bid)) in ASK_QUANTITIES.into_iter().zip(BID_QUANTITIES).enumerate() {
        let level = index + 1;
        let step = u32::try_from(index).unwrap() * 100;
        fields.insert(format!("askp{level}"), json!((181_000 + step).to_string()));
        fields.insert(format!("bidp{level}"), json!((180_900 - step).to_string()));
        fields.insert(format!("askp_rsqn{level}"), json!(ask.to_string()));
        fields.insert(format!("bidp_rsqn{level}"), json!(bid.to_string()));
        // Change in quantity. The name begins the same way as the quantity field.
        fields.insert(format!("askp_rsqn_icdc{level}"), json!("35"));
        fields.insert(format!("bidp_rsqn_icdc{level}"), json!("-2000"));
    }
    output
}

fn samsung_summary() -> Value {
    json!({
        "antc_mkop_cls_code": "112",
        "stck_prpr": "180900",
        "stck_sdpr": "178100",
        "antc_cnpr": "180500",
        "antc_vol": "553670",
        "stck_shrn_iscd": "005930",
        "vi_cls_code": "N"
    })
}

fn reply(body: &Value) -> Reply {
    Reply::json(200, &body.to_string())
}

fn success(output1: &Value, output2: &Value) -> Reply {
    reply(&json!({
        "output1": output1,
        "output2": output2,
        "rt_cd": "0",
        "msg_cd": "MCA00000",
        "msg1": "정상처리 되었습니다."
    }))
}

fn samsung_reply() -> Reply {
    success(&samsung_levels(), &samsung_summary())
}

/// The response for a missing symbol. `output1` is empty and `output2` has no symbol code.
fn missing_reply() -> Reply {
    success(
        &json!({}),
        &json!({"stck_prpr": "0", "stck_sdpr": "0", "antc_cnpr": "0", "vi_cls_code": "N"}),
    )
}

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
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
fn targets(server: &FakeServer) -> Vec<String> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.method == "GET")
        .map(|request| request.target)
        .collect()
}

async fn book_of(reply: Reply) -> Result<OrderBook> {
    let server = FakeServer::start().await;
    let kis = client(&server, [reply]).await;
    kis.order_book(samsung()).await
}

fn with(mut output: Value, name: &str, value: Value) -> Value {
    output
        .as_object_mut()
        .unwrap()
        .insert(name.to_owned(), value);
    output
}

fn without(mut output: Value, name: &str) -> Value {
    output.as_object_mut().unwrap().remove(name);
    output
}

fn level(price: u32, quantity: u32) -> Level {
    Level {
        price: Price::from(price),
        quantity: Quantity::from(quantity),
    }
}

// ---- Requests ----

#[test]
fn kis_book_1_every_mode_can_ask_for_an_order_book() {
    fn assert_send<T: Send>(_: &T) {}
    fn check<M: Mode>(kis: &Kis<M>) {
        assert_send(&kis.order_book(Symbol::kr("005930").unwrap()));
        assert_send(&kis.order_book_on(Symbol::kr("005930").unwrap(), Venue::Nxt));
    }

    // Compiling is passing. All three modes have the methods.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kis_book_1_a_query_dropped_midway_leaves_the_client_usable() {
    let server = FakeServer::start().await;
    let slow = samsung_reply().after(Duration::from_millis(300));
    let kis = client(&server, [slow, samsung_reply()]).await;

    let abandoned =
        tokio::time::timeout(Duration::from_millis(30), kis.order_book(samsung())).await;
    assert!(abandoned.is_err());

    let book = kis.order_book(samsung()).await.unwrap();
    assert_eq!(book.symbol, samsung());
}

#[tokio::test]
async fn kis_book_2_order_book_asks_krx() {
    let server = FakeServer::start().await;
    let kis = client(&server, [samsung_reply(), samsung_reply()]).await;

    let plain = kis.order_book(samsung()).await.unwrap();
    let krx = kis.order_book_on(samsung(), Venue::Krx).await.unwrap();

    assert_eq!(plain, krx);
    assert_eq!(plain.source, QuoteSource::Venue(Venue::Krx));
    let targets = targets(&server);
    assert_eq!(targets[0], targets[1]);
}

#[tokio::test]
async fn kis_book_3_the_request_is_a_query_with_the_order_book_tr_id() {
    let server = FakeServer::start().await;
    let etf = Symbol::kr("0000J0").unwrap();
    let etf_summary = with(samsung_summary(), "stck_shrn_iscd", json!("0000J0"));
    let kis = client(
        &server,
        [samsung_reply(), success(&samsung_levels(), &etf_summary)],
    )
    .await;

    kis.order_book(samsung()).await.unwrap();
    kis.order_book(etf).await.unwrap();

    let path = "/uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn";
    assert_eq!(
        targets(&server),
        [
            format!("{path}?FID_COND_MRKT_DIV_CODE=J&FID_INPUT_ISCD=005930"),
            format!("{path}?FID_COND_MRKT_DIV_CODE=J&FID_INPUT_ISCD=0000J0"),
        ]
    );
    let requests = server.requests();
    let request = requests
        .iter()
        .find(|request| request.method == "GET")
        .unwrap();
    assert_eq!(request.header("tr_id"), Some("FHKST01010200"));
    assert!(
        request
            .header("authorization")
            .is_some_and(|value| value.starts_with("Bearer "))
    );
    assert!(request.body.is_empty());
}

#[tokio::test]
async fn kis_book_3_a_failed_query_is_retried_by_the_configured_policy() {
    let server = FakeServer::start().await;
    let limited = Reply::json(
        500,
        r#"{"rt_cd":"1","msg_cd":"EGW00201","msg1":"초당 거래건수를 초과하였습니다."}"#,
    );
    let retry = RetryPolicy::default()
        .with_max_attempts(std::num::NonZeroU32::new(2).unwrap())
        .with_base_delay(Duration::from_millis(1))
        .with_max_delay(Duration::from_millis(1));
    let kis = client_with(&server, retry, [limited, samsung_reply()]).await;

    kis.order_book(samsung()).await.unwrap();

    assert_eq!(targets(&server).len(), 2);
}

#[tokio::test]
async fn kis_book_4_every_source_that_exists_today_becomes_a_request() {
    // A symbol outside the Korean market or an unknown venue cannot be built until the
    // `#[non_exhaustive]` enums in `hoga-core` gain variants. Every value that can be built today
    // becomes a request.
    let server = FakeServer::start().await;
    let kis = client(&server, [samsung_reply(), samsung_reply(), samsung_reply()]).await;

    for source in [
        QuoteSource::Venue(Venue::Krx),
        QuoteSource::Venue(Venue::Nxt),
        QuoteSource::Consolidated,
    ] {
        kis.order_book_on(samsung(), source).await.unwrap();
    }

    let path = "/uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn";
    assert_eq!(
        targets(&server),
        [
            format!("{path}?FID_COND_MRKT_DIV_CODE=J&FID_INPUT_ISCD=005930"),
            format!("{path}?FID_COND_MRKT_DIV_CODE=NX&FID_INPUT_ISCD=005930"),
            format!("{path}?FID_COND_MRKT_DIV_CODE=UN&FID_INPUT_ISCD=005930"),
        ]
    );
}

// ---- Responses ----

#[tokio::test]
async fn kis_book_10_the_measured_response_becomes_an_order_book() {
    let book = book_of(samsung_reply()).await.unwrap();

    assert_eq!(book.asks.len(), 10);
    assert_eq!(book.bids.len(), 10);
    assert_eq!(book.asks[0], level(181_000, 1640));
    assert_eq!(book.asks[9], level(181_900, 20486));
    assert_eq!(book.bids[0], level(180_900, 7277));
    assert_eq!(book.bids[9], level(180_000, 7092));
    assert_eq!(book.total_ask_quantity, Quantity::from(197_229_u32));
    assert_eq!(book.total_bid_quantity, Quantity::from(46_588_u32));
}

#[tokio::test]
async fn kis_book_11_levels_keep_the_order_of_their_numbers() {
    let book = book_of(samsung_reply()).await.unwrap();

    let asks: Vec<Quantity> = book.asks.iter().map(|level| level.quantity).collect();
    let bids: Vec<Quantity> = book.bids.iter().map(|level| level.quantity).collect();
    assert_eq!(asks, ASK_QUANTITIES.map(Quantity::from));
    assert_eq!(bids, BID_QUANTITIES.map(Quantity::from));

    // Values that arrive shuffled are not re-ranked. The number is the order.
    let swapped = with(samsung_levels(), "askp1", json!("999000"));
    let book = book_of(success(&swapped, &samsung_summary()))
        .await
        .unwrap();
    assert_eq!(book.asks[0], level(999_000, 1640));
    assert_eq!(book.asks[1], level(181_100, 18925));
}

#[tokio::test]
async fn kis_book_12_levels_without_a_price_are_left_out() {
    let mut levels = samsung_levels();
    for name in ["askp9", "askp10", "askp_rsqn9", "askp_rsqn10"] {
        levels = with(levels, name, json!("0"));
    }
    // A price of 0 is not a level even when a quantity is given.
    levels = with(levels, "bidp10", json!("0"));

    let book = book_of(success(&levels, &samsung_summary())).await.unwrap();

    assert_eq!(book.asks.len(), 8);
    assert_eq!(book.asks[7], level(181_700, 9617));
    assert_eq!(book.bids.len(), 9);

    // It is still an order book when one side is entirely empty.
    let mut levels = samsung_levels();
    for number in 1..=10 {
        levels = with(levels, &format!("askp{number}"), json!("0"));
        levels = with(levels, &format!("askp_rsqn{number}"), json!("0"));
    }
    let book = book_of(success(&levels, &samsung_summary())).await.unwrap();
    assert!(book.asks.is_empty());
    assert_eq!(book.bids.len(), 10);
}

#[tokio::test]
async fn kis_book_13_the_book_carries_the_requested_symbol_and_source() {
    let server = FakeServer::start().await;
    let kis = client(&server, [samsung_reply()]).await;

    let book = kis
        .order_book_on(samsung(), QuoteSource::Consolidated)
        .await
        .unwrap();

    assert_eq!(book.symbol, samsung());
    assert_eq!(book.source, QuoteSource::Consolidated);
}

#[tokio::test]
async fn kis_book_14_a_response_without_the_code_is_not_found() {
    let error = book_of(missing_reply()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(!error.is_retryable());

    // This is checked before the shape of any other field.
    for reply in [
        success(&json!("x"), &json!({"stck_shrn_iscd": ""})),
        success(&json!({"askp1": 1}), &json!({"stck_shrn_iscd": null})),
        reply(&json!({"output2": {}, "rt_cd": "0", "msg_cd": "MCA00000", "msg1": ""})),
    ] {
        assert_eq!(
            book_of(reply).await.unwrap_err().kind(),
            ErrorKind::NotFound
        );
    }
}

#[tokio::test]
async fn kis_book_15_a_response_for_another_symbol_is_a_decode_error() {
    let other = with(samsung_summary(), "stck_shrn_iscd", json!("000660"));

    let error = book_of(success(&samsung_levels(), &other))
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
}

#[tokio::test]
async fn kis_book_16_each_field_is_required() {
    let mut fields = vec!["total_askp_rsqn".to_owned(), "total_bidp_rsqn".to_owned()];
    for number in 1..=10 {
        for prefix in ["askp", "bidp", "askp_rsqn", "bidp_rsqn"] {
            fields.push(format!("{prefix}{number}"));
        }
    }

    for name in &fields {
        let levels = without(samsung_levels(), name);
        let error = book_of(success(&levels, &samsung_summary()))
            .await
            .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{name}");
        assert!(
            error.to_string().contains(&format!("`{name}`")),
            "{name}: {error}"
        );
    }
}

#[tokio::test]
async fn kis_book_16_malformed_values_are_decode_errors_that_hide_the_value() {
    let cases = [
        ("askp1", json!("-181000")),
        ("askp1", json!("18l000")),
        ("askp1", json!(181_000)),
        ("askp1", json!("")),
        ("askp1", json!(null)),
        ("bidp10", json!("1e5")),
        ("askp_rsqn3", json!("29,892")),
        ("bidp_rsqn7", json!(["4067"])),
        ("total_askp_rsqn", json!("99999999999999999999")),
        ("total_bidp_rsqn", json!({"value": "46588"})),
    ];

    for (name, value) in cases {
        let levels = with(samsung_levels(), name, value.clone());
        let error = book_of(success(&levels, &samsung_summary()))
            .await
            .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{name} = {value}");
        assert!(error.to_string().contains(name), "{name}: {error}");
        if let Some(text) = value.as_str().filter(|text| !text.is_empty()) {
            assert!(!error.to_string().contains(text), "{name}: {error}");
        }
    }

    // The quantity of a level that will be left out for its price of 0 must still be readable.
    let levels = with(samsung_levels(), "askp10", json!("0"));
    let levels = with(levels, "askp_rsqn10", json!("x"));
    let error = book_of(success(&levels, &samsung_summary()))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
}

#[tokio::test]
async fn kis_book_17_responses_of_another_shape_are_decode_errors() {
    let ok = json!({"rt_cd": "0", "msg_cd": "MCA00000", "msg1": "정상처리 되었습니다."});
    let cases = [
        with(ok.clone(), "output1", samsung_levels()),
        with(
            with(ok.clone(), "output1", samsung_levels()),
            "output2",
            json!([samsung_summary()]),
        ),
        with(
            with(ok.clone(), "output1", samsung_levels()),
            "output2",
            json!("x"),
        ),
        with(ok.clone(), "output2", samsung_summary()),
        with(
            with(ok.clone(), "output2", samsung_summary()),
            "output1",
            json!([samsung_levels()]),
        ),
        with(
            with(ok.clone(), "output2", samsung_summary()),
            "output1",
            json!(null),
        ),
        with(
            with(ok.clone(), "output2", samsung_summary()),
            "output1",
            json!(0),
        ),
    ];

    for (index, body) in cases.iter().enumerate() {
        let error = book_of(reply(body)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Decode, "{index}");
    }
}

#[test]
fn kis_book_18_an_order_book_is_a_plain_value() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}
    fn assert_copy<T: Copy>() {}

    assert_value::<OrderBook>();
    assert_value::<Level>();
    assert_copy::<Level>();
}

#[tokio::test]
async fn kis_book_19_other_fields_are_ignored_whatever_their_shape() {
    let expected = book_of(samsung_reply()).await.unwrap();

    let mut levels = samsung_levels();
    for (name, value) in [
        ("aspr_acpt_hour", json!(null)),
        ("askp_rsqn_icdc1", json!({"x": [1, 2]})),
        ("bidp_rsqn_icdc10", json!("999999")),
        ("total_askp_rsqn_icdc", json!([1])),
        ("askp11", json!("1")),
        ("askp0", json!("1")),
        ("askp01", json!("1")),
        ("askp", json!("1")),
        ("bidp_rsqn", json!("1")),
        ("askp1 ", json!("1")),
        ("ASKP1", json!("1")),
        ("new_field", json!(true)),
    ] {
        levels = with(levels, name, value);
    }
    let levels = without(levels, "new_mkop_cls_code");
    let summary = with(samsung_summary(), "antc_cnpr", json!(["x"]));

    let book = book_of(success(&levels, &summary)).await.unwrap();

    assert_eq!(book, expected);
}
