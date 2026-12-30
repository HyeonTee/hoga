//! Tests for the quote queries. `toss_quote_N` in a name refers to `TOSS-QUOTE-N` in the spec.

use hoga_core::{RateLimiter, Venue};

use super::*;
use crate::client::tests::{issued, trader, viewer};
use crate::http::test_server::{FakeServer, Reply};
use hoga_core::LiveReadOnly;

const ONE: &str = r#"{"result":[{"symbol":"005930","timestamp":"2026-12-30T09:30:00.123+09:00","lastPrice":"72000","currency":"KRW"}]}"#;
const TWO: &str = r#"{"result":[
    {"symbol":"000660","timestamp":null,"lastPrice":"201500","currency":"KRW","added":"later"},
    {"symbol":"AAPL","lastPrice":"190.12","currency":"USD"},
    {"symbol":"005930","timestamp":"2026-12-30T09:30:00.123+09:00","lastPrice":"72000.00","currency":"KRW"}
]}"#;
const LIMITS_BODY: &str = r#"{"result":{"timestamp":"2026-12-30T09:30:00.123+09:00","upperLimitPrice":"93000","lowerLimitPrice":"50400","currency":"KRW"}}"#;
const NOT_FOUND: &str =
    r#"{"error":{"requestId":"r","code":"stock-not-found","message":"종목을 찾을 수 없습니다"}}"#;

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn hynix() -> Symbol {
    Symbol::kr("000660").unwrap()
}

/// A client whose first replies after the token are `replies`.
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

/// The requests after the token issuance.
fn targets(server: &FakeServer) -> Vec<String> {
    server
        .requests()
        .iter()
        .skip(1)
        .map(|request| format!("{} {}", request.method, request.target))
        .collect()
}

// ---- Requests ----

#[tokio::test]
async fn toss_quote_1_the_queries_work_in_both_modes_and_survive_a_dropped_call() {
    fn assert_send<T: Send>(_: &T) {}
    let (_server, toss) = client([
        Reply::Stall,
        Reply::json(200, ONE),
        Reply::json(200, ONE),
        Reply::json(200, LIMITS_BODY),
    ])
    .await;

    // A call dropped partway leaves the client usable.
    let abandoned = toss.quote(samsung());
    assert_send(&abandoned);
    let waited = tokio::time::timeout(std::time::Duration::from_millis(50), abandoned).await;
    assert!(waited.is_err());

    assert_send(&toss.quote_on(samsung(), QuoteSource::Consolidated));
    assert_send(&toss.quotes(&[]));
    assert_send(&toss.price_limits(samsung()));
    toss.quote(samsung()).await.unwrap();
    toss.quotes(&[samsung()]).await.unwrap();
    toss.price_limits(samsung()).await.unwrap();

    // The mode that may order has them too.
    let server = FakeServer::start().await;
    server.script([issued(), Reply::json(200, ONE)]);
    let trading = trader(&server).token_in_memory().build().await.unwrap();
    trading.quote(samsung()).await.unwrap();
}

#[tokio::test]
async fn toss_quote_2_quote_asks_the_consolidated_feed() {
    let (server, toss) = client([Reply::json(200, ONE), Reply::json(200, ONE)]).await;

    let short = toss.quote(samsung()).await.unwrap();
    let long = toss
        .quote_on(samsung(), QuoteSource::Consolidated)
        .await
        .unwrap();

    assert_eq!(short, long);
    assert_eq!(short.source, QuoteSource::Consolidated);
    let sent = targets(&server);
    assert_eq!(sent.first(), sent.last());
}

#[tokio::test]
async fn toss_quote_3_a_single_venue_is_unsupported_and_sends_nothing() {
    let (server, toss) = client([]).await;

    for venue in [Venue::Krx, Venue::Nxt] {
        let error = toss.quote_on(samsung(), venue).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
    }

    assert!(targets(&server).is_empty());
}

#[tokio::test]
async fn toss_quote_4_a_quote_is_one_price_query_in_the_market_data_group() {
    let (log, _guard) = crate::test_log::capture_log();
    let (server, toss) = client([Reply::json(200, ONE)]).await;

    toss.quote(samsung()).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert_eq!(targets(&server), ["GET /api/v1/prices?symbols=005930"]);
    assert_eq!(
        server
            .requests()
            .last()
            .unwrap()
            .header("x-tossinvest-account"),
        None
    );
    let text = log.text();
    assert!(text.contains("group=\"MARKET_DATA\""), "{text}");
}

#[tokio::test]
async fn toss_quote_5_quotes_asks_for_every_symbol_in_one_request() {
    let (server, toss) = client([Reply::json(200, TWO)]).await;

    toss.quotes(&[samsung(), hynix()]).await.unwrap();
    // Nothing to ask is nothing to send.
    assert!(toss.quotes(&[]).await.unwrap().is_empty());

    assert_eq!(
        targets(&server),
        ["GET /api/v1/prices?symbols=005930%2C000660"]
    );
}

#[tokio::test]
async fn toss_quote_5_too_many_or_repeated_symbols_are_refused_before_sending() {
    let (server, toss) = client([]).await;
    let many: Vec<Symbol> = (0..201)
        .map(|n| Symbol::kr(&format!("{n:06}")).unwrap())
        .collect();

    let too_many = toss.quotes(&many).await.unwrap_err();
    let repeated = toss
        .quotes(&[samsung(), hynix(), samsung()])
        .await
        .unwrap_err();

    assert_eq!(too_many.kind(), ErrorKind::InvalidRequest);
    assert_eq!(repeated.kind(), ErrorKind::InvalidRequest);
    assert!(repeated.to_string().contains("005930"), "{repeated}");
    assert!(targets(&server).is_empty());
}

#[tokio::test]
async fn toss_quote_5_two_hundred_symbols_go_in_one_request() {
    let symbols: Vec<Symbol> = (1..=200)
        .map(|n| Symbol::kr(&format!("{n:06}")).unwrap())
        .collect();
    let elements: Vec<String> = symbols
        .iter()
        .map(|symbol| {
            format!(
                r#"{{"symbol":"{}","lastPrice":"1000","currency":"KRW"}}"#,
                symbol.code()
            )
        })
        .collect();
    let body = format!(r#"{{"result":[{}]}}"#, elements.join(","));
    let (server, toss) = client([Reply::json(200, &body)]).await;

    let quotes = toss.quotes(&symbols).await.unwrap();

    assert_eq!(quotes.len(), 200);
    assert_eq!(targets(&server).len(), 1);
}

#[tokio::test]
async fn toss_quote_6_price_limits_is_one_query_in_the_market_data_group() {
    let (log, _guard) = crate::test_log::capture_log();
    let (server, toss) = client([Reply::json(200, LIMITS_BODY)]).await;

    toss.price_limits(samsung()).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert_eq!(targets(&server), ["GET /api/v1/price-limits?symbol=005930"]);
    let text = log.text();
    assert!(text.contains("group=\"MARKET_DATA\""), "{text}");
}

// ---- Reading the response ----

#[tokio::test]
async fn toss_quote_7_only_the_last_price_is_filled() {
    let (_server, toss) = client([Reply::json(200, ONE)]).await;

    let quote = toss.quote(samsung()).await.unwrap();

    assert_eq!(
        quote,
        Quote::new(
            samsung(),
            QuoteSource::Consolidated,
            Price::from(72_000_u32)
        )
    );
    assert!(quote.change.is_none() && quote.volume.is_none() && quote.upper_limit.is_none());
}

#[tokio::test]
async fn toss_quote_8_quotes_come_in_the_order_asked() {
    let (_server, toss) = client([Reply::json(200, TWO)]).await;

    let quotes = toss.quotes(&[samsung(), hynix()]).await.unwrap();

    let read: Vec<_> = quotes
        .iter()
        .map(|quote| (quote.symbol, quote.price))
        .collect();
    assert_eq!(
        read,
        [
            (samsung(), Price::from(72_000_u32)),
            (hynix(), Price::from(201_500_u32))
        ]
    );
}

#[tokio::test]
async fn toss_quote_9_a_symbol_missing_from_the_response_is_not_found() {
    let (_server, toss) =
        client([Reply::json(200, r#"{"result":[]}"#), Reply::json(200, ONE)]).await;

    let single = toss.quote(samsung()).await.unwrap_err();
    let several = toss.quotes(&[samsung(), hynix()]).await.unwrap_err();

    assert_eq!(single.kind(), ErrorKind::NotFound);
    assert_eq!(several.kind(), ErrorKind::NotFound);
    // The first missing symbol is named.
    assert!(several.to_string().contains("000660"), "{several}");
}

#[tokio::test]
async fn toss_quote_10_a_price_that_cannot_be_read_is_a_decode_error() {
    let cases = [
        (
            r#"{"result":{"symbol":"005930","lastPrice":"72000","currency":"KRW"}}"#,
            None,
        ),
        (r#"{"result":null}"#, None),
        (
            r#"{"result":[{"symbol":"005930","lastPrice":"72000.5","currency":"KRW"}]}"#,
            Some("lastPrice"),
        ),
        (
            r#"{"result":[{"symbol":"005930","lastPrice":72000,"currency":"KRW"}]}"#,
            Some("lastPrice"),
        ),
        (
            r#"{"result":[{"symbol":"005930","lastPrice":"0","currency":"KRW"}]}"#,
            Some("lastPrice"),
        ),
        (
            r#"{"result":[{"symbol":"005930","currency":"KRW"}]}"#,
            Some("lastPrice"),
        ),
        (
            r#"{"result":[{"symbol":"005930","lastPrice":"72000","currency":"USD"}]}"#,
            Some("currency"),
        ),
        (
            r#"{"result":[{"symbol":"005930","lastPrice":"72000"}]}"#,
            Some("currency"),
        ),
    ];

    for (body, field) in cases {
        let (_server, toss) = client([Reply::json(200, body)]).await;

        let error = toss.quote(samsung()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{body}");
        let shown = format!("{error} {error:?}");
        if let Some(field) = field {
            assert!(shown.contains(field), "{field} is not named: {shown}");
        }
        assert!(!shown.contains("72000"), "{shown}");
    }
}

#[tokio::test]
async fn toss_quote_11_other_symbols_and_fields_are_ignored() {
    let body = r#"{"result":[
        {"symbol":"AAPL","lastPrice":"not a price","currency":"USD"},
        {"symbol":7,"lastPrice":null},
        {},
        {"symbol":"005930","lastPrice":"72000","currency":"KRW","extra":{"nested":[1,2]}}
    ],"more":true}"#;
    let (_server, toss) = client([Reply::json(200, body)]).await;

    let quote = toss.quote(samsung()).await.unwrap();

    assert_eq!(quote.price, Price::from(72_000_u32));
}

#[tokio::test]
async fn toss_quote_12_the_timestamp_is_not_read() {
    let body = r#"{"result":[{"symbol":"005930","timestamp":"not a time","lastPrice":"72000","currency":"KRW"}]}"#;
    let (_server, toss) = client([Reply::json(200, body), Reply::json(200, TWO)]).await;

    toss.quote(samsung()).await.unwrap();
    // A null timestamp, before the first trade, is fine as well.
    toss.quote(hynix()).await.unwrap();
}

#[tokio::test]
async fn toss_quote_13_the_limits_are_read_and_must_both_be_there() {
    let (_server, toss) = client([
        Reply::json(200, LIMITS_BODY),
        Reply::json(
            200,
            r#"{"result":{"upperLimitPrice":null,"lowerLimitPrice":"50400","currency":"KRW"}}"#,
        ),
        Reply::json(
            200,
            r#"{"result":{"upperLimitPrice":"93000","lowerLimitPrice":"50400.5","currency":"KRW"}}"#,
        ),
        Reply::json(
            200,
            r#"{"result":{"upperLimitPrice":null,"lowerLimitPrice":null,"currency":"USD"}}"#,
        ),
    ])
    .await;

    let limits = toss.price_limits(samsung()).await.unwrap();
    assert_eq!(limits.symbol, samsung());
    assert_eq!(limits.upper, Price::from(93_000_u32));
    assert_eq!(limits.lower, Price::from(50_400_u32));

    for field in ["upperLimitPrice", "lowerLimitPrice", "currency"] {
        let error = toss.price_limits(samsung()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Decode);
        assert!(error.to_string().contains(field), "{error}");
        assert!(!format!("{error:?}").contains("50400"));
    }
}

#[tokio::test]
async fn toss_quote_14_a_broker_error_keeps_its_classification() {
    let (_server, toss) = client([
        Reply::json(404, NOT_FOUND),
        Reply::json(404, NOT_FOUND),
        Reply::json(404, NOT_FOUND),
    ])
    .await;

    let errors = [
        toss.quote(samsung()).await.unwrap_err(),
        toss.quotes(&[samsung()]).await.unwrap_err(),
        toss.price_limits(samsung()).await.unwrap_err(),
    ];

    for error in errors {
        assert_eq!(error.kind(), ErrorKind::NotFound);
        assert_eq!(error.broker().unwrap().code(), "stock-not-found");
    }
}

// ---- Types ----

#[test]
fn toss_quote_15_price_limits_is_a_plain_value_that_serializes() {
    fn assert_traits<T: Clone + std::fmt::Debug + PartialEq + Eq + serde::Serialize>() {}
    assert_traits::<PriceLimits>();

    let limits = PriceLimits {
        symbol: samsung(),
        upper: Price::from(93_000_u32),
        lower: Price::from(50_400_u32),
    };
    let json = serde_json::to_value(&limits).unwrap();
    assert_eq!(json["upper"], serde_json::to_value(limits.upper).unwrap());
    assert_eq!(limits.clone(), limits);
}
