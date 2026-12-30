//! Tests for the candle queries. `kiwoom_candle_N` in a test name refers to `KIWOOM-CANDLE-N`
//! in the spec.
//!
//! The fixtures follow responses received from the paper server on 2026-12-22.

use hoga_core::jiff::civil::date;
use hoga_core::{Amount, LiveReadOnly, LiveTrading, Paper, Price, Quantity, RateLimiter};
use serde_json::{Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Received, Reply};

const DAILY: &str = "stk_dt_pole_chart_qry";
const WEEKLY: &str = "stk_stk_pole_chart_qry";
const MONTHLY: &str = "stk_mth_pole_chart_qry";
const YEARLY: &str = "stk_yr_pole_chart_qry";
const MINUTES: &str = "stk_min_pole_chart_qry";

const NEXT_KEY: &str = "A0059302024070400010000";

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

/// A row of a period response, as measured: unsigned prices and a few fields that are not
/// read.
fn day(dt: &str, close: u32) -> Value {
    json!({
        "cur_prc": close.to_string(),
        "trde_qty": "13554566",
        "trde_prica": "2444388",
        "dt": dt,
        "open_pric": "183900",
        "high_pric": "185600",
        "low_pric": "178000",
        "pred_pre": "-6700",
        "pred_pre_sig": "5",
        "trde_tern_rt": "+0.23",
        "upd_stkpc_tp": "",
        "upd_rt": ""
    })
}

/// A row of a minute response, as measured: prices carry a direction prefix.
fn minute(cntr_tm: &str, close: u32) -> Value {
    json!({
        "cur_prc": format!("-{close}"),
        "trde_qty": "33460",
        "cntr_tm": cntr_tm,
        "open_pric": "-178300",
        "high_pric": "+178300",
        "low_pric": "178100",
        "acc_trde_qty": "12423238",
        "pred_pre": "-7400",
        "pred_pre_sig": "5",
        "upd_stkpc_tp": "",
        "upd_rt": ""
    })
}

/// The row Kiwoom sends when there is nothing to send: every field an empty string.
fn filler(row: Value) -> Value {
    let mut row = row;
    for value in row.as_object_mut().unwrap().values_mut() {
        *value = json!("");
    }
    row
}

fn body(code: &str, list: &str, rows: &[Value]) -> Value {
    json!({
        "stk_cd": code,
        list: rows,
        "return_code": 0,
        "return_msg": "정상적으로 처리되었습니다"
    })
}

/// The last page of a result.
fn last_page(list: &str, rows: &[Value]) -> Reply {
    Reply::json(200, &body("005930", list, rows).to_string())
        .with_header("cont-yn", "N")
        .with_header("next-key", "")
}

/// A page that offers a next one.
fn page(list: &str, rows: &[Value]) -> Reply {
    Reply::json(200, &body("005930", list, rows).to_string())
        .with_header("cont-yn", "Y")
        .with_header("next-key", NEXT_KEY)
}

/// The quote response that says the symbol exists.
fn listed() -> Reply {
    Reply::json(200, r#"{"stk_cd":"005930","return_code":0}"#)
}

/// The quote response for a symbol that does not exist.
fn unlisted() -> Reply {
    Reply::json(200, r#"{"stk_cd":"","cur_prc":"","return_code":0}"#)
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

/// The requests the fake server received, without the token issuance.
fn requests(server: &FakeServer) -> Vec<Received> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.target != "/oauth2/token")
        .collect()
}

fn sent(request: &Received) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

fn december() -> RangeInclusive<Date> {
    date(2026, 12, 1)..=date(2026, 12, 22)
}

fn dates_of(candles: &[Candle]) -> Vec<Date> {
    candles.iter().map(|candle| candle.date).collect()
}

async fn daily_error(replies: impl IntoIterator<Item = Reply>) -> Error {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, replies).await;
    kiwoom
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap_err()
}

async fn minute_error(replies: impl IntoIterator<Item = Reply>) -> Error {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, replies).await;
    kiwoom
        .minute_candles(samsung(), date(2026, 12, 22))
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

// ---- Common ----

#[test]
fn kiwoom_candle_1_every_mode_can_ask_for_candles() {
    fn assert_send<T: Send>(_: &T) {}
    fn check<M: Mode>(kiwoom: &Kiwoom<M>) {
        let symbol = Symbol::kr("005930").unwrap();
        let day = date(2026, 12, 22);
        assert_send(&kiwoom.candles(symbol, CandlePeriod::Day, day..=day));
        assert_send(&kiwoom.candles_on(symbol, Venue::Nxt, CandlePeriod::Week, day..=day));
        assert_send(&kiwoom.minute_candles(symbol, day));
        assert_send(&kiwoom.minute_candles_on(symbol, Venue::Nxt, day));
    }

    // Compiling is passing. All three modes have the methods, and the futures are `Send`.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kiwoom_candle_2_the_plain_methods_ask_krx() {
    let server = FakeServer::start().await;
    let rows = [day("20261222", 178_900)];
    let minutes = [minute("20261222151900", 178_200)];
    let kiwoom = client(
        &server,
        [
            last_page(DAILY, &rows),
            last_page(DAILY, &rows),
            last_page(MINUTES, &minutes),
            last_page(MINUTES, &minutes),
        ],
    )
    .await;
    let today = date(2026, 12, 22);

    let plain = kiwoom
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();
    let explicit = kiwoom
        .candles_on(samsung(), Venue::Krx, CandlePeriod::Day, december())
        .await
        .unwrap();
    let plain_minutes = kiwoom.minute_candles(samsung(), today).await.unwrap();
    let explicit_minutes = kiwoom
        .minute_candles_on(samsung(), Venue::Krx, today)
        .await
        .unwrap();

    assert_eq!(plain, explicit);
    assert_eq!(plain_minutes, explicit_minutes);
    let requests = requests(&server);
    assert_eq!(requests[0].body, requests[1].body);
    assert_eq!(requests[2].body, requests[3].body);
}

#[tokio::test]
async fn kiwoom_candle_3_each_period_has_its_own_api_and_the_range_end_is_the_base_date() {
    let cases = [
        (CandlePeriod::Day, "ka10081", DAILY),
        (CandlePeriod::Week, "ka10082", WEEKLY),
        (CandlePeriod::Month, "ka10083", MONTHLY),
        (CandlePeriod::Year, "ka10094", YEARLY),
    ];
    let server = FakeServer::start().await;
    let rows = [day("20261201", 178_900)];
    let kiwoom = client(&server, cases.map(|(_, _, list)| last_page(list, &rows))).await;

    for (period, _, _) in cases {
        let candles = kiwoom.candles(samsung(), period, december()).await.unwrap();
        assert_eq!(dates_of(&candles), [date(2026, 12, 1)]);
    }

    let requests = requests(&server);
    for (request, (_, api_id, _)) in requests.iter().zip(cases) {
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/api/dostk/chart");
        assert_eq!(request.header("api-id"), Some(api_id));
        assert_eq!(request.header("cont-yn"), None);
        assert_eq!(
            sent(request),
            json!({"stk_cd": "005930", "base_dt": "20261222", "upd_stkpc_tp": "1"})
        );
    }
}

#[tokio::test]
async fn kiwoom_candle_4_the_code_carries_the_venue_suffix() {
    let server = FakeServer::start().await;
    let reply = |code: &str, list: &str, rows: &[Value]| {
        Reply::json(200, &body(code, list, rows).to_string())
    };
    let kiwoom = client(
        &server,
        [
            reply("005930_NX", DAILY, &[day("20261222", 178_200)]),
            reply("005930_AL", DAILY, &[day("20261222", 178_900)]),
            reply("005930_NX", MINUTES, &[minute("20261222151900", 178_200)]),
        ],
    )
    .await;

    kiwoom
        .candles_on(samsung(), Venue::Nxt, CandlePeriod::Day, december())
        .await
        .unwrap();
    kiwoom
        .candles_on(
            samsung(),
            QuoteSource::Consolidated,
            CandlePeriod::Day,
            december(),
        )
        .await
        .unwrap();
    kiwoom
        .minute_candles_on(samsung(), Venue::Nxt, date(2026, 12, 22))
        .await
        .unwrap();

    let codes: Vec<Value> = requests(&server)
        .iter()
        .map(|request| sent(request)["stk_cd"].clone())
        .collect();
    assert_eq!(codes, ["005930_NX", "005930_AL", "005930_NX"]);
}

#[tokio::test]
async fn kiwoom_candle_5_a_year_outside_1_to_9999_is_refused_without_a_request() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, []).await;
    let ancient = date(-1, 1, 1);
    let today = date(2026, 12, 22);

    let errors = [
        kiwoom
            .candles(samsung(), CandlePeriod::Day, ancient..=today)
            .await
            .unwrap_err(),
        kiwoom
            .candles(samsung(), CandlePeriod::Day, today..=ancient)
            .await
            .unwrap_err(),
        kiwoom.minute_candles(samsung(), ancient).await.unwrap_err(),
    ];

    for error in errors {
        assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    }
    assert!(requests(&server).is_empty());
}

#[tokio::test]
async fn kiwoom_candle_6_a_range_that_ends_before_it_starts_is_empty_without_a_request() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, []).await;

    let candles = kiwoom
        .candles(
            samsung(),
            CandlePeriod::Day,
            date(2026, 12, 22)..=date(2026, 12, 1),
        )
        .await
        .unwrap();

    assert!(candles.is_empty());
    assert!(requests(&server).is_empty());
}

// ---- Paging ----

#[tokio::test]
async fn kiwoom_candle_10_the_next_page_is_asked_for_with_the_key_of_the_response() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [
            page(DAILY, &[day("20261222", 3), day("20261221", 2)]),
            last_page(DAILY, &[day("20261218", 1)]),
        ],
    )
    .await;

    let candles = kiwoom
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();

    assert_eq!(
        dates_of(&candles),
        [date(2026, 12, 18), date(2026, 12, 21), date(2026, 12, 22)]
    );
    let requests = requests(&server);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].header("next-key"), None);
    assert_eq!(requests[1].header("cont-yn"), Some("Y"));
    assert_eq!(requests[1].header("next-key"), Some(NEXT_KEY));
    assert_eq!(requests[0].body, requests[1].body);
}

#[tokio::test]
async fn kiwoom_candle_11_a_candle_older_than_the_range_ends_the_query() {
    let server = FakeServer::start().await;
    // The page offers a next one, but it already reaches past the start of the range.
    let kiwoom = client(
        &server,
        [page(
            DAILY,
            &[day("20261201", 2), day("20261130", 1), day("20261127", 0)],
        )],
    )
    .await;

    let candles = kiwoom
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();

    assert_eq!(dates_of(&candles), [date(2026, 12, 1)]);
    assert_eq!(requests(&server).len(), 1);
}

#[tokio::test]
async fn kiwoom_candle_12_a_result_that_never_ends_is_cut_off_after_200_requests() {
    let server = FakeServer::start().await;
    // Each page holds one candle of the range, older than the last, and offers another page.
    let pages = (0..201_i32).map(|index| {
        let dt = date(2026, 12, 22).checked_sub(hoga_core::jiff::Span::new().days(index));
        let dt = kst::compact(dt.unwrap()).unwrap();
        page(DAILY, &[day(&dt, 1)])
    });
    let kiwoom = client(&server, pages).await;

    let error = kiwoom
        .candles(
            samsung(),
            CandlePeriod::Day,
            date(2020, 1, 1)..=date(2026, 12, 22),
        )
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("200"), "{error}");
    assert_eq!(requests(&server).len(), 200);
}

// ---- Period responses ----

#[tokio::test]
async fn kiwoom_candle_20_the_measured_rows_become_candles() {
    let server = FakeServer::start().await;
    let weekly = json!({
        "cur_prc": "177800", "trde_qty": "89353848", "trde_prica": "15662287310632",
        "dt": "20261214", "open_pric": "179700", "high_pric": "181000", "low_pric": "166700",
        "pred_pre": "-1700", "pred_pre_sig": "5", "trde_tern_rt": "+1.53"
    });
    let kiwoom = client(
        &server,
        [
            last_page(DAILY, &[day("20261222", 178_900)]),
            last_page(WEEKLY, &[weekly]),
        ],
    )
    .await;

    let days = kiwoom
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();
    let weeks = kiwoom
        .candles(samsung(), CandlePeriod::Week, december())
        .await
        .unwrap();

    let day = &days[0];
    assert_eq!(day.date, date(2026, 12, 22));
    assert_eq!(day.open, Price::from(183_900_u32));
    assert_eq!(day.high, Price::from(185_600_u32));
    assert_eq!(day.low, Price::from(178_000_u32));
    assert_eq!(day.close, Price::from(178_900_u32));
    assert_eq!(day.volume, Quantity::from(13_554_566_u32));
    let week = &weeks[0];
    assert_eq!(week.date, date(2026, 12, 14));
    assert_eq!(week.close, Price::from(177_800_u32));
    assert_eq!(week.volume, Quantity::from(89_353_848_u32));
    assert_eq!(week.turnover, Some(Amount::from(15_662_287_310_632_i64)));
}

#[tokio::test]
async fn kiwoom_candle_39_daily_turnover_arrives_in_millions_and_the_rest_in_won() {
    let server = FakeServer::start().await;
    let rows = [day("20261201", 178_900)];
    let kiwoom = client(
        &server,
        [
            last_page(DAILY, &rows),
            last_page(WEEKLY, &rows),
            last_page(MONTHLY, &rows),
            last_page(YEARLY, &rows),
        ],
    )
    .await;
    let mut turnovers = Vec::new();

    for period in [
        CandlePeriod::Day,
        CandlePeriod::Week,
        CandlePeriod::Month,
        CandlePeriod::Year,
    ] {
        let candles = kiwoom.candles(samsung(), period, december()).await.unwrap();
        turnovers.push(candles[0].turnover);
    }

    // The same text, `2444388`.
    assert_eq!(turnovers[0], Some(Amount::from(2_444_388_000_000_i64)));
    for turnover in &turnovers[1..] {
        assert_eq!(*turnover, Some(Amount::from(2_444_388_i64)));
    }
}

#[tokio::test]
async fn kiwoom_candle_21_candles_come_back_oldest_first() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [last_page(
            DAILY,
            &[day("20261222", 3), day("20261221", 2), day("20261218", 1)],
        )],
    )
    .await;

    let candles = kiwoom
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();

    assert_eq!(
        dates_of(&candles),
        [date(2026, 12, 18), date(2026, 12, 21), date(2026, 12, 22)]
    );
}

#[tokio::test]
async fn kiwoom_candle_22_candles_outside_the_range_are_discarded() {
    let server = FakeServer::start().await;
    // A candle newer than the range, which a correct server does not send, and one older.
    let kiwoom = client(
        &server,
        [last_page(
            DAILY,
            &[day("20261223", 4), day("20261222", 3), day("20261130", 1)],
        )],
    )
    .await;

    let candles = kiwoom
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();

    assert_eq!(dates_of(&candles), [date(2026, 12, 22)]);
}

#[tokio::test]
async fn kiwoom_candle_23_rows_that_are_not_newest_first_are_a_decode_error() {
    let within_a_page = [last_page(DAILY, &[day("20261221", 2), day("20261222", 3)])];
    let repeated = [last_page(DAILY, &[day("20261222", 3), day("20261222", 3)])];
    // The second page starts with the last candle of the first.
    let across_pages = [
        page(DAILY, &[day("20261222", 3), day("20261221", 2)]),
        last_page(DAILY, &[day("20261221", 2), day("20261218", 1)]),
    ];
    // Rows outside the range are checked as well.
    let outside = [last_page(DAILY, &[day("20270105", 2), day("20270106", 3)])];

    for (case, error) in [
        daily_error(within_a_page).await,
        daily_error(repeated).await,
        daily_error(across_pages).await,
        daily_error(outside).await,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(error.kind(), ErrorKind::Decode, "{case}");
        assert!(error.to_string().contains("order"), "{error}");
    }
}

#[tokio::test]
async fn kiwoom_candle_24_an_empty_result_for_a_symbol_that_does_not_exist_is_not_found() {
    let server = FakeServer::start().await;
    let nothing = [filler(day("", 0))];
    let no_minutes = [filler(minute("", 0))];
    let kiwoom = client(
        &server,
        [
            last_page(DAILY, &nothing),
            unlisted(),
            last_page(MINUTES, &no_minutes),
            unlisted(),
        ],
    )
    .await;

    let period = kiwoom
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap_err();
    let minutes = kiwoom
        .minute_candles(samsung(), date(2026, 12, 22))
        .await
        .unwrap_err();

    assert_eq!(period.kind(), ErrorKind::NotFound);
    assert_eq!(minutes.kind(), ErrorKind::NotFound);
    let requests = requests(&server);
    let api_ids: Vec<_> = requests
        .iter()
        .map(|request| request.header("api-id").unwrap())
        .collect();
    assert_eq!(api_ids, ["ka10081", "ka10001", "ka10080", "ka10001"]);
    assert_eq!(sent(&requests[1]), json!({"stk_cd": "005930"}));
}

#[tokio::test]
async fn kiwoom_candle_24_an_empty_result_for_a_symbol_that_exists_is_an_empty_list() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [
            last_page(DAILY, &[filler(day("", 0))]),
            listed(),
            // Only candles older than the range.
            last_page(DAILY, &[day("20261130", 1)]),
            listed(),
            last_page(DAILY, &[]),
            listed(),
        ],
    )
    .await;

    for _ in 0..3 {
        let candles = kiwoom
            .candles(samsung(), CandlePeriod::Day, december())
            .await
            .unwrap();
        assert!(candles.is_empty());
    }
    assert_eq!(requests(&server).len(), 6);
}

#[tokio::test]
async fn kiwoom_candle_24_a_result_with_candles_is_not_checked_again() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [last_page(DAILY, &[day("20261222", 3)])]).await;

    kiwoom
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();

    assert_eq!(requests(&server).len(), 1);
}

#[tokio::test]
async fn kiwoom_candle_25_a_response_for_another_code_is_rejected() {
    let rows = [day("20261222", 3)];
    for code in [json!("000660"), json!("005930_NX"), json!(""), json!(null)] {
        let mut body = body("005930", DAILY, &rows);
        body["stk_cd"] = code.clone();

        let error = daily_error([Reply::json(200, &body.to_string())]).await;

        assert_eq!(error.kind(), ErrorKind::Decode, "{code}");
        assert!(!error.to_string().contains("000660"), "{error}");
    }
}

#[tokio::test]
async fn kiwoom_candle_26_each_field_is_required_even_in_a_candle_that_is_discarded() {
    let fields = [
        "dt",
        "open_pric",
        "high_pric",
        "low_pric",
        "cur_prc",
        "trde_qty",
        "trde_prica",
    ];
    for name in fields {
        let in_range = [without(day("20261222", 3), name)];
        // Outside the range, after a good row. The date itself is needed to know that.
        let discarded = [day("20261222", 3), without(day("20261130", 1), name)];

        for rows in [&in_range[..], &discarded[..]] {
            let error = daily_error([last_page(DAILY, rows)]).await;

            assert_eq!(error.kind(), ErrorKind::Decode, "{name}");
            assert!(error.to_string().contains(name), "{name}: {error}");
        }
    }
}

#[tokio::test]
async fn kiwoom_candle_26_malformed_values_are_decode_errors_that_hide_the_value() {
    let cases = [
        ("dt", json!("2026-12-22")),
        ("dt", json!("20261232")),
        ("dt", json!(20_261_222)),
        ("dt", json!("")),
        ("cur_prc", json!("--178900")),
        ("cur_prc", json!("17890O")),
        ("open_pric", json!("")),
        ("high_pric", json!(null)),
        ("trde_qty", json!("-13554566")),
        ("trde_qty", json!("13,554,566")),
        ("trde_prica", json!("+2444388")),
        ("trde_prica", json!("2444388.5")),
        ("trde_prica", json!("99999999999999999999999999")),
    ];
    for (name, value) in &cases {
        let rows = [with(day("20261222", 3), name, value.clone())];

        let error = daily_error([last_page(DAILY, &rows)]).await;

        assert_eq!(error.kind(), ErrorKind::Decode, "{name} = {value}");
        let message = format!("{error} {error:?}");
        assert!(message.contains(name), "{message}");
        if let Some(text) = value.as_str().filter(|text| text.len() > 3) {
            assert!(!message.contains(text), "{message}");
        }
    }
}

#[tokio::test]
async fn kiwoom_candle_27_a_missing_list_or_a_row_that_is_not_an_object_is_a_decode_error() {
    let bodies = [
        json!({"stk_cd": "005930", "return_code": 0}),
        // The list of another period.
        json!({"stk_cd": "005930", WEEKLY: [day("20261222", 3)], "return_code": 0}),
        json!({"stk_cd": "005930", DAILY: null, "return_code": 0}),
        json!({"stk_cd": "005930", DAILY: "none", "return_code": 0}),
        json!({"stk_cd": "005930", DAILY: {"dt": "20261222"}, "return_code": 0}),
        json!({"stk_cd": "005930", DAILY: [day("20261222", 3), "20261221"], "return_code": 0}),
        json!({"stk_cd": "005930", DAILY: [[day("20261222", 3)]], "return_code": 0}),
    ];
    for body in &bodies {
        let error = daily_error([Reply::json(200, &body.to_string())]).await;

        assert_eq!(error.kind(), ErrorKind::Decode, "{body}");
    }

    let minutes = [
        json!({"stk_cd": "005930", "return_code": 0}),
        json!({"stk_cd": "005930", MINUTES: [7], "return_code": 0}),
    ];
    for body in &minutes {
        let error = minute_error([Reply::json(200, &body.to_string())]).await;

        assert_eq!(error.kind(), ErrorKind::Decode, "{body}");
    }
}

#[test]
fn kiwoom_candle_28_candles_are_plain_values() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}
    fn assert_key<T: Copy + std::hash::Hash>() {}

    assert_value::<Candle>();
    assert_value::<MinuteCandle>();
    assert_value::<CandlePeriod>();
    assert_key::<CandlePeriod>();
}

#[tokio::test]
async fn kiwoom_candle_29_only_a_row_of_empty_strings_is_skipped() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [last_page(
            DAILY,
            &[day("20261222", 3), filler(day("", 0)), day("20261221", 2)],
        )],
    )
    .await;

    let candles = kiwoom
        .candles(samsung(), CandlePeriod::Day, december())
        .await
        .unwrap();
    assert_eq!(candles.len(), 2);

    // A row with an empty date and other values is not a filler.
    let half_empty = [with(day("20261222", 3), "dt", json!(""))];
    let error = daily_error([last_page(DAILY, &half_empty)]).await;
    assert_eq!(error.kind(), ErrorKind::Decode);
}

// ---- Minute candles ----

#[tokio::test]
async fn kiwoom_candle_30_the_minute_request_asks_for_one_minute_candles_up_to_that_day() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [last_page(MINUTES, &[minute("20261222151900", 178_200)])],
    )
    .await;

    kiwoom
        .minute_candles(samsung(), date(2026, 12, 22))
        .await
        .unwrap();

    let requests = requests(&server);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].target, "/api/dostk/chart");
    assert_eq!(requests[0].header("api-id"), Some("ka10080"));
    assert_eq!(
        sent(&requests[0]),
        json!({
            "stk_cd": "005930",
            "tic_scope": "1",
            "upd_stkpc_tp": "1",
            "base_dt": "20261222"
        })
    );
}

#[tokio::test]
async fn kiwoom_candle_31_paging_goes_on_until_a_candle_of_an_earlier_day_arrives() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [
            // A full page of the requested day.
            page(
                MINUTES,
                &[minute("20261222090200", 3), minute("20261222090100", 2)],
            ),
            // The rest of the day, then the day before. It offers a next page too.
            page(
                MINUTES,
                &[minute("20261222090000", 1), minute("20261221195900", 9)],
            ),
        ],
    )
    .await;

    let candles = kiwoom
        .minute_candles(samsung(), date(2026, 12, 22))
        .await
        .unwrap();

    assert_eq!(candles.len(), 3);
    let requests = requests(&server);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].header("next-key"), Some(NEXT_KEY));
}

#[tokio::test]
async fn kiwoom_candle_32_the_measured_rows_become_minute_candles() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [last_page(MINUTES, &[minute("20261222151900", 178_200)])],
    )
    .await;

    let candles = kiwoom
        .minute_candles(samsung(), date(2026, 12, 22))
        .await
        .unwrap();

    let candle = &candles[0];
    // 15:19 in Korean time.
    assert_eq!(candle.start.to_string(), "2026-12-22T06:19:00Z");
    // The direction prefix is dropped.
    assert_eq!(candle.open, Price::from(178_300_u32));
    assert_eq!(candle.high, Price::from(178_300_u32));
    assert_eq!(candle.low, Price::from(178_100_u32));
    assert_eq!(candle.close, Price::from(178_200_u32));
    assert_eq!(candle.volume, Quantity::from(33_460_u32));
}

#[tokio::test]
async fn kiwoom_candle_33_candles_of_other_days_are_discarded() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [
            last_page(
                MINUTES,
                &[
                    minute("20261222090100", 2),
                    minute("20261222090000", 1),
                    minute("20261221195900", 9),
                ],
            ),
            // Asked for a Saturday: the server answers with the day before.
            last_page(MINUTES, &[minute("20261218195900", 9)]),
            listed(),
        ],
    )
    .await;

    let tuesday = kiwoom
        .minute_candles(samsung(), date(2026, 12, 22))
        .await
        .unwrap();
    let saturday = kiwoom
        .minute_candles(samsung(), date(2026, 12, 19))
        .await
        .unwrap();

    assert_eq!(tuesday.len(), 2);
    assert!(saturday.is_empty());
}

#[tokio::test]
async fn kiwoom_candle_34_minute_candles_come_back_oldest_first() {
    let server = FakeServer::start().await;
    let kiwoom = client(
        &server,
        [last_page(
            MINUTES,
            &[
                minute("20261222153000", 3),
                minute("20261222151900", 2),
                minute("20261222090000", 1),
            ],
        )],
    )
    .await;

    let candles = kiwoom
        .minute_candles(samsung(), date(2026, 12, 22))
        .await
        .unwrap();

    let starts: Vec<_> = candles
        .iter()
        .map(|candle| candle.start.to_string())
        .collect();
    assert_eq!(
        starts,
        [
            "2026-12-22T00:00:00Z",
            "2026-12-22T06:19:00Z",
            "2026-12-22T06:30:00Z"
        ]
    );
}

#[tokio::test]
async fn kiwoom_candle_35_minute_rows_that_are_not_newest_first_are_a_decode_error() {
    let swapped = [last_page(
        MINUTES,
        &[minute("20261222090000", 1), minute("20261222090100", 2)],
    )];
    let across_pages = [
        page(MINUTES, &[minute("20261222090100", 2)]),
        last_page(MINUTES, &[minute("20261222090100", 2)]),
    ];

    for error in [
        minute_error(swapped).await,
        minute_error(across_pages).await,
    ] {
        assert_eq!(error.kind(), ErrorKind::Decode);
        assert!(error.to_string().contains("order"), "{error}");
    }
}

#[tokio::test]
async fn kiwoom_candle_37_minute_fields_are_required_and_checked() {
    let fields = [
        "cntr_tm",
        "open_pric",
        "high_pric",
        "low_pric",
        "cur_prc",
        "trde_qty",
    ];
    for name in fields {
        let rows = [without(minute("20261222151900", 1), name)];

        let error = minute_error([last_page(MINUTES, &rows)]).await;

        assert_eq!(error.kind(), ErrorKind::Decode, "{name}");
        assert!(error.to_string().contains(name), "{name}: {error}");
    }

    let cases = [
        ("cntr_tm", json!("20261222")),
        ("cntr_tm", json!("20261222246000")),
        ("cntr_tm", json!("2026122215190")),
        ("cur_prc", json!("+-178200")),
        ("trde_qty", json!("-33460")),
    ];
    for (name, value) in &cases {
        // A candle of another day is checked as well.
        let rows = [
            minute("20261222151900", 1),
            with(minute("20261221151900", 1), name, value.clone()),
        ];

        let error = minute_error([last_page(MINUTES, &rows)]).await;

        assert_eq!(error.kind(), ErrorKind::Decode, "{name} = {value}");
        assert!(error.to_string().contains(name), "{error}");
    }
}

#[tokio::test]
async fn kiwoom_candle_38_a_failure_partway_returns_the_error_and_no_candles() {
    let limited = || {
        Reply::json(
            429,
            r#"{"return_msg":"허용된 요청 개수를 초과하였습니다[1700:허용된 API 요청 개수를 초과하였습니다. 유량=1, API ID=ka10081]","return_code":5}"#,
        )
    };

    let period = daily_error([page(DAILY, &[day("20261222", 3)]), limited()]).await;
    let minutes = minute_error([page(MINUTES, &[minute("20261222151900", 1)]), limited()]).await;
    // The check that the symbol exists can fail too.
    let check = daily_error([last_page(DAILY, &[]), limited()]).await;

    for error in [period, minutes, check] {
        assert_eq!(error.kind(), ErrorKind::RateLimited);
        assert_eq!(error.broker().unwrap().code(), "1700");
    }
}
