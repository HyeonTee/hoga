//! Tests for the order book query. `kiwoom_book_N` in a test name refers to `KIWOOM-BOOK-N` in
//! the spec.
//!
//! The fixtures follow responses received from the paper server on 2026-12-22.

use hoga_core::{ErrorKind, LiveReadOnly, LiveTrading, Paper, Price, Quantity, RateLimiter};
use serde_json::{Map, Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Reply};

/// The price and quantity fields of level `number` (1 to 10) on one side.
fn names(side: &str, number: usize) -> (String, String) {
    if number == 1 {
        (format!("{side}_fpr_bid"), format!("{side}_fpr_req"))
    } else {
        (
            format!("{side}_{number}th_pre_bid"),
            format!("{side}_{number}th_pre_req"),
        )
    }
}

/// A response with `depth` filled levels on each side, in the measured shape: asks rise from
/// 179000, bids fall from 178900, prices carry a direction prefix, and the levels beyond
/// `depth` are zeros. The fields that are not read are present too.
fn book(depth: usize) -> Value {
    let mut fields = Map::new();
    fields.insert("bid_req_base_tm".into(), json!("153856"));
    for number in 1..=10 {
        let step = u32::try_from(number - 1).unwrap() * 100;
        for (side, price) in [("sel", 179_000 + step), ("buy", 178_900 - step)] {
            let (price_name, quantity_name) = names(side, number);
            let filled = number <= depth;
            let price = if filled {
                format!("-{price}")
            } else {
                "0".into()
            };
            let quantity = if filled {
                format!("{}", number * 10)
            } else {
                "0".into()
            };
            fields.insert(price_name, json!(price));
            fields.insert(quantity_name, json!(quantity));
            // The change of the quantity. Its name starts like the quantity's.
            fields.insert(format!("{side}_{number}th_pre_req_pre"), json!("+7"));
        }
    }
    fields.insert("tot_sel_req".into(), json!("234446"));
    fields.insert("tot_buy_req".into(), json!("354613"));
    fields.insert("tot_sel_req_jub_pre".into(), json!("0"));
    fields.insert("tot_buy_req_jub_pre".into(), json!("0"));
    fields.insert("ovt_sel_req".into(), json!("3230"));
    fields.insert("ovt_buy_req".into(), json!("3698"));
    fields.insert("return_code".into(), json!(0));
    fields.insert("return_msg".into(), json!("정상적으로 처리되었습니다"));
    Value::Object(fields)
}

/// The response for a missing symbol: a success in which every field is an empty string.
fn missing() -> Value {
    let mut body = book(10);
    for (name, value) in body.as_object_mut().unwrap() {
        if name != "return_code" && name != "return_msg" {
            *value = json!("");
        }
    }
    body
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

async fn book_error(body: Value) -> hoga_core::Error {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&body)]).await;
    kiwoom.order_book(samsung()).await.unwrap_err()
}

/// The requests the fake server received, without the token issuance.
fn book_requests(server: &FakeServer) -> Vec<crate::http::test_server::Received> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.target != "/oauth2/token")
        .collect()
}

// ---- Requests ----

#[test]
fn kiwoom_book_1_every_mode_can_ask_for_an_order_book() {
    fn assert_send<T: Send>(_: &T) {}
    fn check<M: Mode>(kiwoom: &Kiwoom<M>) {
        assert_send(&kiwoom.order_book(Symbol::kr("005930").unwrap()));
        assert_send(&kiwoom.order_book_on(Symbol::kr("005930").unwrap(), Venue::Nxt));
    }

    // Compiling is passing. All three modes have the methods, and the futures are `Send`.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kiwoom_book_2_order_book_asks_krx() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&book(10)), success(&book(10))]).await;

    let plain = kiwoom.order_book(samsung()).await.unwrap();
    let explicit = kiwoom.order_book_on(samsung(), Venue::Krx).await.unwrap();

    assert_eq!(plain, explicit);
    assert_eq!(plain.source, QuoteSource::Venue(Venue::Krx));
    let requests = book_requests(&server);
    assert_eq!(requests[0].body, requests[1].body);
}

#[tokio::test]
async fn kiwoom_book_3_the_request_is_a_query_with_the_code_and_the_venue_suffix() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [success(&book(10)), success(&book(3)), success(&book(3))],
    )
    .await;

    kiwoom.order_book(samsung()).await.unwrap();
    kiwoom.order_book_on(samsung(), Venue::Nxt).await.unwrap();
    kiwoom
        .order_book_on(samsung(), QuoteSource::Consolidated)
        .await
        .unwrap();

    let requests = book_requests(&server);
    let bodies: Vec<Value> = requests
        .iter()
        .map(|request| serde_json::from_slice(&request.body).unwrap())
        .collect();
    assert_eq!(
        bodies,
        [
            json!({"stk_cd": "005930"}),
            json!({"stk_cd": "005930_NX"}),
            json!({"stk_cd": "005930_AL"}),
        ]
    );
    for request in &requests {
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/api/dostk/mrkcond");
        assert_eq!(request.header("api-id"), Some("ka10004"));
    }
}

#[tokio::test]
async fn kiwoom_book_4_every_source_that_exists_today_becomes_a_request() {
    // A symbol outside the Korean market or an unknown venue cannot be built until the
    // `#[non_exhaustive]` enums in `hoga-core` gain variants. Every value that can be built
    // today becomes a request.
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [success(&book(3)), success(&book(3)), success(&book(3))],
    )
    .await;

    for source in [
        QuoteSource::Venue(Venue::Krx),
        QuoteSource::Venue(Venue::Nxt),
        QuoteSource::Consolidated,
    ] {
        kiwoom.order_book_on(samsung(), source).await.unwrap();
    }

    assert_eq!(book_requests(&server).len(), 3);
}

// ---- Responses ----

#[tokio::test]
async fn kiwoom_book_10_the_measured_response_becomes_an_order_book() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&book(10))]).await;

    let book = kiwoom.order_book(samsung()).await.unwrap();

    assert_eq!(book.asks.len(), 10);
    assert_eq!(book.bids.len(), 10);
    assert_eq!(book.asks[0].price, Price::from(179_000_u32));
    assert_eq!(book.asks[0].quantity, Quantity::from(10_u32));
    assert_eq!(book.asks[9].price, Price::from(179_900_u32));
    assert_eq!(book.asks[9].quantity, Quantity::from(100_u32));
    assert_eq!(book.bids[0].price, Price::from(178_900_u32));
    assert_eq!(book.bids[9].price, Price::from(178_000_u32));
    assert_eq!(book.total_ask_quantity, Some(Quantity::from(234_446_u32)));
    assert_eq!(book.total_bid_quantity, Some(Quantity::from(354_613_u32)));
}

#[tokio::test]
async fn kiwoom_book_11_levels_keep_the_order_of_the_response() {
    // Prices that are deliberately not sorted.
    let odd = with(
        with(book(3), "sel_2th_pre_bid", json!("170000")),
        "buy_2th_pre_bid",
        json!("190000"),
    );
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&odd)]).await;

    let book = kiwoom.order_book(samsung()).await.unwrap();

    let asks: Vec<_> = book.asks.iter().map(|level| level.price).collect();
    let bids: Vec<_> = book.bids.iter().map(|level| level.price).collect();
    assert_eq!(
        asks,
        [179_000_u32, 170_000, 179_200].map(Price::from).to_vec()
    );
    assert_eq!(
        bids,
        [178_900_u32, 190_000, 178_700].map(Price::from).to_vec()
    );
}

#[tokio::test]
async fn kiwoom_book_12_levels_with_a_price_of_zero_are_left_out() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&book(3)), success(&book(0))]).await;

    let three = kiwoom.order_book(samsung()).await.unwrap();
    let none = kiwoom.order_book(samsung()).await.unwrap();

    assert_eq!(three.asks.len(), 3);
    assert_eq!(three.bids.len(), 3);
    assert_eq!(three.asks[2].price, Price::from(179_200_u32));
    // A book with no levels is still a book: the symbol exists.
    assert!(none.asks.is_empty() && none.bids.is_empty());
}

#[tokio::test]
async fn kiwoom_book_13_the_book_carries_the_requested_symbol_and_source() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&book(3))]).await;

    let book = kiwoom
        .order_book_on(samsung(), QuoteSource::Consolidated)
        .await
        .unwrap();

    assert_eq!(book.symbol, samsung());
    assert_eq!(book.source, QuoteSource::Consolidated);
}

#[tokio::test]
async fn kiwoom_book_14_a_missing_symbol_is_not_found_instead_of_an_empty_book() {
    // The other fields are broken too: the check comes first.
    let broken = without(with(missing(), "tot_sel_req", json!(7)), "sel_3th_pre_req");

    for body in [missing(), broken] {
        let error = book_error(body).await;

        assert_eq!(error.kind(), ErrorKind::NotFound);
        assert!(!error.is_retryable());
    }
}

#[tokio::test]
async fn kiwoom_book_14_one_empty_best_price_is_not_a_missing_symbol() {
    let error = book_error(with(book(10), "sel_fpr_bid", json!(""))).await;

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("sel_fpr_bid"), "{error}");
}

#[tokio::test]
async fn kiwoom_book_16_every_field_is_required_even_for_a_level_that_is_left_out() {
    let fields = [
        "sel_fpr_bid",
        "sel_fpr_req",
        "buy_fpr_bid",
        "buy_fpr_req",
        "sel_2th_pre_bid",
        "buy_2th_pre_req",
        // Level 10 has a price of 0 in this fixture.
        "sel_10th_pre_bid",
        "sel_10th_pre_req",
        "buy_10th_pre_bid",
        "buy_10th_pre_req",
        "tot_sel_req",
        "tot_buy_req",
    ];
    let server = FakeServer::start().await;
    let kiwoom = client(&server, fields.map(|name| success(&without(book(3), name)))).await;

    for name in fields {
        let error = kiwoom.order_book(samsung()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{name}");
        assert!(error.to_string().contains(name), "{name}: {error}");
    }
}

#[tokio::test]
async fn kiwoom_book_16_malformed_values_are_decode_errors_that_hide_the_value() {
    let cases = [
        ("sel_fpr_bid", json!("--179000")),
        ("sel_fpr_bid", json!(179_000)),
        ("sel_fpr_bid", json!("17900O")),
        ("buy_3th_pre_bid", json!(null)),
        ("buy_3th_pre_bid", json!(" 178700")),
        ("sel_fpr_req", json!("-39215")),
        ("sel_fpr_req", json!("+39215")),
        ("buy_2th_pre_req", json!("28,089")),
        ("buy_2th_pre_req", json!("")),
        ("tot_sel_req", json!(["234446"])),
        ("tot_buy_req", json!("99999999999999999999999999999999")),
    ];
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        cases
            .iter()
            .map(|(name, value)| success(&with(book(10), name, value.clone()))),
    )
    .await;

    for (name, value) in &cases {
        let error = kiwoom.order_book(samsung()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{name} = {value}");
        let message = format!("{error} {error:?}");
        assert!(message.contains(name), "{message}");
        if let Some(text) = value.as_str().filter(|text| text.trim().len() > 3) {
            assert!(!message.contains(text.trim()), "{message}");
        }
    }
}

#[test]
fn kiwoom_book_18_the_book_and_its_levels_are_plain_values() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}
    fn assert_copy<T: Copy>() {}

    assert_value::<OrderBook>();
    assert_value::<Level>();
    assert_copy::<Level>();
}

#[tokio::test]
async fn kiwoom_book_19_fields_that_are_not_read_do_not_matter() {
    let mut odd = book(10);
    for (name, value) in [
        ("bid_req_base_tm", json!(null)),
        ("ovt_sel_req", json!({"unexpected": ["shape"]})),
        // Names that begin like a field that is read, or that would be level 1 or 11.
        ("sel_2th_pre_req_pre", json!("not a number")),
        ("sel_1th_pre_bid", json!("-1")),
        ("sel_1th_pre_req", json!("-1")),
        ("buy_11th_pre_bid", json!("-1")),
        ("sel_fpr_bid_pre", json!("-1")),
        ("tot_sel_req_jub_pre", json!([])),
        ("mid_2th_pre_bid", json!("-1")),
    ] {
        odd = with(odd, name, value);
    }
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&odd), success(&book(10))]).await;

    let from_odd = kiwoom.order_book(samsung()).await.unwrap();
    let plain = kiwoom.order_book(samsung()).await.unwrap();

    assert_eq!(from_odd, plain);
}

#[tokio::test]
async fn kiwoom_book_20_the_direction_prefix_of_a_price_is_dropped() {
    let mixed = with(
        with(book(3), "sel_fpr_bid", json!("+179000")),
        "buy_fpr_bid",
        json!("178900"),
    );
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [success(&mixed)]).await;

    let book = kiwoom.order_book(samsung()).await.unwrap();

    assert_eq!(book.asks[0].price, Price::from(179_000_u32));
    assert_eq!(book.asks[1].price, Price::from(179_100_u32));
    assert_eq!(book.bids[0].price, Price::from(178_900_u32));
    assert_eq!(book.bids[1].price, Price::from(178_800_u32));
}

#[tokio::test]
async fn kiwoom_book_21_broker_errors_keep_their_classification() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [Reply::json(
            429,
            r#"{"return_msg":"허용된 요청 개수를 초과하였습니다[1700:허용된 API 요청 개수를 초과하였습니다. 유량=1, API ID=ka10004]","return_code":5}"#,
        )],
    )
    .await;

    let error = kiwoom.order_book(samsung()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert_eq!(error.broker().unwrap().code(), "1700");
}
