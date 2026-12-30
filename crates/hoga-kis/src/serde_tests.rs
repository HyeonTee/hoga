//! Tests of the serialized form of the public values (`docs/spec/kis-serde.md`).

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::date;
use hoga_core::{
    Amount, Candle, CandlePeriod, Level, MinuteCandle, OrderBook, OrderEvent, OrderKind, Percent,
    Price, PriceChange, Quantity, Quote, QuoteSource, Side, Symbol, Trade, Venue,
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{Balance, BuyingPower, Gap, MarketDay, Position, Update};

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn value(item: &impl Serialize) -> Value {
    serde_json::to_value(item).unwrap()
}

fn trade() -> Trade {
    Trade::new(
        samsung(),
        QuoteSource::Consolidated,
        "2026-12-22T00:30:05Z".parse().unwrap(),
        Price::from(70_000_u32),
        Quantity::from(3_u32),
    )
    .with_change(PriceChange::from(-500_i32))
    .with_change_rate("-0.71".parse().unwrap())
    .with_volume(Quantity::from(1_000_u32))
    .with_turnover(Amount::from(70_000_000_i64))
}

#[test]
fn kis_serde_1_values_serialize_with_their_field_names() {
    let quote = Quote::new(
        samsung(),
        QuoteSource::Venue(Venue::Krx),
        Price::from(70_000_u32),
    )
    .with_change(PriceChange::from(-500_i32))
    .with_change_rate("-0.71".parse().unwrap())
    .with_open(Price::from(70_400_u32))
    .with_high(Price::from(70_900_u32))
    .with_low(Price::from(69_800_u32))
    .with_base_price(Price::from(70_500_u32))
    .with_upper_limit(Price::from(91_600_u32))
    .with_lower_limit(Price::from(49_400_u32))
    .with_volume(Quantity::from(1_000_u32))
    .with_turnover(Amount::from(70_000_000_i64));
    assert_eq!(
        value(&quote),
        json!({
            "symbol": "KR:005930",
            "source": "krx",
            "price": "70000",
            "change": "-500",
            "change_rate": "-0.71",
            "open": "70400",
            "high": "70900",
            "low": "69800",
            "base_price": "70500",
            "upper_limit": "91600",
            "lower_limit": "49400",
            "volume": "1000",
            "turnover": "70000000",
        })
    );

    let level = Level::new(Price::from(70_100_u32), Quantity::from(12_u32));
    let book = OrderBook::new(
        samsung(),
        QuoteSource::Venue(Venue::Nxt),
        vec![level],
        Vec::new(),
    )
    .with_totals(Quantity::from(12_u32), Quantity::ZERO);
    assert_eq!(
        value(&book),
        json!({
            "symbol": "KR:005930",
            "source": "nxt",
            "asks": [{"price": "70100", "quantity": "12"}],
            "bids": [],
            "total_ask_quantity": "12",
            "total_bid_quantity": "0",
        })
    );

    let balance = Balance::new(
        Amount::from(2_000_i32),
        Amount::from(1_900_i32),
        Amount::from(-100_i32),
    )
    .with_deposit(Amount::from(1_000_i32))
    .with_total_assets(Amount::from(2_900_i32))
    .with_net_assets(Amount::from(2_900_i32));
    assert_eq!(value(&balance)["profit_loss"], json!("-100"));

    let position = Position::new(
        samsung(),
        "삼성전자".to_owned(),
        Quantity::from(2_u32),
        Price::from(1_000_u32),
        Amount::from(2_000_i32),
        Price::from(950_u32),
        Amount::from(1_900_i32),
        Amount::from(-100_i32),
        Percent::from(-5_i32),
    )
    .with_orderable_quantity(Quantity::from(2_u32));
    let position = value(&position);
    assert_eq!(position["symbol"], json!("KR:005930"));
    assert_eq!(position["name"], json!("삼성전자"));
    assert_eq!(position["profit_loss_rate"], json!("-5"));

    let power = BuyingPower::new(samsung(), Amount::from(9_000_i32))
        .with_cash(Amount::from(10_000_i32))
        .with_quantity(Quantity::from(9_u32))
        .with_unit_price(Price::from(1_000_u32))
        .with_margin_amount(Amount::from(20_000_i32))
        .with_margin_quantity(Quantity::from(20_u32));
    assert_eq!(
        value(&power),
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
fn kis_serde_2_dates_and_times_serialize_as_iso_8601_text() {
    let candle = Candle::new(
        date(2026, 12, 22),
        Price::from(1_u32),
        Price::from(3_u32),
        Price::from(1_u32),
        Price::from(2_u32),
        Quantity::from(10_u32),
    )
    .with_turnover(Amount::from(20_i32));
    assert_eq!(
        value(&candle),
        json!({
            "date": "2026-12-22",
            "open": "1",
            "high": "3",
            "low": "1",
            "close": "2",
            "volume": "10",
            "turnover": "20",
        })
    );

    let start: Timestamp = "2026-12-22T00:30:00Z".parse().unwrap();
    let minute = MinuteCandle::new(
        start,
        Price::from(1_u32),
        Price::from(3_u32),
        Price::from(1_u32),
        Price::from(2_u32),
        Quantity::from(10_u32),
    );
    assert_eq!(value(&minute)["start"], json!("2026-12-22T00:30:00Z"));

    let day = MarketDay {
        date: date(2026, 12, 31),
        open: false,
        business_day: true,
        settlement_day: true,
    };
    assert_eq!(
        value(&day),
        json!({
            "date": "2026-12-31",
            "open": false,
            "business_day": true,
            "settlement_day": true,
        })
    );

    assert_eq!(value(&trade())["time"], json!("2026-12-22T00:30:05Z"));
}

#[test]
fn kis_serde_3_plain_enums_serialize_as_snake_case_words() {
    assert_eq!(value(&Side::Buy), json!("buy"));
    assert_eq!(value(&Side::Sell), json!("sell"));
    assert_eq!(value(&OrderKind::New), json!("new"));
    assert_eq!(value(&OrderKind::Amend), json!("amend"));
    assert_eq!(value(&OrderKind::Cancel), json!("cancel"));
    assert_eq!(value(&CandlePeriod::Day), json!("day"));
    assert_eq!(value(&CandlePeriod::Week), json!("week"));
    assert_eq!(value(&CandlePeriod::Month), json!("month"));
    assert_eq!(value(&CandlePeriod::Year), json!("year"));
}

#[test]
fn kis_serde_5_updates_and_events_name_their_variant() {
    assert_eq!(
        value(&Update::Data(trade())),
        json!({
            "data": {
                "symbol": "KR:005930",
                "source": "consolidated",
                "venue": null,
                "time": "2026-12-22T00:30:05Z",
                "price": "70000",
                "quantity": "3",
                "side": null,
                "change": "-500",
                "change_rate": "-0.71",
                "volume": "1000",
                "turnover": "70000000",
            }
        })
    );
    assert_eq!(
        value(&Update::<Trade>::Gap(Gap::Reconnected)),
        json!({"gap": "reconnected"})
    );
    assert_eq!(
        value(&Gap::Dropped { count: 3 }),
        json!({"dropped": {"count": 3}})
    );
    assert_eq!(
        value(&Gap::Unreadable { count: 1 }),
        json!({"unreadable": {"count": 1}})
    );

    let accepted = OrderEvent::Accepted {
        quantity: Quantity::from(2_u32),
        price: None,
    };
    assert_eq!(
        value(&accepted),
        json!({"accepted": {"quantity": "2", "price": null}})
    );
    let filled = OrderEvent::Filled {
        quantity: Quantity::from(1_u32),
        price: Price::from(70_000_u32),
    };
    assert_eq!(
        value(&filled),
        json!({"filled": {"quantity": "1", "price": "70000"}})
    );
    assert_eq!(value(&OrderEvent::Rejected), json!("rejected"));
}
