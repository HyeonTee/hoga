//! Tests for the portfolio. `kiwoom_portfolio_N` in a test name refers to
//! `KIWOOM-PORTFOLIO-N` in the spec.
//!
//! The fixtures follow responses received from the paper server on 2026-12-23.

use hoga_core::{Balance, LiveReadOnly, LiveTrading, Paper, Portfolio, Position, RateLimiter};
use serde_json::{Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Received, Reply};
use crate::test_log::capture_log;

const NEXT_KEY: &str = "0000000000000000000000000000000000000001";

/// The position in Samsung Electronics, as measured after one share was bought.
fn samsung() -> Value {
    json!({
        "stk_cd": "A005930",
        "stk_nm": "삼성전자",
        "evltv_prft": "-00000000001699",
        "prft_rt": "-00000000.92",
        "pur_pric": "000000000185250",
        "pred_close_pric": "000000178900",
        "rmnd_qty": "000000000000001",
        "trde_able_qty": "000000000000001",
        "cur_prc": "000000185200",
        "pred_buyq": "000000000000000",
        "pred_sellq": "000000000000000",
        "tdy_buyq": "000000000000001",
        "tdy_sellq": "000000000000000",
        "pur_amt": "000000000185250",
        "pur_cmsn": "000000000000640",
        "evlt_amt": "000000000185200",
        "sell_cmsn": "000000000000640",
        "tax": "000000000000369",
        "sum_cmsn": "000000000001280",
        "poss_rt": "000000100.00",
        "crd_tp": "00",
        "crd_tp_nm": "",
        "crd_loan_dt": ""
    })
}

/// A `kt00018` answer with the measured totals and the given positions.
fn holdings_body(rows: &[Value]) -> Value {
    json!({
        "tot_pur_amt": "000000000185250",
        "tot_evlt_amt": "000000000185200",
        "tot_evlt_pl": "-00000000001701",
        "tot_prft_rt": "-00000000.92",
        "prsm_dpst_aset_amt": "000000009998299",
        "tot_loan_amt": "000000000000000",
        "tot_crd_loan_amt": "000000000000000",
        "tot_crd_ls_amt": "000000000000000",
        "acnt_evlt_remn_indv_tot": rows,
        "return_code": 0,
        "return_msg": "모의투자 조회완료"
    })
}

fn holdings(rows: &[Value]) -> Reply {
    reply(&holdings_body(rows))
}

/// The `kt00004` answer, as measured. The names it holds were empty on the paper server.
fn deposit_body() -> Value {
    json!({
        "acnt_nm": "",
        "brch_nm": "",
        "entr": "000010000000",
        "d2_entra": "000009814110",
        "tot_est_amt": "000000185200",
        "aset_evlt_amt": "000009814110",
        "tot_pur_amt": "000000185250",
        "prsm_dpst_aset_amt": "000009998299",
        "tdy_lspft_rt": "0.00",
        "stk_acnt_evlt_prst": [{
            "stk_cd": "A005930",
            "stk_nm": "삼성전자",
            "rmnd_qty": "000000000001",
            "avg_prc": "000000185250",
            "cur_prc": "000000185200",
            "evlt_amt": "000000183551",
            "pl_amt": "-00000001699",
            "pl_rt": "-0.9171"
        }],
        "return_code": 0,
        "return_msg": "모의투자 조회완료"
    })
}

fn deposit() -> Reply {
    reply(&deposit_body())
}

fn reply(body: &Value) -> Reply {
    Reply::json(200, &body.to_string())
}

fn with(mut object: Value, name: &str, value: Value) -> Value {
    object
        .as_object_mut()
        .unwrap()
        .insert(name.to_owned(), value);
    object
}

fn without(mut object: Value, name: &str) -> Value {
    object.as_object_mut().unwrap().remove(name);
    object
}

fn more(reply: Reply, key: &str) -> Reply {
    reply
        .with_header("cont-yn", "Y")
        .with_header("next-key", key)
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

async fn answered(holdings: &Value, deposit: &Value) -> Result<Portfolio> {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [reply(holdings), reply(deposit)]).await;
    kiwoom.portfolio().await
}

/// The portfolio when the one position is the given row.
async fn held(row: Value) -> Result<Portfolio> {
    answered(&holdings_body(&[row]), &deposit_body()).await
}

async fn position(row: Value) -> Position {
    let text = row.to_string();
    let mut portfolio = held(row).await.expect(&text);
    assert_eq!(portfolio.positions.len(), 1);
    portfolio.positions.remove(0)
}

fn assert_names(error: &Error, response: &str, field: &str) {
    assert_eq!(error.kind(), ErrorKind::Decode);
    let message = error.to_string();
    assert!(message.contains(response), "{message}");
    assert!(message.contains(&format!("`{field}`")), "{message}");
}

#[test]
fn kiwoom_portfolio_1_every_mode_can_query() {
    fn check<M: Mode>(kiwoom: &Kiwoom<M>) {
        drop(kiwoom.portfolio());
    }

    // Compiling is passing. All three modes have the method.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kiwoom_portfolio_7_the_future_is_send_and_may_be_dropped() {
    fn assert_send<T: Send>(value: T) -> T {
        value
    }
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [holdings(&[samsung()]), deposit()]).await;

    // Dropped before it is polled: nothing is sent, and the client still works.
    drop(assert_send(kiwoom.portfolio()));

    assert_eq!(kiwoom.portfolio().await.unwrap().positions.len(), 1);
    assert_eq!(requests(&server).len(), 2);
}

#[tokio::test]
async fn kiwoom_portfolio_3_the_balance_and_then_the_deposit_are_asked_for() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [holdings(&[]), deposit()]).await;

    kiwoom.portfolio().await.unwrap();

    let requests = requests(&server);
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/api/dostk/acnt");
        assert_eq!(request.header("cont-yn"), None);
        assert_eq!(request.header("next-key"), None);
    }
    assert_eq!(requests[0].header("api-id"), Some("kt00018"));
    assert_eq!(
        sent(&requests[0]),
        json!({"qry_tp": "1", "dmst_stex_tp": "KRX"})
    );
    assert_eq!(requests[1].header("api-id"), Some("kt00004"));
    assert_eq!(
        sent(&requests[1]),
        json!({"qry_tp": "0", "dmst_stex_tp": "KRX"})
    );
}

#[tokio::test]
async fn kiwoom_portfolio_4_a_request_is_retried_like_any_query() {
    let server = FakeServer::start().await;
    server.script([
        issued(),
        Reply::json(503, "busy"),
        holdings(&[samsung()]),
        Reply::json(503, "busy"),
        deposit(),
    ]);
    let kiwoom = paper(&server)
        .rate_limiter(RateLimiter::unlimited())
        .retry(
            RetryPolicy::default()
                .with_base_delay(std::time::Duration::from_millis(1))
                .with_max_delay(std::time::Duration::from_millis(1)),
        )
        .token_in_memory()
        .build()
        .await
        .unwrap();

    let portfolio = kiwoom.portfolio().await.unwrap();

    assert_eq!(portfolio.positions.len(), 1);
    assert_eq!(requests(&server).len(), 4);
}

#[tokio::test]
async fn kiwoom_portfolio_4_a_failed_request_fails_the_whole_call() {
    let refused = || {
        Reply::json(
            200,
            r#"{"return_msg":"입력 값 오류입니다[1517:국내거래소구분 값이 유효하지 않습니다]","return_code":2}"#,
        )
    };
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [refused()]).await;
    let error = kiwoom.portfolio().await.unwrap_err();
    assert_eq!(error.broker().unwrap().code(), "1517");
    assert_eq!(requests(&server).len(), 1);

    let server = FakeServer::start().await;
    let kiwoom = client(&server, [holdings(&[samsung()]), refused()]).await;
    let error = kiwoom.portfolio().await.unwrap_err();
    assert_eq!(error.broker().unwrap().code(), "1517");
    assert_eq!(requests(&server).len(), 2);
}

#[tokio::test]
async fn kiwoom_portfolio_5_pages_of_the_balance_are_followed() {
    let server = FakeServer::start().await;
    let second = with(samsung(), "stk_cd", json!("A000660"));
    let last = holdings(&[second])
        .with_header("cont-yn", "N")
        .with_header("next-key", "");
    let kiwoom = client(
        &server,
        [more(holdings(&[samsung()]), NEXT_KEY), last, deposit()],
    )
    .await;

    let portfolio = kiwoom.portfolio().await.unwrap();

    let codes: Vec<&str> = portfolio
        .positions
        .iter()
        .map(|position| position.symbol.code())
        .collect();
    assert_eq!(codes, ["005930", "000660"]);
    let requests = requests(&server);
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[1].header("api-id"), Some("kt00018"));
    assert_eq!(sent(&requests[1]), sent(&requests[0]));
    assert_eq!(requests[1].header("cont-yn"), Some("Y"));
    assert_eq!(requests[1].header("next-key"), Some(NEXT_KEY));
    assert_eq!(requests[2].header("api-id"), Some("kt00004"));
    assert_eq!(requests[2].header("cont-yn"), None);
}

#[tokio::test]
async fn kiwoom_portfolio_6_a_balance_that_never_finishes_is_an_error() {
    let server = FakeServer::start().await;
    let endless = (0..120).map(|page| more(holdings(&[samsung()]), &format!("{page:040}")));
    let kiwoom = client(&server, endless).await;

    let error = kiwoom.portfolio().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("100 requests"), "{error}");
    assert_eq!(requests(&server).len(), 100);
}

#[tokio::test]
async fn kiwoom_portfolio_9_a_next_page_that_is_the_same_page_is_an_error() {
    let server = FakeServer::start().await;
    let stuck = (0..5).map(|_| more(holdings(&[samsung()]), NEXT_KEY));
    let kiwoom = client(&server, stuck).await;

    let error = kiwoom.portfolio().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert_eq!(requests(&server).len(), 2);
}

#[tokio::test]
async fn kiwoom_portfolio_10_the_balance_is_read_from_both_answers() {
    let portfolio = held(samsung()).await.unwrap();

    assert_eq!(
        serde_json::to_value(&portfolio.balance).unwrap(),
        json!({
            "deposit": "10000000",
            "purchase_amount": "185250",
            "valuation": "185200",
            "profit_loss": "-1701",
            "total_assets": "9998299",
            "settled_deposit": "9814110",
            "net_assets": null,
        })
    );
}

#[tokio::test]
async fn kiwoom_portfolio_10_the_totals_of_the_first_page_are_used() {
    let server = FakeServer::start().await;
    let later = with(
        holdings_body(&[samsung()]),
        "tot_pur_amt",
        json!("000000000000007"),
    );
    let kiwoom = client(
        &server,
        [
            more(holdings(&[samsung()]), NEXT_KEY),
            reply(&later),
            deposit(),
        ],
    )
    .await;

    let portfolio = kiwoom.portfolio().await.unwrap();

    assert_eq!(portfolio.balance.purchase_amount.to_string(), "185250");
    assert_eq!(portfolio.positions.len(), 2);
}

#[tokio::test]
async fn kiwoom_portfolio_11_the_measured_row_becomes_a_position() {
    let position = position(samsung()).await;

    assert_eq!(
        serde_json::to_value(&position).unwrap(),
        json!({
            "symbol": "KR:005930",
            "name": "삼성전자",
            "quantity": "1",
            "orderable_quantity": "1",
            "average_price": "185250",
            "purchase_amount": "185250",
            "price": "185200",
            "valuation": "185200",
            "profit_loss": "-1699",
            "profit_loss_rate": "-0.92"
        })
    );
}

#[tokio::test]
async fn kiwoom_portfolio_11_an_account_that_holds_nothing_has_no_positions() {
    // As measured before the purchase.
    let nothing = with(
        holdings_body(&[]),
        "return_msg",
        json!("모의투자 해당조회내역이 없습니다."),
    );
    for body in [
        nothing.clone(),
        with(nothing.clone(), "acnt_evlt_remn_indv_tot", Value::Null),
        without(nothing, "acnt_evlt_remn_indv_tot"),
    ] {
        let portfolio = answered(&body, &deposit_body()).await.unwrap();
        assert!(portfolio.positions.is_empty());
    }
}

#[tokio::test]
async fn kiwoom_portfolio_11_a_position_that_is_no_object_is_an_error() {
    let error = held(json!("A005930")).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
}

#[tokio::test]
async fn kiwoom_portfolio_12_a_missing_or_unreadable_field_is_a_decode_error_that_names_it() {
    for field in [
        "tot_pur_amt",
        "tot_evlt_amt",
        "tot_evlt_pl",
        "prsm_dpst_aset_amt",
    ] {
        for body in [
            without(holdings_body(&[]), field),
            with(holdings_body(&[]), field, json!(185_250)),
            with(holdings_body(&[]), field, json!("")),
            with(holdings_body(&[]), field, json!("1x")),
        ] {
            let error = answered(&body, &deposit_body()).await.unwrap_err();
            assert_names(&error, "balance response", field);
        }
    }
    for field in ["entr", "d2_entra"] {
        for body in [
            without(deposit_body(), field),
            with(deposit_body(), field, Value::Null),
            with(deposit_body(), field, json!("--1")),
        ] {
            let error = answered(&holdings_body(&[]), &body).await.unwrap_err();
            assert_names(&error, "account valuation response", field);
        }
    }
    for field in [
        "stk_cd",
        "stk_nm",
        "rmnd_qty",
        "trde_able_qty",
        "pur_pric",
        "pur_amt",
        "cur_prc",
        "evlt_amt",
        "evltv_prft",
        "prft_rt",
    ] {
        for row in [
            without(samsung(), field),
            with(samsung(), field, json!(["secret-value"])),
        ] {
            let error = held(row).await.unwrap_err();
            assert_names(&error, "balance response", field);
            assert!(!error.to_string().contains("secret-value"));
        }
    }
    let error = held(with(samsung(), "rmnd_qty", json!("secret-value")))
        .await
        .unwrap_err();
    assert!(!error.to_string().contains("secret-value"), "{error}");
}

#[tokio::test]
async fn kiwoom_portfolio_14_a_position_of_zero_shares_is_returned() {
    let row = with(samsung(), "rmnd_qty", json!("000000000000000"));

    assert_eq!(position(row).await.quantity.to_string(), "0");
}

#[tokio::test]
async fn kiwoom_portfolio_15_fields_that_are_not_read_may_have_any_shape() {
    let row = with(
        with(samsung(), "crd_tp", json!({"new": [1, 2]})),
        "added",
        json!(3),
    );
    let holdings = with(
        with(holdings_body(&[row]), "tot_prft_rt", json!(false)),
        "added",
        json!([]),
    );
    let deposit = with(
        with(deposit_body(), "stk_acnt_evlt_prst", json!("gone")),
        "acnt_nm",
        json!(7),
    );

    let portfolio = answered(&holdings, &deposit).await.unwrap();

    assert_eq!(portfolio.positions.len(), 1);
}

#[tokio::test]
async fn kiwoom_portfolio_17_a_name_is_trimmed() {
    let row = with(samsung(), "stk_nm", json!("  삼성전자 "));

    assert_eq!(position(row).await.name, "삼성전자");
}

#[tokio::test]
async fn kiwoom_portfolio_20_a_portfolio_can_be_cloned_compared_and_serialized() {
    fn assert_traits<T: Clone + std::fmt::Debug + PartialEq + Eq + serde::Serialize>() {}
    assert_traits::<Portfolio>();
    assert_traits::<Balance>();
    assert_traits::<Position>();

    let portfolio = held(samsung()).await.unwrap();

    assert_eq!(portfolio.clone(), portfolio);
    let value = serde_json::to_value(&portfolio).unwrap();
    assert_eq!(value["balance"]["deposit"], json!("10000000"));
    assert_eq!(value["positions"][0]["symbol"], json!("KR:005930"));
}

#[tokio::test]
async fn kiwoom_portfolio_22_nothing_of_the_answers_is_logged() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    let kiwoom = client(&server, [holdings(&[samsung()]), deposit()]).await;

    kiwoom.portfolio().await.unwrap();

    let log = log.text();
    assert!(log.contains("/api/dostk/acnt"), "{log}");
    for part in ["삼성전자", "185250", "9998299", "10000000", "9814110"] {
        assert!(!log.contains(part), "{log}");
    }
}

#[tokio::test]
async fn kiwoom_portfolio_23_the_prefix_of_a_code_is_dropped() {
    for (sent, code) in [
        ("A005930", "005930"),
        ("Q500001", "500001"),
        ("A0000D0", "0000D0"),
    ] {
        let row = with(samsung(), "stk_cd", json!(sent));
        assert_eq!(position(row).await.symbol.code(), code, "{sent}");
    }
    for sent in [
        "", "A", "005930", "0005930", "A00593", "AA005930", "A00593!", "A00593a",
    ] {
        let error = held(with(samsung(), "stk_cd", json!(sent)))
            .await
            .unwrap_err();
        assert_names(&error, "balance response", "stk_cd");
    }
}

#[tokio::test]
async fn kiwoom_portfolio_24_a_minus_replaces_the_first_zero_of_a_negative_number() {
    let row = with(
        with(samsung(), "evltv_prft", json!("-00000000001699")),
        "prft_rt",
        json!("-00000000.92"),
    );
    let position = position(row).await;
    assert_eq!(position.profit_loss.to_string(), "-1699");
    assert_eq!(position.profit_loss_rate.to_string(), "-0.92");

    let deposit = with(deposit_body(), "d2_entra", json!("-00000185890"));
    let portfolio = answered(&holdings_body(&[]), &deposit).await.unwrap();
    assert_eq!(
        portfolio
            .balance
            .settled_deposit
            .map(|amount| amount.to_string()),
        Some("-185890".to_owned())
    );

    // A field that carries no sign.
    for field in [
        "rmnd_qty",
        "trde_able_qty",
        "pur_pric",
        "pur_amt",
        "cur_prc",
        "evlt_amt",
    ] {
        let row = with(samsung(), field, json!("-00000000000001"));
        assert_names(&held(row).await.unwrap_err(), "balance response", field);
    }
    let holdings = with(holdings_body(&[]), "tot_pur_amt", json!("-00000000185250"));
    let error = answered(&holdings, &deposit_body()).await.unwrap_err();
    assert_names(&error, "balance response", "tot_pur_amt");
}
