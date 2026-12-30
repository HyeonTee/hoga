//! Tests for the account types. `core_portfolio_N` in a name points at `CORE-PORTFOLIO-N` in
//! `core-portfolio.md`.
//!
//! Each constructor is called with a different value for every argument, so that two arguments
//! of the same type written in the wrong order fail a test.

use std::str::FromStr;

use serde_json::json;

use super::*;

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn price(text: &str) -> Price {
    Price::from_str(text).unwrap()
}

fn quantity(text: &str) -> Quantity {
    Quantity::from_str(text).unwrap()
}

fn amount(text: &str) -> Amount {
    Amount::from_str(text).unwrap()
}

fn balance() -> Balance {
    Balance::new(amount("2000"), amount("1900"), amount("-100"))
        .with_deposit(amount("1000"))
        .with_total_assets(amount("2900"))
}

fn position() -> Position {
    Position::new(
        samsung(),
        "삼성전자".to_owned(),
        quantity("2"),
        price("1000"),
        amount("2000"),
        price("950"),
        amount("1900"),
        amount("-100"),
        Percent::from_str("-5").unwrap(),
    )
    .with_orderable_quantity(quantity("1"))
}

#[test]
fn core_portfolio_1_a_balance_holds_each_value_under_its_name() {
    assert_eq!(
        serde_json::to_value(balance()).unwrap(),
        json!({
            "deposit": "1000",
            "purchase_amount": "2000",
            "valuation": "1900",
            "profit_loss": "-100",
            "total_assets": "2900",
            "settled_deposit": null,
            "net_assets": null,
        })
    );
}

#[test]
fn core_portfolio_2_the_settled_deposit_and_net_assets_are_optional() {
    let balance = balance();
    assert_eq!(balance.settled_deposit, None);
    assert_eq!(balance.net_assets, None);

    let balance = balance
        .with_settled_deposit(amount("700"))
        .with_net_assets(amount("2800"));

    assert_eq!(balance.settled_deposit, Some(amount("700")));
    assert_eq!(balance.net_assets, Some(amount("2800")));
    assert_eq!(balance.deposit, Some(amount("1000")));
}

#[test]
fn core_portfolio_3_a_position_holds_each_value_under_its_name() {
    assert_eq!(
        serde_json::to_value(position()).unwrap(),
        json!({
            "symbol": "KR:005930",
            "name": "삼성전자",
            "quantity": "2",
            "orderable_quantity": "1",
            "average_price": "1000",
            "purchase_amount": "2000",
            "price": "950",
            "valuation": "1900",
            "profit_loss": "-100",
            "profit_loss_rate": "-5",
        })
    );
}

#[test]
fn core_portfolio_4_a_portfolio_keeps_the_order_of_its_positions() {
    let mut second = position();
    second.symbol = Symbol::kr("000660").unwrap();
    let portfolio = Portfolio::new(balance(), vec![position(), second.clone()]);

    assert_eq!(portfolio.balance, balance());
    assert_eq!(portfolio.positions, [position(), second]);

    let value = serde_json::to_value(&portfolio).unwrap();
    assert_eq!(value["balance"]["deposit"], json!("1000"));
    assert_eq!(value["positions"][1]["symbol"], json!("KR:000660"));
}

#[test]
fn core_portfolio_5_a_buying_power_holds_each_value_under_its_name() {
    let power = BuyingPower::new(samsung(), amount("9000"))
        .with_cash(amount("10000"))
        .with_quantity(quantity("9"))
        .with_unit_price(price("1000"))
        .with_margin_amount(amount("20000"))
        .with_margin_quantity(quantity("20"));

    assert_eq!(
        serde_json::to_value(&power).unwrap(),
        json!({
            "symbol": "KR:005930",
            "cash": "10000",
            "amount": "9000",
            "quantity": "9",
            "unit_price": "1000",
            "margin_amount": "20000",
            "margin_quantity": "20",
        })
    );
}

#[test]
fn core_portfolio_7_what_a_broker_may_not_give_is_none_until_set() {
    let balance = Balance::new(amount("2000"), amount("1900"), amount("-100"));
    assert_eq!((balance.deposit, balance.total_assets), (None, None));
    assert_eq!(
        serde_json::to_value(&balance).unwrap()["deposit"],
        json!(null)
    );

    let position = Position::new(
        samsung(),
        "삼성전자".to_owned(),
        quantity("2"),
        price("1000"),
        amount("2000"),
        price("950"),
        amount("1900"),
        amount("-100"),
        Percent::from_str("-5").unwrap(),
    );
    assert_eq!(position.orderable_quantity, None);

    let power = BuyingPower::new(samsung(), amount("9000"));
    assert_eq!(power.amount, amount("9000"));
    assert_eq!((power.cash, power.unit_price), (None, None));
    assert_eq!((power.quantity, power.margin_quantity), (None, None));
    assert_eq!(power.margin_amount, None);
}

#[test]
fn core_portfolio_6_the_types_can_be_cloned_compared_and_sent() {
    fn usable<T: Clone + std::fmt::Debug + Eq + serde::Serialize + Send + Sync>() {}

    usable::<Portfolio>();
    usable::<Balance>();
    usable::<Position>();
    usable::<BuyingPower>();
}
