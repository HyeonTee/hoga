//! Tests for buying power. `toss_buying_N` in a name refers to `TOSS-BUYING-N` in the spec.
//! The figures are made up.

use hoga_core::rust_decimal::Decimal;
use hoga_core::{Amount, LiveReadOnly, Price, RateLimiter};

use super::*;
use crate::account::AccountSeq;
use crate::client::tests::{issued, trader, viewer};
use crate::http::test_server::{FakeServer, Reply};
use crate::test_log::capture_log;

const POWER: &str = r#"{"result":{"currency":"KRW","cashBuyingPower":"5000000"}}"#;
const REFUSED: &str =
    r#"{"error":{"requestId":"r","code":"account-not-found","message":"계좌를 찾을 수 없습니다"}}"#;

async fn account(
    replies: impl IntoIterator<Item = Reply>,
) -> (FakeServer, TossAccount<LiveReadOnly>) {
    let server = FakeServer::start().await;
    server.script(std::iter::once(issued()).chain(replies));
    let toss = viewer(&server)
        .rate_limiter(RateLimiter::unlimited())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let account = toss.account(AccountSeq::new(7_654_321).unwrap());
    (server, account)
}

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

#[tokio::test]
async fn toss_buying_1_the_query_works_in_both_modes() {
    fn assert_send<T: Send>(_: &T) {}
    let (_server, viewing) = account([Reply::json(200, POWER)]).await;
    let server = FakeServer::start().await;
    server.script([issued(), Reply::json(200, POWER)]);
    let trading = trader(&server)
        .token_in_memory()
        .build()
        .await
        .unwrap()
        .account(AccountSeq::new(7_654_321).unwrap());

    let future = viewing.buying_power(samsung(), OrderType::Market);
    assert_send(&future);
    future.await.unwrap();
    trading
        .buying_power(samsung(), OrderType::Limit(Price::from(72_000_u32)))
        .await
        .unwrap();
}

#[tokio::test]
async fn toss_buying_2_a_limit_price_of_zero_is_refused_before_sending() {
    let (server, account) = account([]).await;

    let error = account
        .buying_power(samsung(), OrderType::Limit(Price::from(0_u32)))
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn toss_buying_3_the_request_asks_for_won_on_the_account() {
    let (log, _guard) = capture_log();
    let (server, account) = account([Reply::json(200, POWER)]).await;

    account
        .buying_power(samsung(), OrderType::Market)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    let request = requests.last().unwrap();
    assert_eq!(request.method, "GET");
    assert_eq!(request.target, "/api/v1/buying-power?currency=KRW");
    assert_eq!(request.header("x-tossinvest-account"), Some("7654321"));
    let text = log.text();
    assert!(text.contains("group=\"ORDER_INFO\""), "{text}");
}

#[tokio::test]
async fn toss_buying_4_the_amount_is_the_cash_buying_power() {
    let (_server, account) = account([Reply::json(200, POWER)]).await;

    let power = account
        .buying_power(samsung(), OrderType::Limit(Price::from(72_000_u32)))
        .await
        .unwrap();

    assert_eq!(power.amount, Amount::new(Decimal::from(5_000_000)));
    assert_eq!(power.symbol, samsung());
}

#[tokio::test]
async fn toss_buying_5_what_the_broker_does_not_give_is_none() {
    let (_server, account) = account([Reply::json(
        200,
        r#"{"result":{"currency":"KRW","cashBuyingPower":"0","added":"later"}}"#,
    )])
    .await;

    let power = account
        .buying_power(samsung(), OrderType::Limit(Price::from(72_000_u32)))
        .await
        .unwrap();

    assert_eq!(
        power,
        BuyingPower::new(samsung(), Amount::new(Decimal::ZERO))
    );
    assert_eq!(power.cash, None);
    assert_eq!(power.quantity, None);
    assert_eq!(power.unit_price, None);
    assert_eq!(power.margin_amount, None);
    assert_eq!(power.margin_quantity, None);
}

#[tokio::test]
async fn toss_buying_6_a_figure_that_cannot_be_read_is_a_decode_error() {
    let cases = [
        (r#"{"currency":"KRW"}"#, "cashBuyingPower"),
        (
            r#"{"currency":"KRW","cashBuyingPower":5000000}"#,
            "cashBuyingPower",
        ),
        (
            r#"{"currency":"KRW","cashBuyingPower":"-5000000"}"#,
            "cashBuyingPower",
        ),
        (
            r#"{"currency":"KRW","cashBuyingPower":"5000000.5"}"#,
            "cashBuyingPower",
        ),
        (
            r#"{"currency":"KRW","cashBuyingPower":"5e6"}"#,
            "cashBuyingPower",
        ),
        (
            r#"{"currency":"USD","cashBuyingPower":"5000000"}"#,
            "currency",
        ),
        (r#"{"cashBuyingPower":"5000000"}"#, "currency"),
    ];

    for (result, field) in cases {
        let body = format!(r#"{{"result":{result}}}"#);
        let (_server, account) = account([Reply::json(200, &body)]).await;

        let error = account
            .buying_power(samsung(), OrderType::Market)
            .await
            .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{result}");
        let shown = format!("{error} {error:?}");
        assert!(shown.contains(field), "{shown}");
        assert!(!shown.contains("5000000"), "{shown}");
    }
}

#[tokio::test]
async fn toss_buying_7_nothing_of_the_response_is_logged() {
    let (log, _guard) = capture_log();
    let (_server, account) = account([Reply::json(200, POWER)]).await;

    account
        .buying_power(samsung(), OrderType::Market)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let text = log.text();
    assert!(text.contains("toss_http"), "{text}");
    for value in ["5000000", "7654321"] {
        assert!(!text.contains(value), "{value} was logged: {text}");
    }
}

#[tokio::test]
async fn toss_buying_8_a_broker_error_keeps_its_classification() {
    let (_server, account) = account([Reply::json(404, REFUSED)]).await;

    let error = account
        .buying_power(samsung(), OrderType::Market)
        .await
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(error.broker().unwrap().code(), "account-not-found");
}
