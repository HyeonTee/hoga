//! Tests for the market calendar query. `kis_cal_N` in a test name refers to `KIS-CAL-N` in the
//! spec.
//!
//! The fixtures have the shape of the responses received from the live server on 2026-12-22.

use std::num::NonZeroU32;
use std::time::Duration;

use hoga_core::jiff::ToSpan;
use hoga_core::{LiveReadOnly, LiveTrading, RateLimiter};
use serde_json::{Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, live};
use crate::http::test_server::{FakeServer, Reply};

fn date(text: &str) -> Date {
    text.parse().unwrap()
}

/// A day as KIS sends it. Weekends are closed; so is every date in `closed`.
fn row(day: Date, closed: &[Date]) -> Value {
    let weekday = day.weekday().to_sunday_one_offset();
    let open = !(weekday == 1 || weekday == 7 || closed.contains(&day));
    let flag = |yes: bool| if yes { "Y" } else { "N" };
    json!({
        "bass_dt": crate::kst::compact(day).unwrap(),
        "wday_dvsn_cd": format!("{weekday:02}"),
        "bzdy_yn": flag(open),
        "tr_day_yn": "Y",
        "opnd_yn": flag(open),
        "sttl_day_yn": flag(open)
    })
}

fn reply_rows(rows: &[Value]) -> Reply {
    let body = json!({
        "ctx_area_nk": "20270114            ",
        "ctx_area_fk": "20261222            ",
        "output": rows,
        "rt_cd": "0",
        "msg_cd": "KIOK0500",
        "msg1": "조회가 계속됩니다..다음버튼을 Click 하십시오."
    });
    // KIS reports a next page on every response.
    Reply::json(200, &body.to_string()).with_header("tr_cont", "M")
}

/// The 24 days from `first`, as one response.
fn page(first: Date) -> Reply {
    let rows: Vec<Value> = (0..24)
        .map(|offset| row(first.checked_add(offset.days()).unwrap(), &[]))
        .collect();
    reply_rows(&rows)
}

async fn client_with(
    server: &FakeServer,
    retry: RetryPolicy,
    replies: impl IntoIterator<Item = Reply>,
) -> Kis<LiveReadOnly> {
    server.script(std::iter::once(issued()).chain(replies));
    live(server)
        .rate_limiter(RateLimiter::unlimited())
        .retry(retry)
        .token_in_memory()
        .build()
        .await
        .unwrap()
}

async fn client(
    server: &FakeServer,
    replies: impl IntoIterator<Item = Reply>,
) -> Kis<LiveReadOnly> {
    client_with(server, RetryPolicy::none(), replies).await
}

fn queries(server: &FakeServer) -> Vec<crate::http::test_server::Received> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.method == "GET")
        .collect()
}

fn start_of(request: &crate::http::test_server::Received) -> String {
    let url = reqwest::Url::parse(&format!("http://localhost{}", request.target)).unwrap();
    url.query_pairs()
        .find(|(name, _)| name == "BASS_DT")
        .unwrap()
        .1
        .into_owned()
}

async fn decode_error(rows: &[Value]) -> Error {
    let server = FakeServer::start().await;
    let kis = client(&server, [reply_rows(rows)]).await;
    let first = date("2026-12-22");
    let error = kis.market_days(first..=first).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode, "{error}");
    error
}

#[test]
fn kis_cal_1_live_modes_can_ask_for_the_calendar() {
    fn check<M: Mode<Environment = LiveEnvironment>>(kis: &Kis<M>, day: Date) {
        drop(kis.market_days(day..=day));
    }

    // Compiling is passing. That a paper client cannot is shown by the `compile_fail` example.
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kis_cal_2_the_request_asks_from_the_first_date() {
    let server = FakeServer::start().await;
    let first = date("2026-12-22");
    let kis = client(&server, [page(first)]).await;

    kis.market_days(first..=first).await.unwrap();

    let requests = queries(&server);
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.header("tr_id"), Some("CTCA0903R"));
    assert_eq!(
        request.target,
        format!("{PATH}?BASS_DT=20261222&CTX_AREA_NK=&CTX_AREA_FK=")
    );
}

#[tokio::test]
async fn kis_cal_3_a_range_that_is_too_long_or_empty_sends_nothing() {
    let server = FakeServer::start().await;
    let kis = client(&server, []).await;
    let first = date("2026-01-01");

    let long = kis
        .market_days(first..=first.checked_add(366.days()).unwrap())
        .await
        .unwrap_err();
    assert_eq!(long.kind(), ErrorKind::InvalidRequest);
    let far = kis.market_days(first..=Date::MAX).await.unwrap_err();
    assert_eq!(far.kind(), ErrorKind::InvalidRequest);

    let backwards = kis
        .market_days(first..=first.yesterday().unwrap())
        .await
        .unwrap();
    assert!(backwards.is_empty());
    assert!(queries(&server).is_empty());
}

#[tokio::test]
async fn kis_cal_4_a_long_range_is_fetched_24_days_at_a_time() {
    let server = FakeServer::start().await;
    let first = date("2026-12-22");
    let last = first.checked_add(49.days()).unwrap();
    let pages = [0, 24, 48].map(|offset| page(first.checked_add(offset.days()).unwrap()));
    let kis = client(&server, pages).await;

    let days = kis.market_days(first..=last).await.unwrap();

    // 50 days, in order, with nothing past the end of the range.
    assert_eq!(days.len(), 50);
    assert_eq!((days[0].date, days[49].date), (first, last));
    assert!(days.windows(2).all(|pair| pair[0].date < pair[1].date));
    let starts: Vec<String> = queries(&server).iter().map(start_of).collect();
    assert_eq!(starts, ["20261222", "20270115", "20270208"]);
    // The continuation header is never sent: each request is a query of its own.
    assert!(
        queries(&server)
            .iter()
            .all(|request| request.header("tr_cont") != Some("N"))
    );
}

#[tokio::test]
async fn kis_cal_4_a_server_that_never_gets_there_is_given_up_on() {
    let server = FakeServer::start().await;
    let first = date("2026-01-01");
    // One day per response.
    let replies: Vec<Reply> = (0..40)
        .map(|offset| reply_rows(&[row(first.checked_add(offset.days()).unwrap(), &[])]))
        .collect();
    let kis = client(&server, replies).await;

    let error = kis
        .market_days(first..=first.checked_add(100.days()).unwrap())
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert_eq!(queries(&server).len(), 32);
}

#[tokio::test]
async fn kis_cal_5_a_failed_query_is_retried_by_the_configured_policy() {
    let server = FakeServer::start().await;
    let limited = Reply::json(
        500,
        r#"{"rt_cd":"1","msg_cd":"EGW00201","msg1":"초당 거래건수를 초과하였습니다."}"#,
    );
    let retry = RetryPolicy::default()
        .with_max_attempts(NonZeroU32::new(2).unwrap())
        .with_base_delay(Duration::from_millis(1))
        .with_max_delay(Duration::from_millis(1));
    let first = date("2026-12-22");
    let kis = client_with(&server, retry, [limited, page(first)]).await;

    kis.market_days(first..=first).await.unwrap();

    assert_eq!(queries(&server).len(), 2);
}

#[tokio::test]
async fn kis_cal_6_a_day_is_read_from_its_flags() {
    let server = FakeServer::start().await;
    let first = date("2026-12-30");
    // Measured: the year-end closing day is a business day on which the market does not open.
    let mut closing = row(date("2026-12-31"), &[]);
    closing["opnd_yn"] = json!("N");
    closing["sttl_day_yn"] = json!("N");
    let rows = [
        row(first, &[]),
        closing,
        row(date("2027-01-01"), &[date("2027-01-01")]),
        row(date("2027-01-02"), &[]),
    ];
    let kis = client(&server, [reply_rows(&rows)]).await;

    let days = kis.market_days(first..=date("2027-01-02")).await.unwrap();

    let day = |text: &str, open, business_day, settlement_day| MarketDay {
        date: date(text),
        open,
        business_day,
        settlement_day,
    };
    assert_eq!(
        days,
        [
            day("2026-12-30", true, true, true),
            day("2026-12-31", false, true, false),
            day("2027-01-01", false, false, false),
            day("2027-01-02", false, false, false),
        ]
    );
}

#[tokio::test]
async fn kis_cal_7_a_response_without_the_expected_shape_is_a_decode_error() {
    let first = date("2026-12-22");
    for name in ["bass_dt", "bzdy_yn", "opnd_yn", "sttl_day_yn"] {
        for broken in [None, Some(json!("maybe")), Some(json!(""))] {
            let mut day = row(first, &[]);
            match broken {
                Some(value) => day[name] = value,
                None => {
                    day.as_object_mut().unwrap().remove(name);
                }
            }
            let error = decode_error(&[day]).await;
            assert!(error.to_string().contains(name), "{error}");
            assert!(!error.to_string().contains("maybe"), "{error}");
        }
    }

    // No days at all, an element that is not a day, and a day that is not on the calendar.
    decode_error(&[]).await;
    decode_error(&[json!("20261222")]).await;
    let mut impossible = row(first, &[]);
    impossible["bass_dt"] = json!("20261232");
    decode_error(&[impossible]).await;

    let server = FakeServer::start().await;
    let kis = client(&server, [Reply::json(200, r#"{"rt_cd":"0"}"#)]).await;
    let error = kis.market_days(first..=first).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
}

#[tokio::test]
async fn kis_cal_8_days_that_do_not_follow_the_date_asked_for_are_a_decode_error() {
    let first = date("2026-12-22");
    let second = date("2026-12-23");
    let third = date("2026-12-24");

    // Starting somewhere else, skipping a day, and repeating one.
    for rows in [
        vec![row(second, &[])],
        vec![row(first, &[]), row(third, &[])],
        vec![row(first, &[]), row(first, &[])],
    ] {
        let server = FakeServer::start().await;
        let kis = client(&server, [reply_rows(&rows)]).await;

        let error = kis.market_days(first..=third).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode);
    }
}

#[tokio::test]
async fn kis_cal_9_the_value_is_plain_and_the_future_is_send() {
    fn assert_value<T: Copy + std::fmt::Debug + Eq + Send + Sync>() {}
    fn assert_send<T: Send>(_: &T) {}
    assert_value::<MarketDay>();

    let server = FakeServer::start().await;
    let first = date("2026-12-22");
    let kis = client(
        &server,
        [page(first).after(Duration::from_millis(300)), page(first)],
    )
    .await;
    assert_send(&kis.market_days(first..=first));

    // A query dropped midway leaves the client usable.
    let abandoned =
        tokio::time::timeout(Duration::from_millis(30), kis.market_days(first..=first)).await;
    assert!(abandoned.is_err());
    assert_eq!(kis.market_days(first..=first).await.unwrap().len(), 1);
}
