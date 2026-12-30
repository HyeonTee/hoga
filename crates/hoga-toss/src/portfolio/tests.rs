//! Tests for the portfolio. `toss_portfolio_N` in a name refers to `TOSS-PORTFOLIO-N` in the
//! spec. The figures are made up.

use hoga_core::rust_decimal::Decimal;
use hoga_core::{Amount, ErrorKind, LiveReadOnly, Percent, Price, RateLimiter};

use super::*;
use crate::account::AccountSeq;
use crate::client::tests::{issued, trader, viewer};
use crate::http::test_server::{FakeServer, Reply};
use crate::test_log::capture_log;

const SEQ: i64 = 7_654_321;

const NOT_FOUND: &str =
    r#"{"error":{"requestId":"r","code":"account-not-found","message":"계좌를 찾을 수 없습니다"}}"#;

type Edit = fn(&mut serde_json::Value);

fn money(krw: &str) -> serde_json::Value {
    serde_json::json!({"krw": krw, "usd": null})
}

/// A position in the documented shape.
fn item(code: &str, country: &str) -> serde_json::Value {
    serde_json::json!({
        "symbol": code,
        "name": " 삼성전자 ",
        "marketCountry": country,
        "currency": if country == "KR" { "KRW" } else { "USD" },
        "quantity": "100",
        "lastPrice": "72000",
        "averagePurchasePrice": "65000.5",
        "marketValue": {"purchaseAmount": "6500050", "amount": "7200000", "amountAfterCost": "7050000"},
        "profitLoss": {"amount": "699950", "amountAfterCost": "550000", "rate": "0.1077", "rateAfterCost": "0.0846"},
        "dailyProfitLoss": {"amount": "-100000", "rate": "-0.0141"},
        "cost": {"commission": "14400", "tax": null}
    })
}

/// A response in the documented shape holding `items`.
fn holdings(items: Vec<serde_json::Value>) -> serde_json::Value {
    serde_json::json!({"result": {
        "totalPurchaseAmount": money("6500050"),
        "marketValue": {"amount": money("7200000"), "amountAfterCost": money("7050000")},
        "profitLoss": {
            "amount": money("699950"), "amountAfterCost": money("550000"),
            "rate": "0.1516", "rateAfterCost": "0.1406"
        },
        "dailyProfitLoss": {"amount": money("-100000"), "rate": "-0.0185"},
        "items": items
    }})
}

fn reply(body: &serde_json::Value) -> Reply {
    Reply::json(200, &body.to_string())
}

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
    let account = toss.account(AccountSeq::new(SEQ).unwrap());
    (server, account)
}

async fn read(body: &serde_json::Value) -> Result<Portfolio> {
    let (_server, account) = account([reply(body)]).await;
    account.portfolio().await
}

fn amount(won: i64) -> Amount {
    Amount::new(Decimal::from(won))
}

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

#[tokio::test]
async fn toss_portfolio_1_both_queries_work_in_both_modes() {
    fn assert_send<T: Send>(_: &T) {}
    let (_server, viewing) = account([
        reply(&holdings(vec![])),
        Reply::json(200, r#"{"result":{"sellableQuantity":"3"}}"#),
    ])
    .await;
    let server = FakeServer::start().await;
    server.script([issued(), reply(&holdings(vec![]))]);
    let trading = trader(&server)
        .token_in_memory()
        .build()
        .await
        .unwrap()
        .account(AccountSeq::new(SEQ).unwrap());

    let portfolio = viewing.portfolio();
    let sellable = viewing.sellable_quantity(samsung());
    assert_send(&portfolio);
    assert_send(&sellable);
    portfolio.await.unwrap();
    assert_eq!(sellable.await.unwrap(), Quantity::from(3_u32));
    trading.portfolio().await.unwrap();
}

#[tokio::test]
async fn toss_portfolio_2_the_holdings_are_asked_once_on_the_account() {
    let (log, _guard) = capture_log();
    let (server, account) = account([reply(&holdings(vec![]))]).await;

    account.portfolio().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    let request = requests.last().unwrap();
    assert_eq!(request.method, "GET");
    assert_eq!(request.target, "/api/v1/holdings");
    assert_eq!(request.header("x-tossinvest-account"), Some("7654321"));
    let text = log.text();
    assert!(text.contains("group=\"ASSET\""), "{text}");
}

#[tokio::test]
async fn toss_portfolio_3_korean_positions_are_returned_in_the_order_received() {
    let portfolio = read(&holdings(vec![
        item("005930", "KR"),
        item("AAPL", "US"),
        item("000660", "KR"),
    ]))
    .await
    .unwrap();

    let codes: Vec<_> = portfolio
        .positions
        .iter()
        .map(|position| position.symbol.code())
        .collect();
    assert_eq!(codes, ["005930", "000660"]);
    assert_eq!(
        portfolio.positions.first().unwrap(),
        &Position::new(
            samsung(),
            "삼성전자".to_owned(),
            Quantity::from(100_u32),
            Price::new("65000.5".parse().unwrap()).unwrap(),
            amount(6_500_050),
            Price::from(72_000_u32),
            amount(7_200_000),
            amount(699_950),
            Percent::new("10.77".parse().unwrap()),
        )
    );
    assert_eq!(
        portfolio.positions.first().unwrap().orderable_quantity,
        None
    );
}

#[tokio::test]
async fn toss_portfolio_4_the_balance_is_the_totals_in_won() {
    let mut body = holdings(vec![item("AAPL", "US")]);
    body["result"]["totalPurchaseAmount"]["usd"] = "1500.25".into();

    let portfolio = read(&body).await.unwrap();

    assert_eq!(
        portfolio.balance,
        Balance::new(amount(6_500_050), amount(7_200_000), amount(699_950))
    );
    let balance = portfolio.balance;
    assert_eq!(balance.deposit, None);
    assert_eq!(balance.total_assets, None);
    assert_eq!(balance.settled_deposit, None);
    assert_eq!(balance.net_assets, None);
}

#[tokio::test]
async fn toss_portfolio_5_profit_and_loss_are_before_selling_costs() {
    let mut body = holdings(vec![item("005930", "KR")]);
    body["result"]["profitLoss"]["amount"] = money("-300");
    body["result"]["items"][0]["profitLoss"]["amount"] = "-200".into();

    let portfolio = read(&body).await.unwrap();

    assert_eq!(portfolio.balance.profit_loss, amount(-300));
    assert_eq!(
        portfolio.positions.first().unwrap().profit_loss,
        amount(-200)
    );
}

#[tokio::test]
async fn toss_portfolio_6_a_rate_is_a_ratio_turned_into_a_percentage() {
    for (ratio, percent) in [
        ("0.1077", "10.77"),
        ("-0.0846", "-8.46"),
        ("0", "0"),
        ("1.5", "150"),
        ("0.00001", "0.001"),
    ] {
        let mut body = holdings(vec![item("005930", "KR")]);
        body["result"]["items"][0]["profitLoss"]["rate"] = ratio.into();

        let portfolio = read(&body).await.unwrap();

        assert_eq!(
            portfolio.positions.first().unwrap().profit_loss_rate,
            Percent::new(percent.parse().unwrap()),
            "{ratio}"
        );
    }
}

#[tokio::test]
async fn toss_portfolio_7_a_field_that_cannot_be_read_is_a_decode_error() {
    let cases: [(Edit, &str); 14] = [
        (
            |v| v["result"]["totalPurchaseAmount"]["krw"] = 6_500_050.into(),
            "totalPurchaseAmount.krw",
        ),
        (
            |v| v["result"]["marketValue"] = serde_json::Value::Null,
            "marketValue.amount.krw",
        ),
        (
            |v| v["result"]["profitLoss"]["amount"]["krw"] = "1e3".into(),
            "profitLoss.amount.krw",
        ),
        (
            |v| v["result"]["items"][0]["symbol"] = "not a code".into(),
            "symbol",
        ),
        (
            |v| v["result"]["items"][0]["name"] = serde_json::Value::Null,
            "name",
        ),
        (
            |v| v["result"]["items"][0]["marketCountry"] = 1.into(),
            "marketCountry",
        ),
        (
            |v| v["result"]["items"][0]["currency"] = "USD".into(),
            "currency",
        ),
        (
            |v| v["result"]["items"][0]["quantity"] = 100.into(),
            "quantity",
        ),
        (
            |v| v["result"]["items"][0]["averagePurchasePrice"] = "-1".into(),
            "averagePurchasePrice",
        ),
        (
            |v| v["result"]["items"][0]["lastPrice"] = "".into(),
            "lastPrice",
        ),
        (
            |v| v["result"]["items"][0]["marketValue"]["purchaseAmount"] = serde_json::Value::Null,
            "marketValue.purchaseAmount",
        ),
        (
            |v| v["result"]["items"][0]["marketValue"]["amount"] = 7_200_000.into(),
            "marketValue.amount",
        ),
        (
            |v| v["result"]["items"][0]["profitLoss"]["amount"] = "+1".into(),
            "profitLoss.amount",
        ),
        (
            |v| v["result"]["items"][0]["profitLoss"]["rate"] = 0.1077.into(),
            "profitLoss.rate",
        ),
    ];

    for (edit, field) in cases {
        // The broken position comes after a good one: nothing is returned in part.
        let mut body = holdings(vec![item("005930", "KR"), item("000660", "KR")]);
        let items = body["result"]["items"].as_array_mut().unwrap();
        items.swap(0, 1);
        edit(&mut body);

        let error = read(&body).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{field}");
        let shown = format!("{error} {error:?}");
        assert!(shown.contains(field), "{field} is not named: {shown}");
        for value in ["7200000", "6500050", "삼성전자", "000660", "not a code"] {
            assert!(!shown.contains(value), "{value} was exposed: {shown}");
        }
    }

    let body = serde_json::json!({"result": {"totalPurchaseAmount": money("0")}});
    assert_eq!(read(&body).await.unwrap_err().kind(), ErrorKind::Decode);
}

#[tokio::test]
async fn toss_portfolio_8_numbers_are_decimal_and_a_quantity_is_whole() {
    let mut body = holdings(vec![item("005930", "KR")]);
    body["result"]["items"][0]["averagePurchasePrice"] = "65000.123456789".into();
    body["result"]["items"][0]["marketValue"]["amount"] = "90071992547409931.5".into();
    let portfolio = read(&body).await.unwrap();
    let position = portfolio.positions.first().unwrap();
    assert_eq!(position.average_price.to_string(), "65000.123456789");
    assert_eq!(position.valuation.to_string(), "90071992547409931.5");

    let mut body = holdings(vec![item("005930", "KR")]);
    body["result"]["items"][0]["quantity"] = "0.5".into();
    let error = read(&body).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Decode);
    assert!(error.to_string().contains("quantity"), "{error}");
}

#[tokio::test]
async fn toss_portfolio_9_an_account_without_positions_has_totals_of_zero() {
    let body = serde_json::json!({"result": {
        "totalPurchaseAmount": money("0"),
        "marketValue": {"amount": money("0"), "amountAfterCost": money("0")},
        "profitLoss": {"amount": money("0"), "amountAfterCost": money("0"), "rate": "0", "rateAfterCost": "0"},
        "dailyProfitLoss": {"amount": money("0"), "rate": "0"},
        "items": []
    }});

    let portfolio = read(&body).await.unwrap();

    assert!(portfolio.positions.is_empty());
    assert_eq!(
        portfolio.balance,
        Balance::new(amount(0), amount(0), amount(0))
    );
}

#[tokio::test]
async fn toss_portfolio_10_other_fields_and_other_countries_are_ignored() {
    let mut odd = item("005930", "KR");
    odd["dailyProfitLoss"] = "gone".into();
    odd["cost"] = serde_json::Value::Null;
    odd["marketValue"]["amountAfterCost"] = 1.into();
    odd["profitLoss"]["rateAfterCost"] = serde_json::Value::Null;
    odd["added"] = "later".into();
    // A position of a country hoga does not know is not read at all.
    let unknown = serde_json::json!({"marketCountry": "JP", "symbol": 7});
    let mut body = holdings(vec![unknown, odd]);
    body["result"]["dailyProfitLoss"] = serde_json::Value::Null;
    body["result"]["profitLoss"]["rate"] = "not a number".into();
    body["result"]["added"] = "later".into();

    let portfolio = read(&body).await.unwrap();

    assert_eq!(portfolio.positions.len(), 1);
}

#[tokio::test]
async fn toss_portfolio_11_the_sellable_quantity_is_asked_for_one_symbol() {
    let (log, _guard) = capture_log();
    let (server, account) =
        account([Reply::json(200, r#"{"result":{"sellableQuantity":"100"}}"#)]).await;

    let sellable = account.sellable_quantity(samsung()).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert_eq!(sellable, Quantity::from(100_u32));
    let requests = server.requests();
    let request = requests.last().unwrap();
    assert_eq!(request.method, "GET");
    assert_eq!(request.target, "/api/v1/sellable-quantity?symbol=005930");
    assert_eq!(request.header("x-tossinvest-account"), Some("7654321"));
    let text = log.text();
    assert!(text.contains("group=\"ORDER_INFO\""), "{text}");
}

#[tokio::test]
async fn toss_portfolio_12_a_sellable_quantity_that_cannot_be_read_is_a_decode_error() {
    let (_server, empty) =
        account([Reply::json(200, r#"{"result":{"sellableQuantity":"0"}}"#)]).await;
    assert_eq!(
        empty.sellable_quantity(samsung()).await.unwrap(),
        Quantity::from(0_u32)
    );

    for result in [
        r#"{}"#,
        r#"{"sellableQuantity":null}"#,
        r#"{"sellableQuantity":100}"#,
        r#"{"sellableQuantity":"-1"}"#,
        r#"{"sellableQuantity":"1.5"}"#,
        r#"{"sellableQuantity":"many"}"#,
    ] {
        let body = format!(r#"{{"result":{result}}}"#);
        let (_server, account) = account([Reply::json(200, &body)]).await;

        let error = account.sellable_quantity(samsung()).await.unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Decode, "{result}");
        assert!(error.to_string().contains("sellableQuantity"), "{error}");
    }
}

#[tokio::test]
async fn toss_portfolio_13_nothing_of_the_responses_is_logged() {
    let (log, _guard) = capture_log();
    let (_server, account) = account([
        reply(&holdings(vec![item("005930", "KR")])),
        Reply::json(200, r#"{"result":{"sellableQuantity":"4321"}}"#),
    ])
    .await;

    let portfolio = account.portfolio().await.unwrap();
    account.sellable_quantity(samsung()).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let text = format!("{} {:?}", log.text(), account);
    assert!(text.contains("toss_http"), "{text}");
    for value in [
        "7200000",
        "6500050",
        "699950",
        "삼성전자",
        "4321",
        "7654321",
        "005930",
    ] {
        assert!(!text.contains(value), "{value} was logged: {text}");
    }
    drop(portfolio);
}

#[tokio::test]
async fn toss_portfolio_14_a_broker_error_keeps_its_classification() {
    let (_server, account) =
        account([Reply::json(404, NOT_FOUND), Reply::json(404, NOT_FOUND)]).await;

    let error = account.portfolio().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(error.broker().unwrap().code(), "account-not-found");
    let error = account.sellable_quantity(samsung()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
}
