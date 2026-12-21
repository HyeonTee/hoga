//! 주문, 정정, 취소의 테스트. 이름의 `kis_order_N`은 명세의 `KIS-ORDER-N`을 가리킨다.
//!
//! 응답 자료는 2026-12-21에 모의투자에서 받은 응답에서 항목의 이름과 값의 형태만 남긴
//! 것이다. 계좌번호와 주문번호는 지어낸 값이다.

use std::collections::HashSet;
use std::time::Duration;

use hoga_core::{LiveTrading, Paper, RateLimiter};
use serde_json::{Value, json};

use super::*;
use crate::RetryPolicy;
use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Received, Reply};
use crate::test_log::capture_log;

const NUMBER: &str = "50123456";
const ACCOUNT: &str = "50123456-01";
const BRANCH: &str = "00950";
const ODNO: &str = "0000012345";

fn account() -> AccountId {
    AccountId::new(ACCOUNT).unwrap()
}

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn shares(count: u32) -> Quantity {
    Quantity::from(count)
}

fn won(price: u32) -> Price {
    Price::from(price)
}

fn limit_buy() -> Order {
    Order::buy(samsung(), shares(3))
        .limit(won(124_700))
        .unwrap()
}

fn placed() -> OrderRef {
    OrderRef::new(account(), BRANCH, ODNO, Routing::default()).unwrap()
}

fn accepted_as(number: &str, message_code: &str) -> Reply {
    let body = json!({
        "rt_cd": "0",
        "msg_cd": message_code,
        "msg1": "모의투자 매수주문이 완료 되었습니다.",
        "output": {
            "KRX_FWDG_ORD_ORGNO": BRANCH,
            "ODNO": number,
            "ORD_TMD": "091151",
            "SOR_ODNO": ""
        }
    });
    Reply::json(200, &body.to_string())
}

fn accepted() -> Reply {
    accepted_as(ODNO, "40600000")
}

fn rejected(http_status: u16, code: &str, message: &str) -> Reply {
    let body = json!({"rt_cd": "1", "msg_cd": code, "msg1": message});
    Reply::json(http_status, &body.to_string())
}

async fn client(server: &FakeServer, replies: impl IntoIterator<Item = Reply>) -> Kis<Paper> {
    server.script(std::iter::once(issued()).chain(replies));
    paper(server)
        .rate_limiter(RateLimiter::unlimited())
        // 재시도 정책이 있어도 변경 요청에는 쓰이지 않아야 한다.
        .retry(RetryPolicy::default().with_base_delay(Duration::from_millis(1)))
        .token_in_memory()
        .build()
        .await
        .unwrap()
}

/// 가짜 서버가 받은 변경 요청. 토큰 발급 요청은 뺀다.
fn mutations(server: &FakeServer) -> Vec<Received> {
    server
        .requests()
        .into_iter()
        .filter(|request| request.target.starts_with("/uapi/"))
        .collect()
}

fn body_of(request: &Received) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

// ---- 주문 값 ----

#[test]
fn kis_order_1_an_order_has_a_side_and_a_type() {
    let buy = Order::buy(samsung(), shares(3)).limit(won(70_000)).unwrap();
    let sell = Order::sell(samsung(), shares(5)).market().unwrap();

    assert_eq!(buy.symbol(), samsung());
    assert_eq!(buy.side(), Side::Buy);
    assert_eq!(buy.quantity(), shares(3));
    assert_eq!(buy.order_type(), OrderType::Limit(won(70_000)));
    assert_eq!(sell.side(), Side::Sell);
    assert_eq!(sell.order_type(), OrderType::Market);
}

#[test]
fn kis_order_2_the_quantity_must_be_a_positive_whole_number() {
    for quantity in ["0", "0.5", "1.5", "10.01"] {
        let quantity: Quantity = quantity.parse().unwrap();

        let limit = Order::buy(samsung(), quantity).limit(won(70_000));
        let market = Order::sell(samsung(), quantity).market();

        assert_eq!(limit.unwrap_err().kind(), ErrorKind::InvalidRequest);
        assert_eq!(market.unwrap_err().kind(), ErrorKind::InvalidRequest);
    }
    // 정수면 표기에 소수점이 있어도 된다.
    assert!(
        Order::buy(samsung(), "2.0".parse().unwrap())
            .market()
            .is_ok()
    );
}

#[test]
fn kis_order_3_a_limit_price_must_be_above_zero_but_ticks_are_not_checked() {
    let free = Order::buy(samsung(), shares(1)).limit(won(0));
    let off_tick = Order::buy(samsung(), shares(1)).limit("124750.5".parse().unwrap());

    assert_eq!(free.unwrap_err().kind(), ErrorKind::InvalidRequest);
    assert!(off_tick.is_ok());
}

#[test]
fn kis_order_4_orders_go_to_krx_unless_told_otherwise() {
    let order = limit_buy();

    assert_eq!(order.routing(), Routing::Venue(Venue::Krx));
    assert_eq!(
        order.clone().on(Venue::Nxt).routing(),
        Routing::Venue(Venue::Nxt)
    );
    assert_eq!(order.clone().smart().routing(), Routing::Smart);
    assert_eq!(order.smart().on(Venue::Krx).routing(), Routing::default());
}

#[test]
fn kis_order_5_an_order_is_a_plain_value() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}
    assert_value::<Order>();

    assert_eq!(limit_buy(), limit_buy());
    assert_ne!(limit_buy(), limit_buy().smart());
}

#[test]
fn kis_order_6_a_side_is_buy_or_sell() {
    // `_` 가지 없이 컴파일되면 통과다. 값이 늘어나면 이 코드가 깨진다.
    fn name(side: Side) -> &'static str {
        match side {
            Side::Buy => "매수",
            Side::Sell => "매도",
        }
    }
    assert_ne!(name(Side::Buy), name(Side::Sell));
}

// ---- 주문 내기 ----

#[test]
fn kis_order_10_modes_that_may_order_have_the_three_methods() {
    fn check<M: OrdersAllowed>(
        kis: &Kis<M>,
        account: &AccountId,
        order: &Order,
        placed: &OrderRef,
    ) {
        drop(kis.place(account, order));
        drop(kis.amend(placed, Price::from(1_u32)));
        drop(kis.cancel(placed));
    }

    // 컴파일되면 통과다. 조회 전용 모드가 안 되는 것은 문서의 compile_fail 예제가 본다.
    let _ = check::<Paper>;
    let _ = check::<LiveTrading>;
}

#[tokio::test]
async fn kis_order_11_what_cannot_be_sent_fails_before_sending_and_was_not_placed() {
    let server = FakeServer::start().await;
    let kis = client(&server, [accepted()]).await;

    let short = AccountId::new(NUMBER).unwrap();
    let error = kis.place(&short, &limit_buy()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(error.order_definitely_not_placed());
    assert!(!format!("{error} {error:?}").contains(NUMBER));
    assert!(mutations(&server).is_empty());
}

#[tokio::test]
async fn kis_order_12_the_request_carries_the_order() {
    let server = FakeServer::start().await;
    let kis = client(&server, [accepted(), accepted(), accepted()]).await;

    kis.place(&account(), &limit_buy()).await.unwrap();
    let market_sell = Order::sell(samsung(), shares(7)).market().unwrap().smart();
    kis.place(&account(), &market_sell).await.unwrap();
    let nxt = Order::buy(samsung(), shares(1))
        .limit(won(70_000))
        .unwrap()
        .on(Venue::Nxt);
    kis.place(&account(), &nxt).await.unwrap();

    let requests = mutations(&server);
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].target, PLACE_PATH);
    assert_eq!(requests[0].header("tr_id"), Some("VTTC0012U"));
    assert_eq!(
        body_of(&requests[0]),
        json!({
            "CANO": NUMBER,
            "ACNT_PRDT_CD": "01",
            "PDNO": "005930",
            "ORD_DVSN": "00",
            "ORD_QTY": "3",
            "ORD_UNPR": "124700",
            "EXCG_ID_DVSN_CD": "KRX",
            "SLL_TYPE": "",
            "CNDT_PRIC": ""
        })
    );
    assert_eq!(requests[1].header("tr_id"), Some("VTTC0011U"));
    let sell = body_of(&requests[1]);
    assert_eq!(sell["ORD_DVSN"], "01");
    assert_eq!(sell["ORD_QTY"], "7");
    assert_eq!(sell["ORD_UNPR"], "0");
    assert_eq!(sell["EXCG_ID_DVSN_CD"], "SOR");
    assert_eq!(body_of(&requests[2])["EXCG_ID_DVSN_CD"], "NXT");
}

#[test]
fn kis_order_12_the_tr_id_follows_the_environment_and_the_side() {
    assert_eq!(place_tr_id(Site::Paper, Side::Buy), "VTTC0012U");
    assert_eq!(place_tr_id(Site::Paper, Side::Sell), "VTTC0011U");
    assert_eq!(place_tr_id(Site::Live, Side::Buy), "TTTC0012U");
    assert_eq!(place_tr_id(Site::Live, Side::Sell), "TTTC0011U");
    let live = Site::of::<<LiveTrading as hoga_core::Mode>::Environment>();
    assert_eq!(place_tr_id(live, Side::Buy), "TTTC0012U");
}

#[tokio::test]
async fn kis_order_13_an_order_is_sent_once_whatever_happens() {
    let server = FakeServer::start().await;
    let limited = rejected(500, "EGW00201", "초당 거래건수를 초과하였습니다.");
    let expired = rejected(500, "EGW00123", "기간이 만료된 token 입니다.");
    let kis = client(
        &server,
        [limited, Reply::Close, expired, issued(), accepted()],
    )
    .await;

    let limited = kis.place(&account(), &limit_buy()).await.unwrap_err();
    let cut = kis.place(&account(), &limit_buy()).await.unwrap_err();
    let expired = kis.place(&account(), &limit_buy()).await.unwrap_err();

    assert_eq!(limited.kind(), ErrorKind::RateLimited);
    assert!(limited.order_definitely_not_placed());
    assert_eq!(cut.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(!cut.order_definitely_not_placed());
    assert_eq!(expired.kind(), ErrorKind::Auth);
    assert!(expired.order_definitely_not_placed());
    // 세 번 불렀고 세 번 나갔다. 재시도 정책이 있어도 다시 보내지 않는다.
    assert_eq!(mutations(&server).len(), 3);
}

#[tokio::test]
async fn kis_order_14_an_accepted_order_comes_back_as_a_reference() {
    let server = FakeServer::start().await;
    let kis = client(&server, [accepted(), accepted_as("0000012399", "40590000")]).await;

    let bought = kis.place(&account(), &limit_buy()).await.unwrap();
    let sell = Order::sell(samsung(), shares(1)).market().unwrap().smart();
    let sold = kis.place(&account(), &sell).await.unwrap();

    assert_eq!(bought.account(), &account());
    assert_eq!(bought.branch(), BRANCH);
    assert_eq!(bought.number(), ODNO);
    assert_eq!(bought.routing(), Routing::Venue(Venue::Krx));
    assert_eq!(sold.number(), "0000012399");
    assert_eq!(sold.routing(), Routing::Smart);
}

#[tokio::test]
async fn kis_order_15_an_accepted_order_without_readable_numbers_has_an_unknown_outcome() {
    let bodies = [
        json!({"rt_cd": "0", "msg_cd": "40600000"}),
        json!({"rt_cd": "0", "output": []}),
        json!({"rt_cd": "0", "output": {"KRX_FWDG_ORD_ORGNO": BRANCH}}),
        json!({"rt_cd": "0", "output": {"KRX_FWDG_ORD_ORGNO": BRANCH, "ODNO": 12345}}),
        json!({"rt_cd": "0", "output": {"KRX_FWDG_ORD_ORGNO": "", "ODNO": ODNO}}),
        json!({"rt_cd": "0", "output": {"KRX_FWDG_ORD_ORGNO": BRANCH, "ODNO": "주문번호"}}),
    ];
    let server = FakeServer::start().await;
    let replies = bodies
        .iter()
        .map(|body| Reply::json(200, &body.to_string()));
    let kis = client(&server, replies).await;

    for case in 0..bodies.len() {
        let error = kis.place(&account(), &limit_buy()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown, "{case}");
        assert!(!error.order_definitely_not_placed(), "{case}");
    }
}

#[tokio::test]
async fn kis_order_16_a_refusal_is_an_order_rejection_that_keeps_the_brokers_words() {
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            rejected(200, "40250000", "모의투자 주문가능금액이 부족합니다."),
            rejected(500, "IGW00013", "주문 수량을 확인해주세요."),
            rejected(200, "OPSQ2000", "ERROR : INPUT INVALID_CHECK_ACNO"),
        ],
    )
    .await;

    let poor = kis.place(&account(), &limit_buy()).await.unwrap_err();
    let gateway = kis.place(&account(), &limit_buy()).await.unwrap_err();
    let common = kis.place(&account(), &limit_buy()).await.unwrap_err();

    assert_eq!(poor.kind(), ErrorKind::OrderRejected);
    assert_eq!(poor.broker().unwrap().code(), "40250000");
    assert_eq!(
        poor.broker().unwrap().message(),
        "모의투자 주문가능금액이 부족합니다."
    );
    assert!(poor.order_definitely_not_placed());
    assert!(!poor.is_retryable());
    assert_eq!(gateway.kind(), ErrorKind::OrderRejected);
    assert_eq!(gateway.http_status(), Some(500));
    assert!(gateway.order_definitely_not_placed());
    // 공통 분류에 있는 코드는 그 분류를 따른다.
    assert_eq!(common.kind(), ErrorKind::InvalidRequest);
    assert!(common.order_definitely_not_placed());
}

#[tokio::test]
async fn kis_order_18_the_futures_are_send_and_an_unsent_order_can_be_dropped() {
    fn assert_send<T: Send>(_: &T) {}
    let server = FakeServer::start().await;
    let kis = client(&server, [accepted().after(Duration::from_millis(300))]).await;
    let (account, order, placed) = (account(), limit_buy(), placed());
    assert_send(&kis.place(&account, &order));
    assert_send(&kis.amend(&placed, won(1)));
    assert_send(&kis.cancel(&placed));

    // 한 번도 실행하지 않은 future를 버리면 아무것도 나가지 않는다.
    drop(kis.place(&account, &order));
    tokio::time::sleep(Duration::from_millis(50)).await;

    assert!(mutations(&server).is_empty());
}

#[tokio::test]
async fn kis_order_19_an_abandoned_order_that_was_accepted_leaves_its_number_in_the_log() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    let kis = client(&server, [accepted().after(Duration::from_millis(200))]).await;
    let (account, order) = (account(), limit_buy());

    let mut pending = Box::pin(kis.place(&account, &order));
    tokio::select! {
        _ = &mut pending => panic!("응답이 오기 전이다"),
        () = server.wait_until("주문이 도착함", |server| mutations(server).len() == 1) => {}
    }
    drop(pending);

    for _ in 0..400 {
        if log.text().contains("기다리는 쪽이 없는 변경 요청") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let text = log.text();
    assert!(text.contains(&format!("order_number=\"{ODNO}\"")), "{text}");
    assert!(text.contains("outcome=\"success\""), "{text}");
    assert!(!text.contains(NUMBER), "{text}");
}

#[tokio::test]
async fn kis_order_19_orders_that_are_waited_for_are_not_logged() {
    let (log, _guard) = capture_log();
    let server = FakeServer::start().await;
    let kis = client(&server, [accepted(), accepted_as("0000012346", "40620000")]).await;

    let placed = kis.place(&account(), &limit_buy()).await.unwrap();
    kis.amend(&placed, won(124_800)).await.unwrap();

    let text = log.text();
    assert!(text.contains(PLACE_PATH), "기록이 모였는지 확인: {text}");
    for hidden in [ODNO, "0000012346", NUMBER, "124700", "124800", "005930"] {
        assert!(!text.contains(hidden), "{hidden}: {text}");
    }
}

// ---- 주문을 가리키는 값 ----

#[test]
fn kis_order_20_a_reference_holds_what_amend_and_cancel_need() {
    let order = OrderRef::new(account(), BRANCH, ODNO, Routing::Smart).unwrap();

    assert_eq!(order.account(), &account());
    assert_eq!(order.branch(), BRANCH);
    assert_eq!(order.number(), ODNO);
    assert_eq!(order.routing(), Routing::Smart);
}

#[test]
fn kis_order_21_a_reference_is_rebuilt_only_from_well_formed_parts() {
    let cases = [
        (ACCOUNT, "", ODNO),
        (ACCOUNT, BRANCH, ""),
        (ACCOUNT, "0095O", ODNO),
        (ACCOUNT, BRANCH, "12345 "),
        (ACCOUNT, BRANCH, "123456789012345678901"),
        (ACCOUNT, BRANCH, "١٢٣"),
        (NUMBER, BRANCH, ODNO),
    ];
    for (account, branch, number) in cases {
        let account = AccountId::new(account).unwrap();

        let error = OrderRef::new(account, branch, number, Routing::default()).unwrap_err();

        assert_eq!(error.kind(), ErrorKind::InvalidRequest, "{branch} {number}");
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains(NUMBER), "{shown}");
        assert!(number.is_empty() || !shown.contains(number), "{shown}");
    }
}

#[test]
fn kis_order_22_numbers_are_kept_as_given() {
    let padded = placed();
    let bare = OrderRef::new(account(), BRANCH, "12345", Routing::default()).unwrap();
    let elsewhere = OrderRef::new(account(), BRANCH, ODNO, Routing::Smart).unwrap();

    assert_eq!(padded.number(), "0000012345");
    assert_ne!(padded, bare);
    assert_ne!(padded, elsewhere);
    assert_eq!(padded, placed());
}

#[test]
fn kis_order_23_a_reference_is_a_key_whose_debug_output_hides_the_account() {
    let orders: HashSet<_> = [placed(), placed().clone()].into_iter().collect();
    assert_eq!(orders.len(), 1);

    let shown = format!("{:?} {:#?}", placed(), placed());

    assert!(shown.contains("****5601"), "{shown}");
    assert!(!shown.contains(NUMBER), "{shown}");
    assert!(shown.contains(ODNO) && shown.contains(BRANCH), "{shown}");
}

// ---- 정정 ----

#[tokio::test]
async fn kis_order_30_an_amendment_needs_a_price_above_zero() {
    let server = FakeServer::start().await;
    let kis = client(&server, [accepted()]).await;

    let error = kis.amend(&placed(), won(0)).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert!(error.order_definitely_not_placed());
    assert!(mutations(&server).is_empty());
}

#[tokio::test]
async fn kis_order_31_amend_and_cancel_name_the_order_and_ask_for_all_that_remains() {
    let server = FakeServer::start().await;
    let kis = client(&server, [accepted_as("0000012346", "40620000"), accepted()]).await;
    let nxt = OrderRef::new(account(), BRANCH, "0000012399", Venue::Nxt.into()).unwrap();

    kis.amend(&placed(), won(124_800)).await.unwrap();
    kis.cancel(&nxt).await.unwrap();

    let requests = mutations(&server);
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, REVISE_PATH);
        assert_eq!(request.header("tr_id"), Some("VTTC0013U"));
    }
    assert_eq!(
        body_of(&requests[0]),
        json!({
            "CANO": NUMBER,
            "ACNT_PRDT_CD": "01",
            "KRX_FWDG_ORD_ORGNO": BRANCH,
            "ORGN_ODNO": ODNO,
            "ORD_DVSN": "00",
            "RVSE_CNCL_DVSN_CD": "01",
            "ORD_QTY": "0",
            "ORD_UNPR": "124800",
            "QTY_ALL_ORD_YN": "Y",
            "EXCG_ID_DVSN_CD": "KRX"
        })
    );
    assert_eq!(
        body_of(&requests[1]),
        json!({
            "CANO": NUMBER,
            "ACNT_PRDT_CD": "01",
            "KRX_FWDG_ORD_ORGNO": BRANCH,
            "ORGN_ODNO": "0000012399",
            "ORD_DVSN": "00",
            "RVSE_CNCL_DVSN_CD": "02",
            "ORD_QTY": "0",
            "ORD_UNPR": "0",
            "QTY_ALL_ORD_YN": "Y",
            "EXCG_ID_DVSN_CD": "NXT"
        })
    );
    assert_eq!(revise_tr_id(Site::Live), "TTTC0013U");
}

#[tokio::test]
async fn kis_order_32_an_amendment_comes_back_as_a_new_reference() {
    let server = FakeServer::start().await;
    let kis = client(&server, [accepted_as("0000012346", "40620000")]).await;
    let original = OrderRef::new(account(), BRANCH, ODNO, Routing::Smart).unwrap();

    let amended = kis.amend(&original, won(124_800)).await.unwrap();

    assert_eq!(amended.number(), "0000012346");
    assert_eq!(amended.account(), original.account());
    assert_eq!(amended.routing(), Routing::Smart);
    assert_ne!(amended, original);
}

#[tokio::test]
async fn kis_order_34_an_amendment_fails_the_way_an_order_does() {
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            rejected(
                200,
                "40410000",
                "모의투자 정정가격이 원주문가격과 같습니다.",
            ),
            Reply::json(200, r#"{"rt_cd":"0","output":{}}"#),
            Reply::Close,
        ],
    )
    .await;

    let same = kis.amend(&placed(), won(124_700)).await.unwrap_err();
    let unreadable = kis.amend(&placed(), won(124_800)).await.unwrap_err();
    let cut = kis.amend(&placed(), won(124_800)).await.unwrap_err();

    assert_eq!(same.kind(), ErrorKind::OrderRejected);
    assert_eq!(same.broker().unwrap().code(), "40410000");
    assert!(same.order_definitely_not_placed());
    assert_eq!(unreadable.kind(), ErrorKind::OrderOutcomeUnknown);
    assert_eq!(cut.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(!cut.order_definitely_not_placed());
    assert_eq!(mutations(&server).len(), 3);
}

// ---- 취소 ----

#[tokio::test]
async fn kis_order_40_cancel_sends_one_request_for_the_order() {
    let server = FakeServer::start().await;
    let kis = client(&server, [accepted_as("0000012347", "40630000")]).await;

    kis.cancel(&placed()).await.unwrap();

    let requests = mutations(&server);
    assert_eq!(requests.len(), 1);
    assert_eq!(body_of(&requests[0])["ORGN_ODNO"], ODNO);
    assert_eq!(body_of(&requests[0])["RVSE_CNCL_DVSN_CD"], "02");
}

#[tokio::test]
async fn kis_order_41_an_accepted_cancellation_is_just_ok() {
    let server = FakeServer::start().await;
    let kis = client(&server, [accepted_as("0000012347", "40630000")]).await;

    let () = kis.cancel(&placed()).await.unwrap();
}

#[tokio::test]
async fn kis_order_42_cancelling_what_is_already_gone_is_rejected() {
    let server = FakeServer::start().await;
    let gone = rejected(200, "40330000", "모의투자 정정/취소할 수량이 없습니다.");
    let kis = client(&server, [gone]).await;

    let error = kis.cancel(&placed()).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::OrderRejected);
    assert_eq!(error.broker().unwrap().code(), "40330000");
    assert!(error.order_definitely_not_placed());
}

#[tokio::test]
async fn kis_order_43_a_cancellation_is_judged_without_reading_the_answer() {
    let server = FakeServer::start().await;
    let kis = client(
        &server,
        [
            Reply::json(200, r#"{"rt_cd":"0","msg_cd":"40630000"}"#),
            Reply::json(200, r#"{"rt_cd":"0","output":"취소"}"#),
            Reply::Close,
        ],
    )
    .await;

    kis.cancel(&placed()).await.unwrap();
    kis.cancel(&placed()).await.unwrap();
    let cut = kis.cancel(&placed()).await.unwrap_err();

    assert_eq!(cut.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(!cut.order_definitely_not_placed());
    assert_eq!(mutations(&server).len(), 3);
}
