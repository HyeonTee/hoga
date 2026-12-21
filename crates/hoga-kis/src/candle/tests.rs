//! 봉 조회의 테스트. 이름의 `kis_candle_N`은 명세의 `KIS-CANDLE-N`을 가리킨다.
//!
//! 응답 자료는 2026-12-21에 모의투자에서 받은 응답에서 값만 남긴 것이다.

use std::time::Duration;

use hoga_core::jiff::civil::date;
use hoga_core::{LiveReadOnly, LiveTrading, Paper, RateLimiter};
use serde_json::{Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Received, Reply};

const PERIOD: &str = "/uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice";
const MINUTE: &str = "/uapi/domestic-stock/v1/quotations/inquire-time-dailychartprice";

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

/// 일봉 한 줄. 읽지 않는 항목도 남겨 두었다.
fn row(day: &str, close: u32) -> Value {
    json!({
        "stck_bsop_date": day,
        "stck_clpr": close.to_string(),
        "stck_oprc": "180500",
        "stck_hgpr": "181300",
        "stck_lwpr": "177300",
        "acml_vol": "7727751",
        "acml_tr_pbmn": "1384683005750",
        "flng_cls_code": "00",
        "prtt_rate": "0.00",
        "mod_yn": "N",
        "prdy_vrss_sign": "2",
        "prdy_vrss": "3000",
        "revl_issu_reas": ""
    })
}

fn rows(days: &[&str]) -> Vec<Value> {
    days.iter().map(|day| row(day, 181_100)).collect()
}

fn body(output1: &Value, output2: &Value) -> Reply {
    let body = json!({
        "output1": output1,
        "output2": output2,
        "rt_cd": "0",
        "msg_cd": "MCA00000",
        "msg1": "정상처리 되었습니다."
    });
    Reply::json(200, &body.to_string())
}

/// 삼성전자의 기간별 봉 응답.
fn period(rows: Vec<Value>) -> Reply {
    let summary = json!({
        "prdy_vrss": "3000",
        "hts_kor_isnm": "삼성전자",
        "stck_prpr": "181100",
        "stck_shrn_iscd": "005930"
    });
    body(&summary, &Value::Array(rows))
}

/// 없는 종목의 기간별 봉 응답. 종목 코드와 이름이 빠지고 값은 모두 0이다.
fn period_missing() -> Reply {
    body(&json!({"prdy_vrss": "0", "stck_prpr": "0"}), &json!([]))
}

/// 1분봉 한 줄.
fn minute_row(day: &str, time: &str) -> Value {
    json!({
        "stck_bsop_date": day,
        "stck_cntg_hour": time,
        "stck_prpr": "177950",
        "stck_oprc": "177850",
        "stck_hgpr": "178000",
        "stck_lwpr": "177800",
        "cntg_vol": "7019",
        "acml_tr_pbmn": "1334360319150"
    })
}

/// 그 시각부터 과거로 1분씩 `count`개의 줄.
fn minutes_back(day: &str, hour: u32, minute: u32, count: u32) -> Vec<Value> {
    (0..count)
        .map(|back| {
            let at = hour * 60 + minute - back;
            minute_row(day, &format!("{:02}{:02}00", at / 60, at % 60))
        })
        .collect()
}

fn minute(rows: Vec<Value>) -> Reply {
    let summary = json!({"prdy_vrss": "3000", "hts_kor_isnm": "삼성전자", "stck_prpr": "181100"});
    body(&summary, &Value::Array(rows))
}

fn minute_missing() -> Reply {
    body(&json!({"prdy_vrss": "0", "stck_prpr": "0"}), &json!([]))
}

/// 토큰을 받은 클라이언트. 호출 제한은 꺼 둔다.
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

/// 가짜 서버가 받은 조회 요청. 토큰 발급 요청은 뺀다.
fn queries(server: &FakeServer) -> Vec<Received> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.method == "GET")
        .collect()
}

/// 요청의 쿼리에서 그 이름의 값.
fn param(request: &Received, name: &str) -> String {
    let (_, query) = request.target.split_once('?').unwrap();
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_owned())
        .unwrap_or_else(|| panic!("{name}이 쿼리에 없다: {}", request.target))
}

fn params(server: &FakeServer, name: &str) -> Vec<String> {
    queries(server)
        .iter()
        .map(|request| param(request, name))
        .collect()
}

fn december() -> RangeInclusive<Date> {
    date(2026, 12, 1)..=date(2026, 12, 21)
}

async fn period_error(reply: Reply) -> Error {
    let server = FakeServer::start().await;
    let kis = client(&server, [reply]).await;
    kis.candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap_err()
}

async fn minute_error(reply: Reply) -> Error {
    let server = FakeServer::start().await;
    let kis = client(&server, [reply]).await;
    kis.minute_candles(samsung(), date(2026, 12, 18))
        .await
        .unwrap_err()
}

fn with(mut row: Value, name: &str, value: Value) -> Value {
    row.as_object_mut().unwrap().insert(name.to_owned(), value);
    row
}

fn without(mut row: Value, name: &str) -> Value {
    row.as_object_mut().unwrap().remove(name);
    row
}

fn dates_of(candles: &[Candle]) -> Vec<String> {
    candles
        .iter()
        .map(|candle| candle.date.to_string())
        .collect()
}

// ---- 공통 ----

#[test]
fn kis_candle_1_every_mode_can_ask_for_candles() {
    fn assert_send<T: Send>(_: &T) {}
    fn check<M: Mode>(kis: &Kis<M>) {
        let symbol = Symbol::kr("005930").unwrap();
        let day = date(2026, 12, 18);
        assert_send(&kis.candles(symbol, CandlePeriod::Day, day..=day));
        assert_send(&kis.candles_on(symbol, Venue::Nxt, CandlePeriod::Week, day..=day));
        assert_send(&kis.minute_candles(symbol, day));
        assert_send(&kis.minute_candles_on(symbol, QuoteSource::Consolidated, day));
    }

    // 컴파일되면 통과다. 세 모드 모두에 메서드가 있다.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kis_candle_1_a_query_dropped_midway_leaves_the_client_usable() {
    let server = FakeServer::start().await;
    let slow = period(rows(&["20261221"])).after(Duration::from_millis(300));
    let kis = client(&server, [slow, period(rows(&["20261221"])), period(vec![])]).await;

    let abandoned = tokio::time::timeout(
        Duration::from_millis(30),
        kis.candles(samsung(), CandlePeriod::Day, december()),
    )
    .await;
    assert!(abandoned.is_err());

    let candles = kis
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();
    assert_eq!(dates_of(&candles), ["2026-12-21"]);
}

#[tokio::test]
async fn kis_candle_2_the_plain_methods_ask_krx() {
    let server = FakeServer::start().await;
    let day = date(2026, 12, 18);
    let kis = client(
        &server,
        [
            period(rows(&["20261218"])),
            period(rows(&["20261218"])),
            minute(minutes_back("20261218", 9, 1, 2)),
            minute(minutes_back("20261218", 9, 1, 2)),
        ],
    )
    .await;

    let plain = kis.candles(samsung(), CandlePeriod::Day, day..=day).await;
    let krx = kis
        .candles_on(samsung(), Venue::Krx, CandlePeriod::Day, day..=day)
        .await;
    assert_eq!(plain.unwrap(), krx.unwrap());
    let plain = kis.minute_candles(samsung(), day).await;
    let krx = kis.minute_candles_on(samsung(), Venue::Krx, day).await;
    assert_eq!(plain.unwrap(), krx.unwrap());

    let requests = queries(&server);
    assert_eq!(requests[0].target, requests[1].target);
    assert_eq!(requests[2].target, requests[3].target);
    assert_eq!(params(&server, "FID_COND_MRKT_DIV_CODE"), ["J"; 4]);
}

#[tokio::test]
async fn kis_candle_4_every_source_that_exists_today_becomes_a_request() {
    // 한국 시장이 아닌 종목과 모르는 거래소는 `hoga-core`의 `#[non_exhaustive]` enum에
    // 항목이 생겨야 만들 수 있다. 지금 만들 수 있는 값은 모두 요청이 된다.
    let server = FakeServer::start().await;
    let day = date(2026, 12, 18);
    let sources = [
        QuoteSource::Venue(Venue::Krx),
        QuoteSource::Venue(Venue::Nxt),
        QuoteSource::Consolidated,
    ];
    let replies = sources
        .iter()
        .flat_map(|_| [period(rows(&["20261218"])), minute(vec![])]);
    let kis = client(&server, replies).await;

    for source in sources {
        kis.candles_on(samsung(), source, CandlePeriod::Day, day..=day)
            .await
            .unwrap();
        kis.minute_candles_on(samsung(), source, day).await.unwrap();
    }

    assert_eq!(
        params(&server, "FID_COND_MRKT_DIV_CODE"),
        ["J", "J", "NX", "NX", "UN", "UN"]
    );
    assert_eq!(params(&server, "FID_INPUT_ISCD"), ["005930"; 6]);
}

#[tokio::test]
async fn kis_candle_5_years_that_cannot_be_written_in_four_digits_are_refused() {
    let server = FakeServer::start().await;
    let kis = client(&server, []).await;
    let ancient = date(0, 12, 31);
    let today = date(2026, 12, 21);

    for dates in [ancient..=today, date(-5, 1, 1)..=ancient, today..=ancient] {
        let error = kis
            .candles(samsung(), CandlePeriod::Year, dates)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    }
    let error = kis.minute_candles(samsung(), ancient).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidRequest);

    assert!(queries(&server).is_empty());
}

// ---- 일, 주, 월, 년 봉의 요청 ----

#[tokio::test]
async fn kis_candle_3_the_request_is_a_query_for_adjusted_candles() {
    let server = FakeServer::start().await;
    let periods = [
        (CandlePeriod::Day, "D"),
        (CandlePeriod::Week, "W"),
        (CandlePeriod::Month, "M"),
        (CandlePeriod::Year, "Y"),
    ];
    let kis = client(&server, periods.map(|_| period(vec![]))).await;

    for (period, _) in periods {
        kis.candles(samsung(), period, december()).await.unwrap();
    }

    let requests = queries(&server);
    assert_eq!(requests.len(), 4);
    for (request, (_, code)) in requests.iter().zip(periods) {
        assert_eq!(
            request.target,
            format!(
                "{PERIOD}?FID_COND_MRKT_DIV_CODE=J&FID_INPUT_ISCD=005930\
                 &FID_INPUT_DATE_1=20261201&FID_INPUT_DATE_2=20261221\
                 &FID_PERIOD_DIV_CODE={code}&FID_ORG_ADJ_PRC=0"
            )
        );
        assert_eq!(request.header("tr_id"), Some("FHKST03010100"));
        assert!(
            request
                .header("authorization")
                .is_some_and(|value| value.starts_with("Bearer "))
        );
        assert!(request.body.is_empty());
    }
}

#[tokio::test]
async fn kis_candle_3_a_failed_query_is_retried_by_the_configured_policy() {
    let server = FakeServer::start().await;
    let limited = Reply::json(
        500,
        r#"{"rt_cd":"1","msg_cd":"EGW00201","msg1":"초당 거래건수를 초과하였습니다."}"#,
    );
    let retry = RetryPolicy::default()
        .with_max_attempts(std::num::NonZeroU32::new(2).unwrap())
        .with_base_delay(Duration::from_millis(1))
        .with_max_delay(Duration::from_millis(1));
    let kis = client_with(&server, retry, [limited, period(vec![])]).await;

    let candles = kis.candles(samsung(), CandlePeriod::Day, december()).await;

    assert!(candles.unwrap().is_empty());
    assert_eq!(queries(&server).len(), 2);
}

#[tokio::test]
async fn kis_candle_6_a_reversed_range_is_empty_without_asking() {
    let server = FakeServer::start().await;
    let kis = client(&server, []).await;

    let candles = kis
        .candles(
            samsung(),
            CandlePeriod::Day,
            date(2026, 12, 21)..=date(2026, 12, 1),
        )
        .await
        .unwrap();

    assert!(candles.is_empty());
    assert!(queries(&server).is_empty());
}

#[tokio::test]
async fn kis_candle_10_the_next_request_ends_the_day_before_the_earliest_candle() {
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            period(rows(&["20261221", "20261218", "20261217"])),
            period(rows(&["20261216", "20261215"])),
            period(vec![]),
        ],
    )
    .await;

    kis.candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();

    assert_eq!(
        params(&server, "FID_INPUT_DATE_2"),
        ["20261221", "20261216", "20261214"]
    );
    assert_eq!(params(&server, "FID_INPUT_DATE_1"), ["20261201"; 3]);
    // 연속 조회 헤더로 다음 쪽을 청하지 않는다.
    for request in queries(&server) {
        assert_ne!(request.header("tr_cont"), Some("N"));
    }
}

#[tokio::test]
async fn kis_candle_11_a_short_response_does_not_end_the_query_but_an_empty_one_does() {
    // 2026-12-21 실측: 끝이 오늘인 월봉은 가장 오래된 봉이 빠져 오고, 그 앞을 다시 물으면
    // 온다.
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            period(rows(&["20261221"])),
            period(rows(&["20261130"])),
            period(vec![]),
        ],
    )
    .await;

    let candles = kis
        .candles(
            samsung(),
            CandlePeriod::Month,
            date(2026, 11, 1)..=date(2026, 12, 21),
        )
        .await
        .unwrap();

    assert_eq!(dates_of(&candles), ["2026-11-30", "2026-12-21"]);
    assert_eq!(queries(&server).len(), 3);
}

#[tokio::test]
async fn kis_candle_11_nothing_is_asked_before_the_start_of_the_range() {
    let server = FakeServer::start().await;
    let kis = client(&server, [period(rows(&["20261202", "20261201"]))]).await;

    let candles = kis
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();

    // 가장 이른 봉이 기간의 시작이라 그 전날은 묻지 않는다.
    assert_eq!(candles.len(), 2);
    assert_eq!(queries(&server).len(), 1);
}

#[tokio::test]
async fn kis_candle_12_a_query_that_never_ends_is_a_decode_error() {
    let server = FakeServer::start().await;
    let start = date(2020, 1, 1);
    let mut day = date(2026, 12, 21);
    let mut replies = Vec::new();
    for _ in 0..200 {
        replies.push(period(rows(&[&kst::compact(day).unwrap()])));
        day = day.yesterday().unwrap();
    }
    let kis = client(&server, replies).await;

    let error = kis
        .candles(samsung(), CandlePeriod::Day, start..=date(2026, 12, 21))
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert_eq!(queries(&server).len(), 200);
}

#[tokio::test]
async fn kis_candle_12_minute_candles_that_never_end_are_a_decode_error() {
    // 1초 간격의 봉을 끝없이 주는 서버. 응답마다 120줄이 가득 차고 순서도 맞는다.
    let server = FakeServer::start().await;
    let mut second = 24 * 60 * 60;
    let mut replies = Vec::new();
    for _ in 0..200 {
        let rows = (0..120)
            .map(|_| {
                second -= 1;
                let time = format!(
                    "{:02}{:02}{:02}",
                    second / 3600,
                    second / 60 % 60,
                    second % 60
                );
                minute_row("20261218", &time)
            })
            .collect();
        replies.push(minute(rows));
    }
    let kis = client(&server, replies).await;

    let error = kis
        .minute_candles(samsung(), date(2026, 12, 18))
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert_eq!(queries(&server).len(), 200);
}

// ---- 일, 주, 월, 년 봉의 응답 ----

#[tokio::test]
async fn kis_candle_20_the_measured_response_becomes_candles() {
    let server = FakeServer::start().await;
    let kis = client(&server, [period(vec![row("20261221", 181_100)])]).await;

    let day = date(2026, 12, 21);
    let candles = kis
        .candles(samsung(), CandlePeriod::Day, day..=day)
        .await
        .unwrap();

    assert_eq!(candles.len(), 1);
    let candle = &candles[0];
    assert_eq!(candle.date, day);
    assert_eq!(candle.open, Price::from(180_500_u32));
    assert_eq!(candle.high, Price::from(181_300_u32));
    assert_eq!(candle.low, Price::from(177_300_u32));
    assert_eq!(candle.close, Price::from(181_100_u32));
    assert_eq!(candle.volume, Quantity::from(7_727_751_u32));
    assert_eq!(candle.turnover, Amount::from(1_384_683_005_750_i64));
}

#[tokio::test]
async fn kis_candle_21_candles_come_back_oldest_first() {
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            period(rows(&["20261221", "20261218"])),
            period(rows(&["20261217", "20261216"])),
            period(vec![]),
        ],
    )
    .await;

    let candles = kis
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();

    assert_eq!(
        dates_of(&candles),
        ["2026-12-16", "2026-12-17", "2026-12-18", "2026-12-21"]
    );
}

#[tokio::test]
async fn kis_candle_22_candles_outside_the_range_are_dropped() {
    // 2026-12-21 실측: 아직 오지 않은 기간을 물으면 가장 최근 거래일의 봉 하나를 준다.
    let server = FakeServer::start().await;
    let kis = client(&server, [period(rows(&["20261221"]))]).await;

    let candles = kis
        .candles(
            samsung(),
            CandlePeriod::Day,
            date(2027, 1, 1)..=date(2027, 1, 31),
        )
        .await
        .unwrap();

    assert!(candles.is_empty());
    assert_eq!(queries(&server).len(), 1);
}

#[tokio::test]
async fn kis_candle_23_candles_out_of_order_are_a_decode_error() {
    for days in [vec!["20261217", "20261218"], vec!["20261218", "20261218"]] {
        let error = period_error(period(rows(&days))).await;
        assert_eq!(error.kind(), ErrorKind::Decode, "{days:?}");
    }

    // 다음 요청의 응답이 앞에서 받은 봉을 또 주어도 같다.
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            period(rows(&["20261221", "20261218"])),
            period(rows(&["20261218", "20261217"])),
        ],
    )
    .await;
    let error = kis
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
}

#[tokio::test]
async fn kis_candle_24_a_response_without_the_code_is_not_found() {
    let error = period_error(period_missing()).await;
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(!error.is_retryable());

    // 다른 항목의 모양보다 먼저 본다.
    let garbled = body(
        &json!({"stck_shrn_iscd": ""}),
        &json!([{"stck_bsop_date": 1}, "x"]),
    );
    assert_eq!(period_error(garbled).await.kind(), ErrorKind::NotFound);
    let no_rows = body(&json!({"hts_kor_isnm": "삼성전자"}), &json!(null));
    assert_eq!(period_error(no_rows).await.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn kis_candle_25_a_response_for_another_symbol_is_a_decode_error() {
    let other = body(
        &json!({"stck_shrn_iscd": "000660"}),
        &Value::Array(rows(&["20261221"])),
    );

    assert_eq!(period_error(other).await.kind(), ErrorKind::Decode);
}

#[tokio::test]
async fn kis_candle_26_missing_and_malformed_fields_name_the_field_but_not_the_value() {
    let fields = [
        "stck_bsop_date",
        "stck_oprc",
        "stck_hgpr",
        "stck_lwpr",
        "stck_clpr",
        "acml_vol",
        "acml_tr_pbmn",
    ];
    for name in fields {
        let error = period_error(period(vec![without(row("20261221", 1), name)])).await;
        assert_eq!(error.kind(), ErrorKind::Decode, "{name}");
        assert!(error.to_string().contains(name), "{name}: {error}");
    }

    let cases = [
        ("stck_bsop_date", json!("2026-12-21")),
        ("stck_bsop_date", json!("20261232")),
        ("stck_bsop_date", json!("")),
        ("stck_bsop_date", json!(20_261_221)),
        ("stck_clpr", json!("-181100")),
        ("stck_clpr", json!("18l100")),
        ("stck_oprc", json!(null)),
        ("acml_vol", json!("7,727,751")),
        ("acml_tr_pbmn", json!("1.3e12")),
        ("acml_vol", json!("99999999999999999999")),
    ];
    for (name, value) in cases {
        let error = period_error(period(vec![with(row("20261221", 1), name, value.clone())])).await;
        assert_eq!(error.kind(), ErrorKind::Decode, "{name} = {value}");
        assert!(error.to_string().contains(name), "{name}: {error}");
        if let Some(text) = value.as_str().filter(|text| !text.is_empty()) {
            assert!(!error.to_string().contains(text), "{name}: {error}");
        }
    }

    // 기간 밖이라 버릴 봉도 읽을 수 있어야 한다.
    let outside = with(row("20271221", 1), "stck_clpr", json!("x"));
    assert_eq!(
        period_error(period(vec![outside])).await.kind(),
        ErrorKind::Decode
    );
}

#[tokio::test]
async fn kis_candle_27_responses_of_another_shape_are_decode_errors() {
    let summary = json!({"stck_shrn_iscd": "005930", "hts_kor_isnm": "삼성전자"});
    let reply = |body: Value| Reply::json(200, &body.to_string());
    let ok = json!({"rt_cd": "0", "msg_cd": "MCA00000", "msg1": "정상처리 되었습니다."});
    let shaped = |output1: Option<Value>, output2: Option<Value>| {
        let mut body = ok.clone();
        if let Some(output1) = output1 {
            body["output1"] = output1;
        }
        if let Some(output2) = output2 {
            body["output2"] = output2;
        }
        reply(body)
    };
    let cases = || {
        [
            shaped(None, Some(json!([]))),
            shaped(Some(json!([summary.clone()])), Some(json!([]))),
            shaped(Some(json!("x")), Some(json!([]))),
            shaped(Some(summary.clone()), None),
            shaped(Some(summary.clone()), Some(json!({}))),
            shaped(Some(summary.clone()), Some(json!("x"))),
            shaped(Some(summary.clone()), Some(json!([[]]))),
            shaped(Some(summary.clone()), Some(json!(["20261221"]))),
        ]
    };

    for (index, reply) in cases().into_iter().enumerate() {
        assert_eq!(
            period_error(reply).await.kind(),
            ErrorKind::Decode,
            "{index}"
        );
    }
    for (index, reply) in cases().into_iter().enumerate() {
        assert_eq!(
            minute_error(reply).await.kind(),
            ErrorKind::Decode,
            "{index}"
        );
    }
}

#[test]
fn kis_candle_28_candles_are_plain_values() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}
    fn assert_key<T: Copy + std::hash::Hash>() {}

    assert_value::<Candle>();
    assert_value::<MinuteCandle>();
    assert_value::<CandlePeriod>();
    assert_key::<CandlePeriod>();
}

// ---- 분봉 ----

#[tokio::test]
async fn kis_candle_30_the_minute_request_asks_from_the_end_of_the_day() {
    let server = FakeServer::start().await;
    let kis = client(&server, [minute(vec![])]).await;

    kis.minute_candles(samsung(), date(2026, 12, 18))
        .await
        .unwrap();

    let requests = queries(&server);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].target,
        format!(
            "{MINUTE}?FID_COND_MRKT_DIV_CODE=J&FID_INPUT_ISCD=005930\
             &FID_INPUT_HOUR_1=235959&FID_INPUT_DATE_1=20261218\
             &FID_PW_DATA_INCU_YN=N&FID_FAKE_TICK_INCU_YN="
        )
    );
    assert_eq!(requests[0].header("tr_id"), Some("FHKST03010230"));
    assert!(requests[0].body.is_empty());
}

#[tokio::test]
async fn kis_candle_31_a_full_response_is_followed_from_the_minute_before() {
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            minute(minutes_back("20261218", 19, 59, 120)),
            minute(minutes_back("20261218", 17, 59, 120)),
            minute(minutes_back("20261218", 15, 30, 21)),
        ],
    )
    .await;

    let candles = kis
        .minute_candles(samsung(), date(2026, 12, 18))
        .await
        .unwrap();

    assert_eq!(candles.len(), 261);
    assert_eq!(
        params(&server, "FID_INPUT_HOUR_1"),
        ["235959", "175900", "155900"]
    );
    assert_eq!(params(&server, "FID_INPUT_DATE_1"), ["20261218"; 3]);
}

#[tokio::test]
async fn kis_candle_31_the_query_ends_at_midnight_or_when_another_day_shows_up() {
    // 가득 찬 응답의 가장 이른 봉이 00:00이면 그 앞은 다른 날이다.
    let server = FakeServer::start().await;
    let kis = client(&server, [minute(minutes_back("20261218", 1, 59, 120))]).await;
    let candles = kis
        .minute_candles(samsung(), date(2026, 12, 18))
        .await
        .unwrap();
    assert_eq!(candles.len(), 120);
    assert_eq!(queries(&server).len(), 1);

    // 가득 찼지만 다른 날의 봉이 섞였으면 그날의 봉은 더 없다.
    let server = FakeServer::start().await;
    let mut mixed = minutes_back("20261218", 9, 59, 60);
    mixed.extend(minutes_back("20261217", 19, 59, 60));
    let kis = client(&server, [minute(mixed)]).await;
    let candles = kis
        .minute_candles(samsung(), date(2026, 12, 18))
        .await
        .unwrap();
    assert_eq!(candles.len(), 60);
    assert_eq!(queries(&server).len(), 1);
}

#[tokio::test]
async fn kis_candle_32_the_measured_response_becomes_minute_candles() {
    let server = FakeServer::start().await;
    let kis = client(&server, [minute(vec![minute_row("20261218", "130000")])]).await;

    let candles = kis
        .minute_candles(samsung(), date(2026, 12, 18))
        .await
        .unwrap();

    assert_eq!(candles.len(), 1);
    let candle = &candles[0];
    // 한국 시각 13:00은 UTC 04:00이다.
    assert_eq!(candle.start.to_string(), "2026-12-18T04:00:00Z");
    assert_eq!(candle.open, Price::from(177_850_u32));
    assert_eq!(candle.high, Price::from(178_000_u32));
    assert_eq!(candle.low, Price::from(177_800_u32));
    assert_eq!(candle.close, Price::from(177_950_u32));
    assert_eq!(candle.volume, Quantity::from(7_019_u32));
}

#[tokio::test]
async fn kis_candle_33_candles_of_another_day_are_dropped() {
    // 2026-12-21 실측: 휴장일(12-19)을 물으면 직전 거래일(12-18)의 봉 120줄을 준다.
    let server = FakeServer::start().await;
    let kis = client(&server, [minute(minutes_back("20261218", 13, 0, 120))]).await;

    let candles = kis
        .minute_candles(samsung(), date(2026, 12, 19))
        .await
        .unwrap();

    assert!(candles.is_empty());
    assert_eq!(queries(&server).len(), 1);
}

#[tokio::test]
async fn kis_candle_34_minute_candles_come_back_oldest_first() {
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            minute(minutes_back("20261218", 11, 0, 120)),
            minute(minutes_back("20261218", 9, 0, 1)),
        ],
    )
    .await;

    let candles = kis
        .minute_candles(samsung(), date(2026, 12, 18))
        .await
        .unwrap();

    assert_eq!(candles.len(), 121);
    assert!(candles.windows(2).all(|pair| pair[0].start < pair[1].start));
    assert_eq!(candles[0].start.to_string(), "2026-12-18T00:00:00Z");
    assert_eq!(candles[120].start.to_string(), "2026-12-18T02:00:00Z");
}

#[tokio::test]
async fn kis_candle_35_minute_candles_out_of_order_are_a_decode_error() {
    for times in [["130000", "130100"], ["130000", "130000"]] {
        let rows = times.map(|time| minute_row("20261218", time)).to_vec();
        let error = minute_error(minute(rows)).await;
        assert_eq!(error.kind(), ErrorKind::Decode, "{times:?}");
    }

    // 다음 요청의 응답이 앞에서 받은 봉을 또 주어도 같다.
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            minute(minutes_back("20261218", 13, 0, 120)),
            minute(minutes_back("20261218", 11, 1, 120)),
        ],
    )
    .await;
    let error = kis
        .minute_candles(samsung(), date(2026, 12, 18))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
}

#[tokio::test]
async fn kis_candle_36_a_minute_response_without_the_name_is_not_found() {
    let error = minute_error(minute_missing()).await;
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(!error.is_retryable());

    // 다른 항목의 모양보다 먼저 본다.
    let garbled = body(&json!({"hts_kor_isnm": ""}), &json!(["x"]));
    assert_eq!(minute_error(garbled).await.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn kis_candle_37_missing_and_malformed_minute_fields_name_the_field() {
    let fields = [
        "stck_bsop_date",
        "stck_cntg_hour",
        "stck_oprc",
        "stck_hgpr",
        "stck_lwpr",
        "stck_prpr",
        "cntg_vol",
    ];
    for name in fields {
        let row = without(minute_row("20261218", "130000"), name);
        let error = minute_error(minute(vec![row])).await;
        assert_eq!(error.kind(), ErrorKind::Decode, "{name}");
        assert!(error.to_string().contains(name), "{name}: {error}");
    }

    let cases = [
        ("stck_bsop_date", json!("20261232")),
        ("stck_cntg_hour", json!("250000")),
        ("stck_cntg_hour", json!("13:00:")),
        ("stck_cntg_hour", json!("1300")),
        ("stck_cntg_hour", json!(130_000)),
        ("stck_prpr", json!("-1")),
        ("cntg_vol", json!("7O19")),
    ];
    for (name, value) in cases {
        let row = with(minute_row("20261218", "130000"), name, value.clone());
        let error = minute_error(minute(vec![row])).await;
        assert_eq!(error.kind(), ErrorKind::Decode, "{name} = {value}");
        assert!(error.to_string().contains(name), "{name}: {error}");
        if let Some(text) = value.as_str() {
            assert!(!error.to_string().contains(text), "{name}: {error}");
        }
    }

    // 다른 날의 봉이라 버릴 줄도 읽을 수 있어야 한다.
    let other_day = with(minute_row("20261217", "130000"), "cntg_vol", json!("x"));
    assert_eq!(
        minute_error(minute(vec![other_day])).await.kind(),
        ErrorKind::Decode
    );
}

#[tokio::test]
async fn kis_candle_38_a_failure_midway_returns_the_error_and_no_candles() {
    let rejected = || {
        Reply::json(
            500,
            r#"{"rt_cd":"1","msg_cd":"EGW00201","msg1":"초당 거래건수를 초과하였습니다."}"#,
        )
    };
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            period(rows(&["20261221", "20261218"])),
            rejected(),
            minute(minutes_back("20261218", 13, 0, 120)),
            rejected(),
        ],
    )
    .await;

    let error = kis
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::RateLimited);

    let error = kis
        .minute_candles(samsung(), date(2026, 12, 18))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::RateLimited);
}
