//! Tests for the market data types. `core_market_N` in a name points at `CORE-MARKET-N` in
//! `core-market.md`.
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

fn quote() -> Quote {
    Quote::new(samsung(), QuoteSource::Venue(Venue::Nxt), price("101"))
        .with_change(PriceChange::from_str("-2").unwrap())
        .with_change_rate(Percent::from_str("-1.94").unwrap())
        .with_open(price("104"))
        .with_high(price("105"))
        .with_low(price("100"))
        .with_base_price(price("103"))
        .with_upper_limit(price("133"))
        .with_lower_limit(price("73"))
        .with_volume(quantity("5000"))
}

fn trade() -> Trade {
    Trade::new(
        samsung(),
        QuoteSource::Consolidated,
        Timestamp::from_second(1_800_000_000).unwrap(),
        price("101"),
        quantity("7"),
    )
    .with_change(PriceChange::from_str("3").unwrap())
    .with_change_rate(Percent::from_str("3.06").unwrap())
    .with_volume(quantity("5000"))
    .with_turnover(amount("505000"))
}

#[test]
fn core_market_1_a_quote_holds_each_value_under_its_name() {
    let quote = quote();

    assert_eq!(
        serde_json::to_value(&quote).unwrap(),
        json!({
            "symbol": "KR:005930",
            "source": "nxt",
            "price": "101",
            "change": "-2",
            "change_rate": "-1.94",
            "open": "104",
            "high": "105",
            "low": "100",
            "base_price": "103",
            "upper_limit": "133",
            "lower_limit": "73",
            "volume": "5000",
            "turnover": null,
        })
    );
}

#[test]
fn core_market_2_the_turnover_of_a_quote_is_optional() {
    assert_eq!(quote().turnover, None);
    let bare = Quote::new(samsung(), QuoteSource::Consolidated, price("101"));
    assert_eq!(
        (bare.change, bare.change_rate, bare.volume, bare.turnover),
        (None, None, None, None)
    );
    assert_eq!(
        (bare.open, bare.high, bare.low, bare.base_price),
        (None, None, None, None)
    );
    assert_eq!((bare.upper_limit, bare.lower_limit), (None, None));
    assert_eq!(serde_json::to_value(&bare).unwrap()["open"], json!(null));

    let quote = quote().with_turnover(amount("505000"));

    assert_eq!(quote.turnover, Some(amount("505000")));
    assert_eq!(quote.price, price("101"));
}

#[test]
fn core_market_3_an_order_book_holds_each_value_under_its_name() {
    let level = Level::new(price("101"), quantity("30"));
    assert_eq!(
        (level.price, level.quantity),
        (price("101"), quantity("30"))
    );

    let book = OrderBook::new(
        samsung(),
        QuoteSource::Venue(Venue::Krx),
        vec![level, Level::new(price("102"), quantity("40"))],
        vec![Level::new(price("100"), quantity("50"))],
    )
    .with_totals(quantity("70"), quantity("50"));

    assert_eq!(
        serde_json::to_value(&book).unwrap(),
        json!({
            "symbol": "KR:005930",
            "source": "krx",
            "asks": [
                {"price": "101", "quantity": "30"},
                {"price": "102", "quantity": "40"},
            ],
            "bids": [{"price": "100", "quantity": "50"}],
            "total_ask_quantity": "70",
            "total_bid_quantity": "50",
        })
    );

    // A broker that gives no totals leaves them out; they are not added up from the levels.
    let bare = OrderBook::new(
        samsung(),
        QuoteSource::Consolidated,
        vec![level],
        Vec::new(),
    );
    assert_eq!(
        (bare.total_ask_quantity, bare.total_bid_quantity),
        (None, None)
    );
}

#[test]
fn core_market_4_candles_hold_each_value_under_its_name() {
    let candle = Candle::new(
        Date::constant(2026, 12, 24),
        price("104"),
        price("105"),
        price("100"),
        price("101"),
        quantity("5000"),
    )
    .with_turnover(amount("505000"));
    assert_eq!(
        serde_json::to_value(&candle).unwrap(),
        json!({
            "date": "2026-12-24",
            "open": "104",
            "high": "105",
            "low": "100",
            "close": "101",
            "volume": "5000",
            "turnover": "505000",
        })
    );

    let bare = Candle::new(
        Date::constant(2026, 12, 24),
        price("104"),
        price("105"),
        price("100"),
        price("101"),
        quantity("5000"),
    );
    assert_eq!(bare.turnover, None);

    let minute = MinuteCandle::new(
        Timestamp::from_second(1_800_000_000).unwrap(),
        price("104"),
        price("105"),
        price("100"),
        price("101"),
        quantity("5000"),
    );
    assert_eq!(
        serde_json::to_value(&minute).unwrap(),
        json!({
            "start": "2027-01-15T08:00:00Z",
            "open": "104",
            "high": "105",
            "low": "100",
            "close": "101",
            "volume": "5000",
        })
    );
}

#[test]
fn core_market_5_candle_periods_and_sides_are_written_in_snake_case() {
    for (period, text) in [
        (CandlePeriod::Day, "day"),
        (CandlePeriod::Week, "week"),
        (CandlePeriod::Month, "month"),
        (CandlePeriod::Year, "year"),
    ] {
        assert_eq!(serde_json::to_value(period).unwrap(), json!(text));
    }
    assert_eq!(serde_json::to_value(Side::Buy).unwrap(), json!("buy"));
    assert_eq!(serde_json::to_value(Side::Sell).unwrap(), json!("sell"));
}

#[test]
fn core_market_6_a_trade_holds_each_value_under_its_name() {
    assert_eq!(
        serde_json::to_value(trade()).unwrap(),
        json!({
            "symbol": "KR:005930",
            "source": "consolidated",
            "venue": null,
            "time": "2027-01-15T08:00:00Z",
            "price": "101",
            "quantity": "7",
            "side": null,
            "change": "3",
            "change_rate": "3.06",
            "volume": "5000",
            "turnover": "505000",
        })
    );
}

#[test]
fn core_market_7_the_venue_and_the_side_of_a_trade_are_optional() {
    let plain = trade();
    assert_eq!((plain.venue, plain.side), (None, None));
    let bare = Trade::new(
        samsung(),
        QuoteSource::Consolidated,
        Timestamp::from_second(1_800_000_000).unwrap(),
        price("101"),
        quantity("7"),
    );
    assert_eq!(
        (bare.change, bare.change_rate, bare.volume, bare.turnover),
        (None, None, None, None)
    );

    let trade = trade().with_venue(Venue::Nxt).with_side(Side::Sell);

    assert_eq!(
        (trade.venue, trade.side),
        (Some(Venue::Nxt), Some(Side::Sell))
    );
    assert_eq!(trade.quantity, quantity("7"));
}

#[test]
fn core_market_8_the_types_are_plain_values() {
    fn assert_value<T: Clone + std::fmt::Debug + Eq + Send + Sync + serde::Serialize>() {}
    fn assert_copy<T: Copy + std::hash::Hash>() {}
    assert_value::<Quote>();
    assert_value::<OrderBook>();
    assert_value::<Level>();
    assert_value::<Candle>();
    assert_value::<MinuteCandle>();
    assert_value::<Trade>();
    assert_value::<CandlePeriod>();
    assert_value::<Side>();
    assert_copy::<CandlePeriod>();
    assert_copy::<Side>();
    let level = Level::new(price("1"), quantity("1"));
    assert_eq!(level, { level });
}
