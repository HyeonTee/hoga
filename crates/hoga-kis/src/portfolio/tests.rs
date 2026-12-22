//! Tests for the balance and positions query. `kis_portfolio_N` in a test name refers to
//! `KIS-PORTFOLIO-N` in the spec.
//!
//! The balance (`output2`) fixtures are a response received from the paper server on 2026-12-20,
//! reduced to its field names and the form of its values. The positions (`output1`) fixtures are
//! made up from the field names in the official example; the form of their values was checked
//! against a response received from the paper server on 2026-12-21. The account numbers and
//! amounts are all made up.

use std::num::NonZeroU32;
use std::time::Duration;

use hoga_core::{LiveReadOnly, LiveTrading, Paper, RateLimiter};
use serde_json::{Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Reply};
use crate::test_log::capture_log;

const NUMBER: &str = "50123456";
const ACCOUNT: &str = "50123456-01";
/// The continuation position. The response pads it to 100 characters.
const BLANK: &str = "                                                                                                    ";

fn account() -> AccountId {
    AccountId::new(ACCOUNT).unwrap()
}

/// The balance summary. A few fields that are not read are kept.
fn summary() -> Value {
    json!({
        "dnca_tot_amt": "10000000",
        "nxdy_excc_amt": "10000000",
        "prvs_rcdl_excc_amt": "9274600",
        "cma_evlu_amt": "0",
        "scts_evlu_amt": "1084800",
        "tot_evlu_amt": "10359400",
        "nass_amt": "10359400",
        "fncg_gld_auto_rdpt_yn": "",
        "pchs_amt_smtl_amt": "1057500",
        "evlu_amt_smtl_amt": "1084800",
        "evlu_pfls_smtl_amt": "27300",
        "asst_icdc_erng_rt": "0.00000000"
    })
}

fn samsung() -> Value {
    json!({
        "pdno": "005930",
        "prdt_name": "삼성전자",
        "trad_dvsn_name": "현금",
        "hldg_qty": "6",
        "ord_psbl_qty": "4",
        "pchs_avg_pric": "176250.0000",
        "pchs_amt": "1057500",
        "prpr": "180800",
        "evlu_amt": "1084800",
        "evlu_pfls_amt": "27300",
        "evlu_pfls_rt": "2.58",
        "evlu_erng_rt": "2.58152174",
        "loan_dt": "",
        "fltt_rt": "3.91000000"
    })
}

fn holding(code: &str, name: &str) -> Value {
    let mut holding = samsung();
    holding["pdno"] = json!(code);
    holding["prdt_name"] = json!(name);
    holding
}

fn body(holdings: &[Value], summaries: &[Value], fk100: &str, nk100: &str) -> Value {
    json!({
        "ctx_area_fk100": fk100,
        "ctx_area_nk100": nk100,
        "output1": holdings,
        "output2": summaries,
        "rt_cd": "0",
        "msg_cd": "20310000",
        "msg1": "모의투자 조회가 완료되었습니다.                                                 "
    })
}

fn reply(body: &Value, tr_cont: &str) -> Reply {
    Reply::json(200, &body.to_string()).with_header("tr_cont", tr_cont)
}

/// A response with no next page.
fn last(holdings: &[Value]) -> Reply {
    reply(&body(holdings, &[summary()], BLANK, BLANK), "E")
}

/// A response with a next page.
fn more(holdings: &[Value], fk100: &str, nk100: &str) -> Reply {
    reply(&body(holdings, &[summary()], fk100, nk100), "M")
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

/// The queries the fake server received. Token issuance requests are left out.
fn queries(server: &FakeServer) -> Vec<crate::http::test_server::Received> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.method == "GET")
        .collect()
}

async fn portfolio_of(replies: impl IntoIterator<Item = Reply>) -> Result<Portfolio> {
    let server = FakeServer::start().await;
    let kis = client(&server, replies).await;
    kis.portfolio(&account()).await
}

async fn decode_error(body: Value) -> Error {
    let error = portfolio_of([reply(&body, "E")]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode, "{error}");
    error
}

fn query_pairs(target: &str) -> Vec<(String, String)> {
    let url = reqwest::Url::parse(&format!("http://localhost{target}")).unwrap();
    url.query_pairs()
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect()
}

// ---- Requests ----

#[test]
fn kis_portfolio_1_every_mode_can_ask_for_a_portfolio() {
    fn check<M: Mode>(kis: &Kis<M>, account: &AccountId) {
        drop(kis.portfolio(account));
    }

    // Compiling is passing. All three modes have the method.
    let _ = check::<Paper>;
    let _ = check::<LiveReadOnly>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kis_portfolio_2_an_account_that_is_not_ten_digits_is_rejected_before_sending() {
    let server = FakeServer::start().await;
    let kis = client(&server, [last(&[])]).await;

    for text in ["50123456", "501234560", "50123456-012", "5012-3456-0123"] {
        let error = kis
            .portfolio(&AccountId::new(text).unwrap())
            .await
            .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::InvalidRequest, "{text}");
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains(NUMBER), "{shown}");
        assert!(shown.contains("product code"), "{shown}");
    }
    assert!(queries(&server).is_empty());
}

#[tokio::test]
async fn kis_portfolio_2_an_account_the_broker_does_not_accept_is_an_invalid_request() {
    let rejected = Reply::json(
        200,
        r#"{"rt_cd":"2","msg_cd":"OPSQ2000","msg1":"ERROR : INPUT INVALID_CHECK_ACNO"}"#,
    );

    let error = portfolio_of([rejected]).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert_eq!(error.broker().unwrap().code(), "OPSQ2000");
}

#[tokio::test]
async fn kis_portfolio_3_the_request_asks_for_the_balance_of_the_account() {
    let server = FakeServer::start().await;
    let kis = client(&server, [last(&[])]).await;

    kis.portfolio(&account()).await.unwrap();

    let requests = queries(&server);
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert!(request.target.starts_with(&format!("{PATH}?")));
    assert_eq!(request.header("tr_id"), Some("VTTC8434R"));
    let expected = [
        ("CANO", NUMBER),
        ("ACNT_PRDT_CD", "01"),
        ("AFHR_FLPR_YN", "N"),
        ("OFL_YN", ""),
        ("INQR_DVSN", "02"),
        ("UNPR_DVSN", "01"),
        ("FUND_STTL_ICLD_YN", "N"),
        ("FNCG_AMT_AUTO_RDPT_YN", "N"),
        ("PRCS_DVSN", "00"),
        ("CTX_AREA_FK100", ""),
        ("CTX_AREA_NK100", ""),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(query_pairs(&request.target), expected);
}

#[test]
fn kis_portfolio_3_the_tr_id_follows_the_environment() {
    assert_eq!(tr_id(Site::Paper), "VTTC8434R");
    assert_eq!(tr_id(Site::Live), "TTTC8434R");
    assert_eq!(
        tr_id(Site::of::<<LiveReadOnly as Mode>::Environment>()),
        "TTTC8434R"
    );
    assert_eq!(
        tr_id(Site::of::<<Paper as Mode>::Environment>()),
        "VTTC8434R"
    );
}

#[tokio::test]
async fn kis_portfolio_4_a_failed_page_is_retried_by_the_configured_policy() {
    let server = FakeServer::start().await;
    let limited = Reply::json(
        500,
        r#"{"rt_cd":"1","msg_cd":"EGW00201","msg1":"초당 거래건수를 초과하였습니다."}"#,
    );
    let retry = RetryPolicy::default()
        .with_max_attempts(NonZeroU32::new(2).unwrap())
        .with_base_delay(Duration::from_millis(1))
        .with_max_delay(Duration::from_millis(1));
    let kis = client_with(&server, retry, [limited, last(&[samsung()])]).await;

    let portfolio = kis.portfolio(&account()).await.unwrap();

    assert_eq!(portfolio.positions.len(), 1);
    assert_eq!(queries(&server).len(), 2);
}

#[tokio::test]
async fn kis_portfolio_5_later_pages_are_asked_for_with_the_position_the_broker_gave() {
    let server = FakeServer::start().await;
    let fk100 = format!("{:<100}", "50123456^01^N^N^02^01^N^N^00^");
    let nk100 = format!("{:<100}", "005930^");
    let kis = client(
        &server,
        [
            more(&[samsung()], &fk100, &nk100),
            last(&[holding("000660", "SK하이닉스")]),
        ],
    )
    .await;

    let portfolio = kis.portfolio(&account()).await.unwrap();

    let codes: Vec<_> = portfolio
        .positions
        .iter()
        .map(|position| position.symbol.code().to_owned())
        .collect();
    assert_eq!(codes, ["005930", "000660"]);
    let requests = queries(&server);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].header("tr_cont"), None);
    assert_eq!(requests[1].header("tr_cont"), Some("N"));
    // The position values are sent back exactly as received, padding included.
    let second = query_pairs(&requests[1].target);
    assert!(second.contains(&("CTX_AREA_FK100".to_owned(), fk100)));
    assert!(second.contains(&("CTX_AREA_NK100".to_owned(), nk100)));
    assert!(second.contains(&("CANO".to_owned(), NUMBER.to_owned())));
}

#[tokio::test]
async fn kis_portfolio_5_other_tr_cont_values_end_the_query() {
    for tr_cont in ["E", "D", "", "X"] {
        let server = FakeServer::start().await;
        let page = reply(&body(&[samsung()], &[summary()], BLANK, BLANK), tr_cont);
        let kis = client(&server, [page, last(&[])]).await;

        kis.portfolio(&account()).await.unwrap();

        assert_eq!(queries(&server).len(), 1, "{tr_cont}");
    }

    // Without the header it is still the last page.
    let server = FakeServer::start().await;
    let page = Reply::json(200, &body(&[], &[summary()], BLANK, BLANK).to_string());
    let kis = client(&server, [page, last(&[])]).await;
    kis.portfolio(&account()).await.unwrap();
    assert_eq!(queries(&server).len(), 1);
}

#[tokio::test]
async fn kis_portfolio_6_pages_that_never_end_are_given_up_on() {
    let server = FakeServer::start().await;
    let pages = (0..MAX_PAGES + 5).map(|page| more(&[samsung()], "fk", &format!("nk{page}")));
    let kis = client(&server, pages).await;

    let error = kis.portfolio(&account()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert_eq!(queries(&server).len(), MAX_PAGES);
}

#[tokio::test]
async fn kis_portfolio_9_a_next_page_at_the_same_position_is_a_decode_error() {
    let server = FakeServer::start().await;
    let pages = (0..5).map(|_| more(&[samsung()], "fk", "nk"));
    let kis = client(&server, pages).await;

    let error = kis.portfolio(&account()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("same position"), "{error}");
    // The second response gives the position the second request was sent with.
    assert_eq!(queries(&server).len(), 2);
}

#[tokio::test]
async fn kis_portfolio_6_a_next_page_without_a_position_is_a_decode_error() {
    let mut page = body(&[samsung()], &[summary()], "fk", "nk");
    page.as_object_mut().unwrap().remove("ctx_area_nk100");
    let server = FakeServer::start().await;
    let kis = client(&server, [reply(&page, "M"), last(&[])]).await;

    let error = kis.portfolio(&account()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("ctx_area_nk100"), "{error}");
    assert_eq!(queries(&server).len(), 1);
}

#[tokio::test]
async fn kis_portfolio_7_the_future_is_send_and_can_be_dropped_midway() {
    fn assert_send<T: Send>(_: &T) {}
    let server = FakeServer::start().await;
    let slow = last(&[samsung()]).after(Duration::from_millis(300));
    let kis = client(&server, [slow, last(&[samsung()])]).await;
    let account = account();
    assert_send(&kis.portfolio(&account));

    let abandoned = tokio::time::timeout(Duration::from_millis(30), kis.portfolio(&account)).await;
    assert!(abandoned.is_err());

    let portfolio = kis.portfolio(&account).await.unwrap();
    assert_eq!(portfolio.positions.len(), 1);
}

#[tokio::test]
async fn kis_portfolio_8_the_account_number_stays_out_of_logs_and_errors() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    let mut broken = summary();
    broken["dnca_tot_amt"] = json!("many");
    let kis = client(
        &server,
        [
            last(&[samsung()]),
            reply(&body(&[], &[broken], BLANK, BLANK), "E"),
            Reply::Close,
        ],
    )
    .await;

    kis.portfolio(&account()).await.unwrap();
    let decode = kis.portfolio(&account()).await.unwrap_err();
    let transport = kis.portfolio(&account()).await.unwrap_err();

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

// ---- Responses ----

#[tokio::test]
async fn kis_portfolio_10_the_balance_is_read_from_the_first_summary() {
    let portfolio = portfolio_of([last(&[])]).await.unwrap();

    let amount = |value: i64| Amount::from(value);
    assert_eq!(portfolio.balance.deposit, amount(10_000_000));
    assert_eq!(portfolio.balance.purchase_amount, amount(1_057_500));
    assert_eq!(portfolio.balance.valuation, amount(1_084_800));
    assert_eq!(portfolio.balance.profit_loss, amount(27_300));
    assert_eq!(portfolio.balance.total_valuation, amount(10_359_400));
    assert_eq!(portfolio.balance.net_assets, amount(10_359_400));
}

#[tokio::test]
async fn kis_portfolio_10_a_loss_is_negative() {
    let mut losing = summary();
    losing["evlu_pfls_smtl_amt"] = json!("-27300");

    let portfolio = portfolio_of([reply(&body(&[], &[losing], BLANK, BLANK), "E")])
        .await
        .unwrap();

    assert_eq!(portfolio.balance.profit_loss, Amount::from(-27_300_i64));
}

#[tokio::test]
async fn kis_portfolio_10_the_summary_comes_from_the_first_page_that_has_one() {
    let mut later = summary();
    later["dnca_tot_amt"] = json!("1");
    let first = reply(&body(&[samsung()], &[], "fk", "nk"), "M");
    let second = reply(&body(&[], &[summary()], "fk", "nk2"), "M");
    let third = reply(&body(&[], &[later], BLANK, BLANK), "E");

    let portfolio = portfolio_of([first, second, third]).await.unwrap();

    assert_eq!(portfolio.balance.deposit, Amount::from(10_000_000_i64));
}

#[tokio::test]
async fn kis_portfolio_10_a_response_without_a_summary_is_a_decode_error() {
    let mut missing = body(&[samsung()], &[], BLANK, BLANK);
    let empty = decode_error(missing.clone()).await;
    missing.as_object_mut().unwrap().remove("output2");
    let absent = decode_error(missing).await;
    let not_object = decode_error(body(&[], &[json!("summary")], BLANK, BLANK)).await;

    for error in [empty, absent, not_object] {
        assert!(error.to_string().contains("output2"), "{error}");
    }
}

#[tokio::test]
async fn kis_portfolio_11_positions_are_read_in_the_order_given() {
    let portfolio = portfolio_of([last(&[holding("000660", "SK하이닉스"), samsung()])])
        .await
        .unwrap();

    assert_eq!(portfolio.positions.len(), 2);
    assert_eq!(portfolio.positions[0].symbol, Symbol::kr("000660").unwrap());
    let position = &portfolio.positions[1];
    assert_eq!(position.symbol, Symbol::kr("005930").unwrap());
    assert_eq!(position.name, "삼성전자");
    assert_eq!(position.quantity, Quantity::from(6_u32));
    assert_eq!(position.orderable_quantity, Quantity::from(4_u32));
    assert_eq!(position.average_price, "176250".parse().unwrap());
    assert_eq!(position.purchase_amount, Amount::from(1_057_500_i64));
    assert_eq!(position.price, Price::from(180_800_u32));
    assert_eq!(position.valuation, Amount::from(1_084_800_i64));
    assert_eq!(position.profit_loss, Amount::from(27_300_i64));
    assert_eq!(position.profit_loss_rate, "2.58".parse().unwrap());
}

#[tokio::test]
async fn kis_portfolio_11_no_holdings_is_an_empty_list() {
    let mut absent = body(&[], &[summary()], BLANK, BLANK);
    absent.as_object_mut().unwrap().remove("output1");

    let empty = portfolio_of([last(&[])]).await.unwrap();
    let missing = portfolio_of([reply(&absent, "E")]).await.unwrap();

    assert!(empty.positions.is_empty());
    assert!(missing.positions.is_empty());
}

#[tokio::test]
async fn kis_portfolio_12_a_field_that_cannot_be_read_fails_the_whole_query() {
    for name in [
        "pdno",
        "prdt_name",
        "hldg_qty",
        "ord_psbl_qty",
        "pchs_avg_pric",
        "pchs_amt",
        "prpr",
        "evlu_amt",
        "evlu_pfls_amt",
        "evlu_pfls_rt",
    ] {
        let mut missing = samsung();
        missing.as_object_mut().unwrap().remove(name);
        let mut wrong_type = samsung();
        wrong_type[name] = json!(12345);
        for broken in [missing, wrong_type] {
            let page = body(
                &[holding("000660", "SK하이닉스"), broken],
                &[summary()],
                BLANK,
                BLANK,
            );
            let error = decode_error(page).await;
            assert!(error.to_string().contains(name), "{name}: {error}");
        }
    }
    for name in [
        "dnca_tot_amt",
        "pchs_amt_smtl_amt",
        "evlu_amt_smtl_amt",
        "evlu_pfls_smtl_amt",
        "tot_evlu_amt",
        "nass_amt",
    ] {
        let mut broken = summary();
        broken.as_object_mut().unwrap().remove(name);
        let error = decode_error(body(&[], &[broken], BLANK, BLANK)).await;
        assert!(error.to_string().contains(name), "{name}: {error}");
    }
}

#[tokio::test]
async fn kis_portfolio_12_errors_name_the_field_but_not_its_value() {
    let mut garbled = samsung();
    garbled["hldg_qty"] = json!("987654321 shares");
    garbled["pdno"] = json!("005930");
    let quantity = decode_error(body(&[garbled], &[summary()], BLANK, BLANK)).await;
    let code = decode_error(body(
        &[holding("삼성전자우", "x")],
        &[summary()],
        BLANK,
        BLANK,
    ))
    .await;
    let negative = {
        let mut holding = samsung();
        holding["prpr"] = json!("-180800");
        decode_error(body(&[holding], &[summary()], BLANK, BLANK)).await
    };

    assert!(quantity.to_string().contains("hldg_qty"));
    assert!(!format!("{quantity} {quantity:?}").contains("987654321"));
    assert!(code.to_string().contains("pdno"));
    assert!(!format!("{code} {code:?}").contains("삼성전자우"));
    assert!(negative.to_string().contains("prpr"));
}

#[tokio::test]
async fn kis_portfolio_13_numbers_keep_every_digit() {
    let mut precise = samsung();
    precise["pchs_avg_pric"] = json!("176250.1234");
    precise["evlu_pfls_rt"] = json!("-0.07");
    precise["pchs_amt"] = json!("900719925474099312");

    let portfolio = portfolio_of([last(&[precise])]).await.unwrap();

    let position = &portfolio.positions[0];
    assert_eq!(position.average_price.to_string(), "176250.1234");
    assert_eq!(position.profit_loss_rate.to_string(), "-0.07");
    // An f64 cannot hold this value.
    assert_eq!(position.purchase_amount.to_string(), "900719925474099312");
}

#[tokio::test]
async fn kis_portfolio_14_positions_with_no_quantity_are_kept() {
    let mut sold = samsung();
    sold["hldg_qty"] = json!("0");
    sold["ord_psbl_qty"] = json!("0");

    let portfolio = portfolio_of([last(&[sold])]).await.unwrap();

    assert_eq!(portfolio.positions.len(), 1);
    assert_eq!(portfolio.positions[0].quantity, Quantity::from(0_u32));
}

#[tokio::test]
async fn kis_portfolio_15_unknown_fields_are_ignored() {
    let mut holding = samsung();
    holding["a_new_field"] = json!({"inner": ["page", 1]});
    let mut summary = summary();
    summary["another_new_field"] = json!(null);
    let mut page = body(&[holding], &[summary], BLANK, BLANK);
    page["output3"] = json!([1, 2, 3]);

    let portfolio = portfolio_of([reply(&page, "E")]).await.unwrap();

    assert_eq!(portfolio.positions.len(), 1);
}

#[tokio::test]
async fn kis_portfolio_16_the_account_is_the_one_asked_for() {
    let portfolio = portfolio_of([last(&[])]).await.unwrap();

    assert_eq!(portfolio.account, account());
    assert_eq!(portfolio.account.expose(), "5012345601");
}

#[tokio::test]
async fn kis_portfolio_17_names_lose_the_padding_around_them() {
    let portfolio = portfolio_of([last(&[holding("005935", "  삼성전자우   ")])])
        .await
        .unwrap();

    assert_eq!(portfolio.positions[0].name, "삼성전자우");
}

// ---- Types ----

#[test]
fn kis_portfolio_20_the_results_are_plain_values() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}

    assert_value::<Portfolio>();
    assert_value::<Balance>();
    assert_value::<Position>();
}

#[tokio::test]
async fn kis_portfolio_21_debug_output_hides_all_but_the_end_of_the_account_number() {
    let portfolio = portfolio_of([last(&[samsung()])]).await.unwrap();

    let shown = format!("{portfolio:?} {portfolio:#?}");

    assert!(shown.contains("****5601"), "{shown}");
    assert!(!shown.contains(NUMBER), "{shown}");
    assert!(!shown.contains("501234"), "{shown}");
}

#[tokio::test]
async fn kis_portfolio_22_what_the_account_holds_is_not_logged() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    let kis = client(&server, [last(&[samsung()])]).await;

    kis.portfolio(&account()).await.unwrap();

    let text = log.text();
    assert!(
        text.contains(PATH),
        "check that the log was captured: {text}"
    );
    for held in ["10000000", "10359400", "삼성전자", "005930", "176250"] {
        assert!(!text.contains(held), "{held}: {text}");
    }
}
