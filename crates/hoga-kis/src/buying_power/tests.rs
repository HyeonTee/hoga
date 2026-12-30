//! Tests for the buying power query. `kis_power_N` in a test name refers to `KIS-POWER-N` in
//! the spec.
//!
//! The fixture is a response received from the paper server on 2026-12-22, reduced to its field
//! names and the form of its values. The account number and the amounts are made up.

use std::num::NonZeroU32;
use std::time::Duration;

use hoga_core::{
    AccountId, Amount, BuyingPower, LiveReadOnly, LiveTrading, OrderType, Paper, Quantity,
    RateLimiter,
};
use serde_json::{Value, json};

use super::*;
use crate::Kis;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Reply};
use crate::test_log::capture_log;

const NUMBER: &str = "50123456";
const ACCOUNT: &str = "50123456-01";

fn account() -> AccountId {
    AccountId::new(ACCOUNT).unwrap()
}

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

/// The answer for a market order: the quantities are worked out at the upper price limit.
fn output() -> Value {
    json!({
        "ord_psbl_cash": "9770836",
        "ord_psbl_sbst": "0",
        "ruse_psbl_amt": "83295",
        "fund_rpch_chgs": "0",
        "psbl_qty_calc_unpr": "241000",
        "nrcvb_buy_amt": "9818546",
        "nrcvb_buy_qty": "40",
        "max_buy_amt": "49810775",
        "max_buy_qty": "206",
        "cma_evlu_amt": "0",
        "ovrs_re_use_amt_wcrc": "0",
        "ord_psbl_frcr_amt_wcrc": "0"
    })
}

fn reply(output: &Value) -> Reply {
    let body = json!({"output": output, "rt_cd": "0", "msg_cd": "20310000", "msg1": "ok"});
    Reply::json(200, &body.to_string()).with_header("tr_cont", "E")
}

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

fn queries(server: &FakeServer) -> Vec<crate::http::test_server::Received> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.method == "GET")
        .collect()
}

async fn power_of(reply: Reply) -> Result<BuyingPower> {
    let server = FakeServer::start().await;
    let kis = client(&server, [reply]).await;
    kis.account(account())
        .unwrap()
        .buying_power(samsung(), OrderType::Market)
        .await
}

fn query_pairs(target: &str) -> Vec<(String, String)> {
    let url = reqwest::Url::parse(&format!("http://localhost{target}")).unwrap();
    url.query_pairs()
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect()
}

#[test]
fn kis_power_1_every_mode_can_ask_for_buying_power() {
    fn check<M: Mode>(kis: &Kis<M>, account: &AccountId, symbol: Symbol) {
        drop(
            kis.account(account.clone())
                .unwrap()
                .buying_power(symbol, OrderType::Market),
        );
    }

    // Compiling is passing. All three modes have the method.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kis_power_2_bad_input_is_rejected_before_sending() {
    let server = FakeServer::start().await;
    let kis = client(&server, [reply(&output())]).await;

    let free = OrderType::Limit(Price::from(0_u32));
    let error = kis
        .account(account())
        .unwrap()
        .buying_power(samsung(), free)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidRequest);

    assert!(queries(&server).is_empty());
}

#[tokio::test]
async fn kis_power_3_the_request_names_the_symbol_and_the_order_type() {
    let server = FakeServer::start().await;
    let kis = client(&server, [reply(&output()), reply(&output())]).await;

    kis.account(account())
        .unwrap()
        .buying_power(samsung(), OrderType::Market)
        .await
        .unwrap();
    let limit = OrderType::Limit("181000.00".parse().unwrap());
    kis.account(account())
        .unwrap()
        .buying_power(samsung(), limit)
        .await
        .unwrap();

    let requests = queries(&server);
    assert_eq!(requests.len(), 2);
    for (request, price, division) in [(&requests[0], "0", "01"), (&requests[1], "181000", "00")] {
        assert!(request.target.starts_with(&format!("{PATH}?")));
        assert_eq!(request.header("tr_id"), Some("VTTC8908R"));
        let expected = [
            ("CANO", NUMBER),
            ("ACNT_PRDT_CD", "01"),
            ("PDNO", "005930"),
            ("ORD_UNPR", price),
            ("ORD_DVSN", division),
            ("CMA_EVLU_AMT_ICLD_YN", "N"),
            ("OVRS_ICLD_YN", "N"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()));
        assert_eq!(query_pairs(&request.target), expected);
    }
}

#[test]
fn kis_power_3_the_tr_id_follows_the_environment() {
    assert_eq!(tr_id(Site::Paper), "VTTC8908R");
    assert_eq!(tr_id(Site::Live), "TTTC8908R");
    assert_eq!(
        tr_id(Site::of::<<LiveReadOnly as Mode>::Environment>()),
        "TTTC8908R"
    );
}

#[tokio::test]
async fn kis_power_4_a_failed_query_is_retried_by_the_configured_policy() {
    let server = FakeServer::start().await;
    let limited = Reply::json(
        500,
        r#"{"rt_cd":"1","msg_cd":"EGW00201","msg1":"초당 거래건수를 초과하였습니다."}"#,
    );
    let retry = RetryPolicy::default()
        .with_max_attempts(NonZeroU32::new(2).unwrap())
        .with_base_delay(Duration::from_millis(1))
        .with_max_delay(Duration::from_millis(1));
    let kis = client_with(&server, retry, [limited, reply(&output())]).await;

    kis.account(account())
        .unwrap()
        .buying_power(samsung(), OrderType::Market)
        .await
        .unwrap();

    assert_eq!(queries(&server).len(), 2);
}

#[tokio::test]
async fn kis_power_5_the_response_is_read_field_by_field() {
    let power = power_of(reply(&output())).await.unwrap();

    assert_eq!(
        power,
        BuyingPower::new(samsung(), Amount::from(9_818_546_i64))
            .with_cash(Amount::from(9_770_836_i64))
            .with_quantity(Quantity::from(40_u32))
            .with_unit_price(Price::from(241_000_u32))
            .with_margin_amount(Amount::from(49_810_775_i64))
            .with_margin_quantity(Quantity::from(206_u32))
    );
}

#[tokio::test]
async fn kis_power_5_a_missing_or_unreadable_field_is_a_decode_error_that_names_it() {
    for name in [
        "ord_psbl_cash",
        "psbl_qty_calc_unpr",
        "nrcvb_buy_amt",
        "nrcvb_buy_qty",
        "max_buy_amt",
        "max_buy_qty",
    ] {
        for broken in [None, Some(json!("many")), Some(json!(""))] {
            let mut output = output();
            match broken {
                Some(value) => output[name] = value,
                None => {
                    output.as_object_mut().unwrap().remove(name);
                }
            }

            let error = power_of(reply(&output)).await.unwrap_err();

            assert_eq!(error.kind(), ErrorKind::Decode, "{name}");
            assert!(error.to_string().contains(name), "{error}");
            assert!(!error.to_string().contains("many"), "{error}");
        }
    }

    for body in [json!({"rt_cd": "0"}), json!({"rt_cd": "0", "output": []})] {
        let error = power_of(Reply::json(200, &body.to_string()))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Decode);
    }
}

#[tokio::test]
async fn kis_power_6_an_unknown_symbol_is_not_found() {
    // Measured with the code 000000: a success response with the price and quantities at 0.
    let mut unknown = output();
    for name in ["psbl_qty_calc_unpr", "nrcvb_buy_qty", "max_buy_qty"] {
        unknown[name] = json!("0");
    }

    let error = power_of(reply(&unknown)).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn kis_power_7_the_account_number_stays_out_of_logs_and_errors() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    let mut broken = output();
    broken["ord_psbl_cash"] = json!("many");
    let kis = client(&server, [reply(&output()), reply(&broken), Reply::Close]).await;
    let account = kis.account(account()).unwrap();
    let ask = || account.buying_power(samsung(), OrderType::Market);

    ask().await.unwrap();
    let decode = ask().await.unwrap_err();
    let transport = ask().await.unwrap_err();

    let mut shown = log.text();
    for error in [&decode, &transport] {
        shown.push_str(&format!(" {error} {error:?}"));
        let mut source = std::error::Error::source(error);
        while let Some(cause) = source {
            shown.push_str(&format!(" {cause} {cause:?}"));
            source = cause.source();
        }
    }
    assert!(
        shown.contains(PATH),
        "check that the log was captured: {shown}"
    );
    assert!(!shown.contains(NUMBER), "{shown}");
    assert!(!shown.contains("CANO"), "{shown}");
}

#[tokio::test]
async fn kis_power_8_the_value_is_plain_and_the_future_is_send() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}
    fn assert_send<T: Send>(_: &T) {}
    assert_value::<BuyingPower>();

    let server = FakeServer::start().await;
    let slow = reply(&output()).after(Duration::from_millis(300));
    let kis = client(&server, [slow, reply(&output())]).await;
    let account = kis.account(account()).unwrap();
    let ask = || account.buying_power(samsung(), OrderType::Market);
    assert_send(&ask());

    // A query dropped midway leaves the client usable.
    assert!(
        tokio::time::timeout(Duration::from_millis(30), ask())
            .await
            .is_err()
    );
    ask().await.unwrap();
}
