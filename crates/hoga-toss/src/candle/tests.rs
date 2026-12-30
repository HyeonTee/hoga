//! Tests for the candle queries. `toss_candle_N` in a name refers to `TOSS-CANDLE-N` in the
//! spec.

use hoga_core::jiff::civil::date;
use hoga_core::{LiveReadOnly, RateLimiter, Venue};

use super::*;
use crate::client::tests::{issued, trader, viewer};
use crate::http::test_server::{FakeServer, Reply};

const NOT_FOUND: &str =
    r#"{"error":{"requestId":"r","code":"stock-not-found","message":"종목을 찾을 수 없습니다"}}"#;

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

/// One candle of a response: `(timestamp, open, high, low, close, volume)`.
type Row<'a> = (&'a str, u32, u32, u32, u32, u32);

fn candle((at, open, high, low, close, volume): Row<'_>) -> String {
    format!(
        r#"{{"timestamp":"{at}","openPrice":"{open}","highPrice":"{high}","lowPrice":"{low}","closePrice":"{close}","volume":"{volume}","currency":"KRW"}}"#
    )
}

/// A page of candles, newest first as the server sends them.
fn page(rows: &[Row<'_>], next: Option<&str>) -> Reply {
    let candles: Vec<String> = rows.iter().copied().map(candle).collect();
    let next = next.map_or("null".to_owned(), |next| format!("\"{next}\""));
    Reply::json(
        200,
        &format!(
            r#"{{"result":{{"candles":[{}],"nextBefore":{next}}}}}"#,
            candles.join(",")
        ),
    )
}

fn day(at: &str, close: u32) -> Row<'_> {
    (at, close, close + 500, close - 500, close, 1_000)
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

fn december() -> RangeInclusive<Date> {
    date(2026, 12, 28)..=date(2026, 12, 30)
}

// ---- Common ----

#[tokio::test]
async fn toss_candle_1_the_queries_work_in_both_modes() {
    fn assert_send<T: Send>(_: &T) {}
    let (_server, toss) = client([page(&[], None), page(&[], None)]).await;
    let server = FakeServer::start().await;
    server.script([issued(), page(&[], None)]);
    let trading = trader(&server).token_in_memory().build().await.unwrap();

    let daily = toss.candles(samsung(), CandlePeriod::Day, december());
    let minute = toss.minute_candles(samsung(), date(2026, 12, 30));
    assert_send(&daily);
    assert_send(&minute);
    assert_send(&toss.candles_on(samsung(), Venue::Krx, CandlePeriod::Day, december()));
    assert_send(&toss.minute_candles_on(samsung(), Venue::Krx, date(2026, 12, 30)));
    daily.await.unwrap();
    minute.await.unwrap();
    trading
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();
}

#[tokio::test]
async fn toss_candle_2_another_source_or_period_is_unsupported_and_sends_nothing() {
    let (server, toss) = client([]).await;
    let today = date(2026, 12, 30);

    let errors = [
        toss.candles_on(samsung(), Venue::Krx, CandlePeriod::Day, december())
            .await
            .unwrap_err(),
        toss.candles(samsung(), CandlePeriod::Week, december())
            .await
            .unwrap_err(),
        toss.candles(samsung(), CandlePeriod::Month, december())
            .await
            .unwrap_err(),
        toss.minute_candles_on(samsung(), Venue::Nxt, today)
            .await
            .unwrap_err(),
    ];

    for error in errors {
        assert_eq!(error.kind(), ErrorKind::Unsupported);
    }
    assert!(targets(&server).is_empty());
}

#[tokio::test]
async fn toss_candle_2_the_short_forms_ask_the_consolidated_feed() {
    let (server, toss) = client([page(&[], None), page(&[], None)]).await;

    toss.candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();
    toss.candles_on(
        samsung(),
        QuoteSource::Consolidated,
        CandlePeriod::Day,
        december(),
    )
    .await
    .unwrap();

    let sent = targets(&server);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent.first(), sent.last());
}

#[tokio::test]
async fn toss_candle_3_each_request_asks_for_200_adjusted_candles_in_the_chart_group() {
    let (log, _guard) = crate::test_log::capture_log();
    let (server, toss) = client([page(&[], None), page(&[], None)]).await;

    toss.candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();
    toss.minute_candles(samsung(), date(2026, 12, 30))
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert_eq!(
        targets(&server),
        [
            "GET /api/v1/candles?symbol=005930&interval=1d&count=200&adjusted=true&before=2026-12-31T00%3A00%3A00%2B09%3A00",
            "GET /api/v1/candles?symbol=005930&interval=1m&count=200&adjusted=true&before=2026-12-31T00%3A00%3A00%2B09%3A00",
        ]
    );
    let text = log.text();
    assert!(text.contains("group=\"MARKET_DATA_CHART\""), "{text}");
}

#[tokio::test]
async fn toss_candle_4_the_next_page_is_asked_for_with_the_time_as_received() {
    let (server, toss) = client([
        page(
            &[day("2026-12-30T00:00:00+09:00", 72_000)],
            // Another way to write the same kind of time: sent back untouched.
            Some("2026-12-29T15:00:00.000Z"),
        ),
        page(&[day("2026-12-29T00:00:00+09:00", 71_000)], None),
    ])
    .await;

    toss.candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();

    let sent = targets(&server);
    assert!(
        sent.last()
            .unwrap()
            .ends_with("&before=2026-12-29T15%3A00%3A00.000Z"),
        "{sent:?}"
    );
}

#[tokio::test]
async fn toss_candle_5_paging_stops_when_the_server_has_no_more_or_the_range_is_passed() {
    // No more pages.
    let (server, toss) = client([
        page(
            &[day("2026-12-30T00:00:00+09:00", 72_000)],
            Some("2026-12-29T00:00:00+09:00"),
        ),
        page(&[day("2026-12-29T00:00:00+09:00", 71_000)], None),
    ])
    .await;
    let candles = toss
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();
    assert_eq!(candles.len(), 2);
    assert_eq!(targets(&server).len(), 2);

    // The page reached a candle older than the range: the next page is not asked for.
    let (server, toss) = client([page(
        &[
            day("2026-12-28T00:00:00+09:00", 70_000),
            day("2026-12-24T00:00:00+09:00", 69_000),
        ],
        Some("2026-12-23T00:00:00+09:00"),
    )])
    .await;
    let candles = toss
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();
    assert_eq!(candles.len(), 1);
    assert_eq!(targets(&server).len(), 1);
}

#[tokio::test]
async fn toss_candle_5_paging_that_does_not_move_back_is_a_decode_error() {
    for next in [
        "2026-12-31T00:00:00+09:00",
        "2026-12-31T09:00:00+09:00",
        "not a time",
    ] {
        let (server, toss) = client([page(
            &[day("2026-12-30T00:00:00+09:00", 72_000)],
            Some(next),
        )])
        .await;

        let error = toss
            .candles(samsung(), CandlePeriod::Day, december())
            .await
            .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{next}");
        assert_eq!(targets(&server).len(), 1);
    }

    let body = r#"{"result":{"candles":[],"nextBefore":7}}"#;
    let (_server, toss) = client([Reply::json(200, body)]).await;
    let error = toss
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
}

#[tokio::test]
async fn toss_candle_5_a_call_sends_at_most_100_requests() {
    // Empty pages that each move back by one second never reach the range's start.
    let start = kst::midnight(date(2026, 12, 31)).unwrap();
    let replies: Vec<Reply> = (1..=101_u64)
        .map(|n| {
            let next = (start - Duration::from_secs(n)).to_string();
            page(&[], Some(&next))
        })
        .collect();
    let (server, toss) = client(replies).await;

    let error = toss
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert_eq!(targets(&server).len(), 100);
}

#[tokio::test]
async fn toss_candle_6_a_candle_that_cannot_be_read_is_a_decode_error() {
    let good = r#""timestamp":"2026-12-30T00:00:00+09:00","openPrice":"71600","highPrice":"72300","lowPrice":"71500","closePrice":"72000","volume":"3521000","currency":"KRW""#;
    let cases = [
        (
            r#""openPrice":"71600""#,
            r#""openPrice":"71600.5""#,
            "openPrice",
        ),
        (
            r#""highPrice":"72300""#,
            r#""highPrice":72300"#,
            "highPrice",
        ),
        (r#""lowPrice":"71500""#, r#""lowPrice":"0""#, "lowPrice"),
        (r#""closePrice":"72000","#, "", "closePrice"),
        (r#""volume":"3521000""#, r#""volume":"-1""#, "volume"),
        (r#""currency":"KRW""#, r#""currency":"USD""#, "currency"),
        // The high is below the low.
        (
            r#""highPrice":"72300""#,
            r#""highPrice":"71000""#,
            "contradict",
        ),
        // The open is above the high.
        (
            r#""openPrice":"71600""#,
            r#""openPrice":"72400""#,
            "contradict",
        ),
        // The close is below the low.
        (
            r#""closePrice":"72000""#,
            r#""closePrice":"71400""#,
            "contradict",
        ),
    ];

    for (from, to, named) in cases {
        assert!(good.contains(from));
        let body = format!(
            r#"{{"result":{{"candles":[{{{}}}],"nextBefore":null}}}}"#,
            good.replace(from, to)
        );
        let (_server, toss) = client([Reply::json(200, &body)]).await;

        let error = toss
            .candles(samsung(), CandlePeriod::Day, december())
            .await
            .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{to}");
        let shown = format!("{error} {error:?}");
        assert!(shown.contains(named), "{named} is not named: {shown}");
        assert!(
            !shown.contains("3521000") && !shown.contains("72300"),
            "{shown}"
        );
    }

    for body in [r#"{"result":{"nextBefore":null}}"#, r#"{"result":[]}"#] {
        let (_server, toss) = client([Reply::json(200, body)]).await;
        let error = toss
            .candles(samsung(), CandlePeriod::Day, december())
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Decode, "{body}");
    }
}

#[tokio::test]
async fn toss_candle_7_the_result_is_oldest_first_and_a_shared_candle_comes_once() {
    let (_server, toss) = client([
        page(
            &[
                day("2026-12-30T00:00:00+09:00", 72_000),
                day("2026-12-29T00:00:00+09:00", 71_000),
            ],
            // The boundary is inclusive: the next page starts with the same candle.
            Some("2026-12-29T00:00:00+09:00"),
        ),
        page(
            &[
                day("2026-12-29T00:00:00+09:00", 71_000),
                day("2026-12-28T00:00:00+09:00", 70_000),
            ],
            None,
        ),
    ])
    .await;

    let candles = toss
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();

    let dates: Vec<_> = candles.iter().map(|candle| candle.date).collect();
    assert_eq!(
        dates,
        [date(2026, 12, 28), date(2026, 12, 29), date(2026, 12, 30)]
    );
}

#[tokio::test]
async fn toss_candle_8_a_failed_page_fails_the_call() {
    let (_server, toss) = client([
        page(
            &[day("2026-12-30T00:00:00+09:00", 72_000)],
            Some("2026-12-29T00:00:00+09:00"),
        ),
        Reply::json(404, NOT_FOUND),
    ])
    .await;

    let error = toss
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(error.broker().unwrap().code(), "stock-not-found");
}

// ---- Daily candles ----

#[tokio::test]
async fn toss_candle_10_a_reversed_range_is_refused_before_sending() {
    let (server, toss) = client([]).await;

    let error = toss
        .candles(
            samsung(),
            CandlePeriod::Day,
            date(2026, 12, 30)..=date(2026, 12, 29),
        )
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(targets(&server).is_empty());
}

#[tokio::test]
async fn toss_candle_11_the_first_request_starts_at_the_end_of_the_last_day() {
    let (server, toss) = client([page(&[], None)]).await;

    toss.candles(
        samsung(),
        CandlePeriod::Day,
        date(2026, 2, 27)..=date(2026, 2, 28),
    )
    .await
    .unwrap();

    assert!(
        targets(&server)
            .first()
            .unwrap()
            .ends_with("&before=2026-03-01T00%3A00%3A00%2B09%3A00")
    );
}

#[tokio::test]
async fn toss_candle_12_the_date_is_the_korean_date_of_the_timestamp() {
    let (_server, toss) = client([page(
        &[
            // Another time of day, and another offset, are accepted.
            day("2026-12-30T15:30:00+09:00", 72_000),
            day("2026-12-28T15:00:00Z", 71_000),
            day("2026-12-28T00:00:00+09:00", 70_000),
        ],
        None,
    )])
    .await;

    let candles = toss
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();

    let dates: Vec<_> = candles.iter().map(|candle| candle.date).collect();
    assert_eq!(
        dates,
        [date(2026, 12, 28), date(2026, 12, 29), date(2026, 12, 30)]
    );
}

#[tokio::test]
async fn toss_candle_13_candles_outside_the_range_are_dropped() {
    let (server, toss) = client([page(
        &[
            // The day after the range, stamped exactly at the inclusive bound.
            day("2026-12-31T00:00:00+09:00", 73_000),
            day("2026-12-30T00:00:00+09:00", 72_000),
            day("2026-12-28T00:00:00+09:00", 70_000),
            day("2026-12-24T00:00:00+09:00", 69_000),
        ],
        Some("2026-12-23T00:00:00+09:00"),
    )])
    .await;

    let candles = toss
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();

    let closes: Vec<_> = candles.iter().map(|candle| candle.close).collect();
    assert_eq!(closes, [Price::from(70_000_u32), Price::from(72_000_u32)]);
    assert_eq!(targets(&server).len(), 1);
}

#[tokio::test]
async fn toss_candle_14_a_daily_candle_has_no_turnover() {
    let (_server, toss) = client([page(
        &[(
            "2026-12-30T00:00:00+09:00",
            71_600,
            72_300,
            71_500,
            72_000,
            3_521_000,
        )],
        None,
    )])
    .await;

    let candles = toss
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();

    assert_eq!(
        candles,
        [Candle::new(
            date(2026, 12, 30),
            Price::from(71_600_u32),
            Price::from(72_300_u32),
            Price::from(71_500_u32),
            Price::from(72_000_u32),
            Quantity::from(3_521_000_u32),
        )]
    );
    assert_eq!(candles.first().unwrap().turnover, None);
}

// ---- Minute candles ----

#[tokio::test]
async fn toss_candle_15_minute_candles_start_at_the_end_of_the_day() {
    let (server, toss) = client([page(&[], None)]).await;

    toss.minute_candles(samsung(), date(2026, 12, 31))
        .await
        .unwrap();

    assert!(
        targets(&server).first().unwrap().ends_with(
            "interval=1m&count=200&adjusted=true&before=2027-01-01T00%3A00%3A00%2B09%3A00"
        )
    );
}

#[tokio::test]
async fn toss_candle_16_a_minute_candle_starts_a_minute_before_its_timestamp() {
    let (_server, toss) = client([page(
        &[(
            "2026-12-30T09:01:00+09:00",
            71_600,
            72_300,
            71_500,
            72_000,
            3_521,
        )],
        None,
    )])
    .await;

    let candles = toss
        .minute_candles(samsung(), date(2026, 12, 30))
        .await
        .unwrap();

    assert_eq!(
        candles,
        [MinuteCandle::new(
            kst::instant("2026-12-30T09:00:00+09:00").unwrap(),
            Price::from(71_600_u32),
            Price::from(72_300_u32),
            Price::from(71_500_u32),
            Price::from(72_000_u32),
            Quantity::from(3_521_u32),
        )]
    );
}

#[tokio::test]
async fn toss_candle_17_only_the_minutes_of_that_day_are_returned() {
    let (server, toss) = client([
        page(
            &[
                // Starts at 23:59 of the day: kept.
                day("2026-12-31T00:00:00+09:00", 72_500),
                day("2026-12-30T20:00:00+09:00", 72_000),
            ],
            Some("2026-12-30T19:59:00+09:00"),
        ),
        page(
            &[
                day("2026-12-30T08:01:00+09:00", 71_000),
                // Starts at 23:59 of the day before: dropped, and reading stops.
                day("2026-12-30T00:00:00+09:00", 70_500),
                day("2026-12-29T20:00:00+09:00", 70_000),
            ],
            Some("2026-12-29T19:59:00+09:00"),
        ),
    ])
    .await;

    let candles = toss
        .minute_candles(samsung(), date(2026, 12, 30))
        .await
        .unwrap();

    let starts: Vec<_> = candles
        .iter()
        .map(|candle| candle.start.to_string())
        .collect();
    assert_eq!(
        starts,
        [
            "2026-12-29T23:00:00Z", // 08:00 Korean time
            "2026-12-30T10:59:00Z", // 19:59
            "2026-12-30T14:59:00Z", // 23:59
        ]
    );
    assert_eq!(targets(&server).len(), 2);
}

#[tokio::test]
async fn toss_candle_18_a_minute_without_trades_is_returned_as_sent() {
    let (_server, toss) = client([page(
        &[
            (
                "2026-12-30T09:03:00+09:00",
                72_000,
                72_000,
                72_000,
                72_000,
                0,
            ),
            (
                "2026-12-30T09:02:00+09:00",
                72_000,
                72_100,
                71_900,
                72_000,
                15,
            ),
        ],
        None,
    )])
    .await;

    let candles = toss
        .minute_candles(samsung(), date(2026, 12, 30))
        .await
        .unwrap();

    assert_eq!(candles.len(), 2);
    assert_eq!(candles.last().unwrap().volume, Quantity::from(0_u32));
}

#[tokio::test]
async fn toss_candle_19_a_day_without_trading_is_an_empty_list() {
    let (_server, toss) = client([
        page(&[], None),
        // Or the server answers with the day before.
        page(
            &[day("2026-12-24T20:00:00+09:00", 70_000)],
            Some("2026-12-24T19:59:00+09:00"),
        ),
    ])
    .await;

    for _ in 0..2 {
        let candles = toss
            .minute_candles(samsung(), date(2026, 12, 25))
            .await
            .unwrap();
        assert!(candles.is_empty());
    }
}

#[tokio::test]
async fn toss_candle_20_a_timestamp_without_an_offset_is_a_decode_error() {
    for bad in ["2026-12-30T09:01:00", "20261230090100", "", "2026-12-30"] {
        let (_server, toss) = client([page(&[day(bad, 72_000)], None)]).await;

        let error = toss
            .minute_candles(samsung(), date(2026, 12, 30))
            .await
            .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{bad}");
        assert!(error.to_string().contains("timestamp"), "{error}");
    }
}
