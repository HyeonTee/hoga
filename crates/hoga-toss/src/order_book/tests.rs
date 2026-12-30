//! Tests for the order book query. `toss_book_N` in a name refers to `TOSS-BOOK-N` in the
//! spec.

use hoga_core::{ErrorKind, LiveReadOnly, Price, Quantity, RateLimiter, Venue};

use super::*;
use crate::client::tests::{issued, trader, viewer};
use crate::http::test_server::{FakeServer, Reply};

const BOOK: &str = r#"{"result":{
    "timestamp":"2026-12-30T09:30:00.123+09:00",
    "currency":"KRW",
    "asks":[{"price":"72100","volume":"8500"},{"price":"72200","volume":"0"},{"price":"72300","volume":"120","orders":3}],
    "bids":[{"price":"72000","volume":"9100"},{"price":"71900","volume":"40"}],
    "added":"later"
}}"#;
const NOT_FOUND: &str =
    r#"{"error":{"requestId":"r","code":"stock-not-found","message":"종목을 찾을 수 없습니다"}}"#;

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn level(price: u32, quantity: u32) -> Level {
    Level::new(Price::from(price), Quantity::from(quantity))
}

async fn client(replies: impl IntoIterator<Item = Reply>) -> (FakeServer, Toss<LiveReadOnly>) {
    let server = FakeServer::start().await;
    server.script(std::iter::once(issued()).chain(replies));
    let toss = viewer(&server)
        .rate_limiter(RateLimiter::unlimited())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    (server, toss)
}

fn targets(server: &FakeServer) -> Vec<String> {
    server
        .requests()
        .iter()
        .skip(1)
        .map(|request| format!("{} {}", request.method, request.target))
        .collect()
}

#[tokio::test]
async fn toss_book_1_the_query_works_in_both_modes() {
    fn assert_send<T: Send>(_: &T) {}
    let (_server, toss) = client([Reply::json(200, BOOK)]).await;
    let server = FakeServer::start().await;
    server.script([issued(), Reply::json(200, BOOK)]);
    let trading = trader(&server).token_in_memory().build().await.unwrap();

    let future = toss.order_book(samsung());
    assert_send(&future);
    assert_send(&toss.order_book_on(samsung(), QuoteSource::Consolidated));
    future.await.unwrap();
    trading.order_book(samsung()).await.unwrap();
}

#[tokio::test]
async fn toss_book_2_order_book_asks_the_consolidated_feed() {
    let (server, toss) = client([Reply::json(200, BOOK), Reply::json(200, BOOK)]).await;

    let short = toss.order_book(samsung()).await.unwrap();
    let long = toss
        .order_book_on(samsung(), QuoteSource::Consolidated)
        .await
        .unwrap();

    assert_eq!(short, long);
    let sent = targets(&server);
    assert_eq!(sent.first(), sent.last());
}

#[tokio::test]
async fn toss_book_3_a_single_venue_is_unsupported_and_sends_nothing() {
    let (server, toss) = client([]).await;

    for venue in [Venue::Krx, Venue::Nxt] {
        let error = toss.order_book_on(samsung(), venue).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
    }

    assert!(targets(&server).is_empty());
}

#[tokio::test]
async fn toss_book_4_the_request_is_one_query_in_the_market_data_group() {
    let (log, _guard) = crate::test_log::capture_log();
    let (server, toss) = client([Reply::json(200, BOOK)]).await;

    toss.order_book(samsung()).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert_eq!(targets(&server), ["GET /api/v1/orderbook?symbol=005930"]);
    let text = log.text();
    assert!(text.contains("group=\"MARKET_DATA\""), "{text}");
}

#[tokio::test]
async fn toss_book_5_levels_keep_the_order_of_the_response() {
    let (_server, toss) = client([Reply::json(200, BOOK)]).await;

    let book = toss.order_book(samsung()).await.unwrap();

    assert_eq!(
        book.asks,
        [level(72_100, 8_500), level(72_200, 0), level(72_300, 120)]
    );
    assert_eq!(book.bids, [level(72_000, 9_100), level(71_900, 40)]);
}

#[tokio::test]
async fn toss_book_6_a_level_that_cannot_be_read_is_a_decode_error() {
    let cases = [
        (r#"{"price":"72100.5","volume":"1"}"#, "price"),
        (r#"{"price":"0","volume":"1"}"#, "price"),
        (r#"{"price":72100,"volume":"1"}"#, "price"),
        (r#"{"volume":"1"}"#, "price"),
        (r#"{"price":"72100","volume":"-1"}"#, "volume"),
        (r#"{"price":"72100","volume":"1.5"}"#, "volume"),
        (r#"{"price":"72100","volume":null}"#, "volume"),
        (r#"{"price":"72100"}"#, "volume"),
    ];

    for (bad, field) in cases {
        for side in ["asks", "bids"] {
            let other = if side == "asks" { "bids" } else { "asks" };
            let body = format!(
                r#"{{"result":{{"currency":"KRW","{side}":[{{"price":"71000","volume":"5"}},{bad}],"{other}":[]}}}}"#
            );
            let (_server, toss) = client([Reply::json(200, &body)]).await;

            let error = toss.order_book(samsung()).await.unwrap_err();

            assert_eq!(error.kind(), ErrorKind::Decode, "{bad}");
            let shown = format!("{error} {error:?}");
            assert!(shown.contains(field), "{field} is not named: {shown}");
            assert!(!shown.contains("72100"), "{shown}");
        }
    }
}

#[tokio::test]
async fn toss_book_7_the_book_names_what_was_asked_and_has_no_totals() {
    let (_server, toss) = client([Reply::json(200, BOOK)]).await;

    let book = toss.order_book(samsung()).await.unwrap();

    assert_eq!(book.symbol, samsung());
    assert_eq!(book.source, QuoteSource::Consolidated);
    assert_eq!(book.total_ask_quantity, None);
    assert_eq!(book.total_bid_quantity, None);
}

#[tokio::test]
async fn toss_book_8_a_book_without_levels_is_not_an_error() {
    let body = r#"{"result":{"timestamp":null,"currency":"KRW","asks":[],"bids":[]}}"#;
    let (_server, toss) = client([Reply::json(200, body)]).await;

    let book = toss.order_book(samsung()).await.unwrap();

    assert!(book.asks.is_empty() && book.bids.is_empty());
}

#[tokio::test]
async fn toss_book_9_a_crossed_or_unsorted_book_is_passed_on_as_it_is() {
    let body = r#"{"result":{"currency":"KRW",
        "asks":[{"price":"71900","volume":"10"},{"price":"71800","volume":"10"}],
        "bids":[{"price":"72000","volume":"10"},{"price":"72000","volume":"7"}]}}"#;
    let (_server, toss) = client([Reply::json(200, body)]).await;

    let book = toss.order_book(samsung()).await.unwrap();

    assert_eq!(book.asks, [level(71_900, 10), level(71_800, 10)]);
    assert_eq!(book.bids, [level(72_000, 10), level(72_000, 7)]);
}

#[tokio::test]
async fn toss_book_10_another_currency_or_a_side_that_is_no_array_is_a_decode_error() {
    let bodies = [
        r#"{"result":{"currency":"USD","asks":[],"bids":[]}}"#,
        r#"{"result":{"asks":[],"bids":[]}}"#,
        r#"{"result":{"currency":"KRW","asks":{},"bids":[]}}"#,
        r#"{"result":{"currency":"KRW","asks":[],"bids":null}}"#,
        r#"{"result":{"currency":"KRW","asks":[]}}"#,
        r#"{"result":[]}"#,
        r#"{"result":null}"#,
    ];

    for body in bodies {
        let (_server, toss) = client([Reply::json(200, body)]).await;

        let error = toss.order_book(samsung()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{body}");
    }
}

#[tokio::test]
async fn toss_book_11_the_timestamp_and_unknown_fields_are_ignored() {
    let body = r#"{"result":{"timestamp":"not a time","currency":"KRW","session":"REGULAR",
        "asks":[{"price":"72100","volume":"8500","venue":"NXT"}],"bids":[]}}"#;
    let (_server, toss) = client([Reply::json(200, body)]).await;

    let book = toss.order_book(samsung()).await.unwrap();

    assert_eq!(book.asks, [level(72_100, 8_500)]);
}

#[tokio::test]
async fn toss_book_12_a_broker_error_keeps_its_classification() {
    let (_server, toss) = client([Reply::json(404, NOT_FOUND)]).await;

    let error = toss.order_book(samsung()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(error.broker().unwrap().code(), "stock-not-found");
}
