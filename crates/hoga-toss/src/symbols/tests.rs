//! Tests for the list of symbols. `toss_symbol_N` in a name refers to `TOSS-SYMBOL-N` in the
//! spec.

use hoga_core::jiff::civil::date;
use hoga_core::{LiveReadOnly, RateLimiter};

use super::*;
use crate::client::tests::{issued, trader, viewer};
use crate::http::test_server::{FakeServer, Reply};
use crate::test_log::capture_log;

const NOT_FOUND: &str =
    r#"{"error":{"requestId":"r","code":"stock-not-found","message":"종목을 찾을 수 없습니다"}}"#;

/// A change made to the documented shape of the details.
type Edit = fn(&mut serde_json::Value);

/// A market's list holding these codes.
fn list(codes: &[&str]) -> Reply {
    let elements: Vec<String> = codes
        .iter()
        .map(|code| {
            format!(
                r#"{{"symbol":"{code}","name":"목록의 이름","securityType":"STOCK","isCommonShare":true,"isinCode":"KR7{code}003"}}"#
            )
        })
        .collect();
    Reply::json(200, &format!(r#"{{"result":[{}]}}"#, elements.join(",")))
}

/// The details of one symbol, with `edit` applied to the documented shape.
fn details_with(code: &str, market: &str, edit: impl Fn(&mut serde_json::Value)) -> String {
    let mut value = serde_json::json!({
        "symbol": code,
        "name": format!("종목{code}"),
        "englishName": "Name",
        "isinCode": format!("KR7{code}003"),
        "market": market,
        "securityType": "STOCK",
        "isCommonShare": true,
        "status": "ACTIVE",
        "currency": "KRW",
        "listDate": "1975-06-11",
        "delistDate": null,
        "sharesOutstanding": "5919637922",
        "leverageFactor": null,
        "koreanMarketDetail": {
            "liquidationTrading": false,
            "nxtSupported": true,
            "krxTradingSuspended": false,
            "nxtTradingSuspended": false
        }
    });
    edit(&mut value);
    value.to_string()
}

fn details(code: &str, market: &str) -> String {
    details_with(code, market, |_| {})
}

fn batch(elements: &[String]) -> Reply {
    Reply::json(200, &format!(r#"{{"result":[{}]}}"#, elements.join(",")))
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

/// The list of one symbol on KOSPI whose details are `element`.
async fn one(element: String) -> Result<Vec<ListedSymbol>> {
    let (_server, toss) = client([list(&["005930"]), list(&[]), batch(&[element])]).await;
    toss.symbols().await
}

// ---- Requests ----

#[tokio::test]
async fn toss_symbol_1_the_list_is_a_query_in_both_modes() {
    fn assert_send<T: Send>(_: &T) {}
    let (_server, toss) = client([list(&[]), list(&[])]).await;
    let server = FakeServer::start().await;
    server.script([issued(), list(&[]), list(&[])]);
    let trading = trader(&server)
        .rate_limiter(RateLimiter::unlimited())
        .token_in_memory()
        .build()
        .await
        .unwrap();

    let future = toss.symbols();
    assert_send(&future);
    assert!(future.await.unwrap().is_empty());
    assert!(trading.symbols().await.unwrap().is_empty());
    assert!(
        server
            .requests()
            .iter()
            .skip(1)
            .all(|request| request.method == "GET")
    );
}

#[tokio::test]
async fn toss_symbol_2_the_two_markets_are_listed_with_the_default_filters() {
    let (log, _guard) = capture_log();
    let (server, toss) = client([list(&[]), list(&[])]).await;

    toss.symbols().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert_eq!(
        targets(&server),
        [
            "GET /api/v1/stocks/all?market=KOSPI",
            "GET /api/v1/stocks/all?market=KOSDAQ"
        ]
    );
    let text = log.text();
    assert!(text.contains("group=\"STOCK_ALL\""), "{text}");
}

#[tokio::test]
async fn toss_symbol_3_details_are_asked_for_200_symbols_at_a_time_in_list_order() {
    let (log, _guard) = capture_log();
    let kospi: Vec<String> = (1..=150).map(|n| format!("{n:06}")).collect();
    let kosdaq: Vec<String> = (1001..=1100).map(|n| format!("{n:06}")).collect();
    let all: Vec<(&String, &str)> = kospi
        .iter()
        .map(|code| (code, "KOSPI"))
        .chain(kosdaq.iter().map(|code| (code, "KOSDAQ")))
        .collect();
    let batches: Vec<Reply> = all
        .chunks(200)
        .map(|chunk| {
            let elements: Vec<String> = chunk
                .iter()
                .map(|(code, market)| details(code, market))
                .collect();
            batch(&elements)
        })
        .collect();
    let refs = |codes: &[String]| -> Reply {
        let codes: Vec<&str> = codes.iter().map(String::as_str).collect();
        list(&codes)
    };
    let (server, toss) = client([refs(&kospi), refs(&kosdaq)].into_iter().chain(batches)).await;

    let symbols = toss.symbols().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert_eq!(symbols.len(), 250);
    let sent = targets(&server);
    assert_eq!(sent.len(), 4);
    let first: Vec<&str> = all
        .iter()
        .take(200)
        .map(|(code, _)| code.as_str())
        .collect();
    let second: Vec<&str> = all
        .iter()
        .skip(200)
        .map(|(code, _)| code.as_str())
        .collect();
    assert_eq!(
        sent[2],
        format!("GET /api/v1/stocks?symbols={}", first.join("%2C"))
    );
    assert_eq!(
        sent[3],
        format!("GET /api/v1/stocks?symbols={}", second.join("%2C"))
    );
    let text = log.text();
    assert!(text.contains("group=\"STOCK\""), "{text}");
}

#[tokio::test]
async fn toss_symbol_4_a_failed_request_fails_the_call() {
    let (_server, toss) = client([
        list(&["005930"]),
        list(&["035720"]),
        Reply::json(404, NOT_FOUND),
    ])
    .await;

    let error = toss.symbols().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn toss_symbol_4_each_request_is_retried_by_the_policy() {
    let server = FakeServer::start().await;
    server.script([
        issued(),
        Reply::json(500, r#"{"error":{"code":"internal-error","message":"m"}}"#),
        list(&[]),
        list(&[]),
    ]);
    let toss = viewer(&server)
        .rate_limiter(RateLimiter::unlimited())
        .token_in_memory()
        .build()
        .await
        .unwrap();

    assert!(toss.symbols().await.unwrap().is_empty());
    assert_eq!(targets(&server).len(), 3);
}

// ---- Reading the responses ----

#[tokio::test]
async fn toss_symbol_5_the_code_comes_from_the_list_and_the_rest_from_the_details() {
    let symbols = one(details("005930", "KOSPI")).await.unwrap();

    let [listed] = symbols.as_slice() else {
        panic!("expected one symbol, got {}", symbols.len());
    };
    assert_eq!(listed.symbol, Symbol::kr("005930").unwrap());
    // The name of the details, not the one in the list.
    assert_eq!(listed.name, "종목005930");
    assert_eq!(listed.listing, Listing::Kospi);
    assert_eq!(listed.kind, SecurityKind::Stock);
    assert!(listed.nxt);
}

#[tokio::test]
async fn toss_symbol_6_the_listing_follows_the_market_of_the_details() {
    let (_server, toss) = client([
        list(&["005930"]),
        list(&["035720"]),
        batch(&[details("005930", "KOSPI"), details("035720", "KOSDAQ")]),
    ])
    .await;
    let symbols = toss.symbols().await.unwrap();
    let listings: Vec<_> = symbols.iter().map(|listed| listed.listing).collect();
    assert_eq!(listings, [Listing::Kospi, Listing::Kosdaq]);

    for other in ["KR_ETC", "NASDAQ", "kospi"] {
        let error = one(details("005930", other)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Decode, "{other}");
        assert!(error.to_string().contains("market"), "{error}");
    }
}

#[tokio::test]
async fn toss_symbol_7_the_kind_follows_the_security_type() {
    let cases = [
        ("STOCK", SecurityKind::Stock),
        ("ETF", SecurityKind::Etf),
        ("FOREIGN_ETF", SecurityKind::Etf),
        ("ETN", SecurityKind::Etn),
        ("REIT", SecurityKind::Reit),
        ("INFRASTRUCTURE_FUND", SecurityKind::InfrastructureFund),
        ("FOREIGN_STOCK", SecurityKind::ForeignStock),
        ("DEPOSITARY_RECEIPT", SecurityKind::DepositaryReceipt),
        ("STOCK_WARRANTS", SecurityKind::Warrant),
        ("A_TYPE_ADDED_LATER", SecurityKind::Other),
    ];

    for (wire, kind) in cases {
        let element = details_with("005930", "KOSPI", |value| {
            value["securityType"] = wire.into();
        });
        let symbols = one(element).await.unwrap();
        assert_eq!(symbols.first().unwrap().kind, kind, "{wire}");
    }
}

#[tokio::test]
async fn toss_symbol_8_nxt_comes_from_the_korean_market_detail() {
    let off = details_with("005930", "KOSPI", |value| {
        value["koreanMarketDetail"]["nxtSupported"] = false.into();
        value["koreanMarketDetail"]["nxtTradingSuspended"] = serde_json::Value::Null;
    });
    assert!(!one(off).await.unwrap().first().unwrap().nxt);

    let edits: [Edit; 3] = [
        |value| value["koreanMarketDetail"] = serde_json::Value::Null,
        |value| {
            value.as_object_mut().unwrap().remove("koreanMarketDetail");
        },
        |value| value["koreanMarketDetail"]["nxtSupported"] = "true".into(),
    ];
    for edit in edits {
        let error = one(details_with("005930", "KOSPI", edit))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Decode);
        assert!(error.to_string().contains("nxtSupported"), "{error}");
    }
}

#[tokio::test]
async fn toss_symbol_9_the_isin_the_listing_date_and_the_shares_are_read() {
    let symbols = one(details("005930", "KOSPI")).await.unwrap();
    let listed = symbols.first().unwrap();

    assert_eq!(listed.isin.as_deref(), Some("KR7005930003"));
    assert_eq!(listed.listed_on, Some(date(1975, 6, 11)));
    assert_eq!(
        listed.shares,
        Some("5919637922".parse::<Quantity>().unwrap())
    );
    assert_eq!(listed.base_price, None);

    // The broker may have no listing date.
    let undated = details_with("005930", "KOSPI", |value| {
        value["listDate"] = serde_json::Value::Null;
    });
    assert_eq!(one(undated).await.unwrap().first().unwrap().listed_on, None);
}

#[tokio::test]
async fn toss_symbol_10_no_state_is_claimed() {
    let suspended = details_with("005930", "KOSPI", |value| {
        value["koreanMarketDetail"]["krxTradingSuspended"] = true.into();
        value["koreanMarketDetail"]["liquidationTrading"] = true.into();
    });

    let symbols = one(suspended).await.unwrap();

    assert_eq!(symbols.first().unwrap().state, None);
}

#[tokio::test]
async fn toss_symbol_11_kospi_comes_first_each_market_in_the_order_of_its_list() {
    let (_server, toss) = client([
        list(&["005930", "000660"]),
        list(&["247540", "035720"]),
        // The details come in another order.
        batch(&[
            details("035720", "KOSDAQ"),
            details("000660", "KOSPI"),
            details("247540", "KOSDAQ"),
            details("005930", "KOSPI"),
        ]),
    ])
    .await;

    let symbols = toss.symbols().await.unwrap();

    let codes: Vec<_> = symbols.iter().map(|listed| listed.symbol.code()).collect();
    assert_eq!(codes, ["005930", "000660", "247540", "035720"]);
}

#[tokio::test]
async fn toss_symbol_12_a_symbol_without_details_is_left_out_with_a_warning() {
    let (log, _guard) = capture_log();
    let (_server, toss) = client([
        list(&["005930", "000660"]),
        list(&["035720"]),
        batch(&[details("005930", "KOSPI")]),
    ])
    .await;

    let symbols = toss.symbols().await.unwrap();

    assert_eq!(symbols.len(), 1);
    let text = log.text();
    assert!(
        text.contains("WARN") && text.contains("missing=2"),
        "{text}"
    );
}

#[tokio::test]
async fn toss_symbol_13_an_element_that_cannot_be_read_fails_the_call() {
    // A code in a list that is no Korean symbol.
    let (_server, toss) = client([list(&["005930"]), list(&["bad code!"])]).await;
    let error = toss.symbols().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
    let shown = error.to_string();
    assert!(
        shown.contains("KOSDAQ") && shown.contains("symbol"),
        "{shown}"
    );
    assert!(!shown.contains("bad code"), "{shown}");

    let cases: [(Edit, &str); 9] = [
        (|value| value["name"] = "".into(), "name"),
        (|value| value["name"] = 7.into(), "name"),
        (
            |value| value["isinCode"] = serde_json::Value::Null,
            "isinCode",
        ),
        (
            |value| value["securityType"] = serde_json::Value::Null,
            "securityType",
        ),
        (
            |value| {
                value.as_object_mut().unwrap().remove("market");
            },
            "market",
        ),
        (|value| value["listDate"] = "19750611".into(), "listDate"),
        (|value| value["listDate"] = 19_750_611.into(), "listDate"),
        (
            |value| value["sharesOutstanding"] = "5919637922.5".into(),
            "sharesOutstanding",
        ),
        (
            |value| value["sharesOutstanding"] = 5_919_637_922_u64.into(),
            "sharesOutstanding",
        ),
    ];
    for (edit, field) in cases {
        let error = one(details_with("005930", "KOSPI", edit))
            .await
            .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{field}");
        let shown = format!("{error} {error:?}");
        assert!(shown.contains("KOSPI") && shown.contains(field), "{shown}");
        assert!(
            !shown.contains("5919637922") && !shown.contains("종목"),
            "{shown}"
        );
    }
}

#[tokio::test]
async fn toss_symbol_14_fields_that_are_not_read_may_have_any_shape() {
    let odd = details_with("005930", "KOSPI", |value| {
        value["englishName"] = serde_json::Value::Null;
        value["isCommonShare"] = "yes".into();
        value["status"] = 1.into();
        value["currency"] = serde_json::json!(["KRW"]);
        value["leverageFactor"] = serde_json::json!({"x": 2});
        value["koreanMarketDetail"]["krxTradingSuspended"] = "no".into();
        value.as_object_mut().unwrap().remove("delistDate");
        value["added"] = "later".into();
    });
    let body = format!(
        r#"{{"result":[{{"symbol":"AAPL","market":"NASDAQ"}},{{}},{{"symbol":7}},{odd}]}}"#
    );
    let (_server, toss) = client([
        Reply::json(200, r#"{"result":[{"symbol":"005930"}]}"#),
        list(&[]),
        Reply::json(200, &body),
    ])
    .await;

    let symbols = toss.symbols().await.unwrap();

    assert_eq!(symbols.len(), 1);
}

#[tokio::test]
async fn toss_symbol_15_the_responses_are_not_logged() {
    let (log, _guard) = capture_log();
    let (_server, toss) = client([
        list(&["005930"]),
        list(&[]),
        batch(&[details("005930", "KOSPI")]),
    ])
    .await;

    toss.symbols().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let text = log.text();
    assert!(text.contains("toss_http"), "{text}");
    for part in ["005930", "종목", "KR7", "5919637922"] {
        assert!(!text.contains(part), "{part} was logged: {text}");
    }
}

#[tokio::test]
async fn toss_symbol_16_a_symbol_in_both_lists_is_returned_once_at_its_first_position() {
    let (server, toss) = client([
        list(&["005930", "000660"]),
        list(&["000660", "035720"]),
        batch(&[
            details("005930", "KOSPI"),
            details("000660", "KOSPI"),
            details("035720", "KOSDAQ"),
        ]),
    ])
    .await;

    let symbols = toss.symbols().await.unwrap();

    let codes: Vec<_> = symbols.iter().map(|listed| listed.symbol.code()).collect();
    assert_eq!(codes, ["005930", "000660", "035720"]);
    assert_eq!(
        targets(&server).last().unwrap(),
        "GET /api/v1/stocks?symbols=005930%2C000660%2C035720"
    );
}
