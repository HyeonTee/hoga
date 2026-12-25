# Common market data types

- Status: Implemented
- Related ADRs: ADR-0002, ADR-0004, ADR-0005, ADR-0015, ADR-0016
- Related specs: [core-types](core-types.md), [core-realtime](core-realtime.md)

## Scope

Covers the market data types that have the same shape whatever the broker: `Quote`, `OrderBook`, `Level`, `Candle`, `MinuteCandle`, `CandlePeriod`, `Trade` and `Side`. They are defined in `hoga-core`, and every broker crate re-exports them, so a program reads the same type from any broker.

How each broker fills them (which response field becomes which value, what is rounded, which trading day a candle's date is) is covered by that broker's spec for the query. Account and order types are not covered here.

These types were defined once in `hoga-kis` and once in `hoga-kiwoom` until the second broker showed what they have in common (ADR-0002).

## Rules for a common type

- A value every broker supplies is a plain field. A value only some brokers supply is an `Option`, and `None` means the broker does not give it, not that it is zero.
- A value that means the same but is defined a little differently by two brokers shares one field. The field's documentation says that it differs, and the broker crate's documentation of the query says how.
- The structs are `#[non_exhaustive]`. Another crate builds one with `new`, which takes the plain fields in declaration order, and sets an optional field with `with_<field>`. A field added later is always optional, so `new` does not change.

## Public API

```rust
pub enum Side { Buy, Sell }

#[non_exhaustive]
pub struct Quote {
    pub symbol: Symbol,
    pub source: QuoteSource,
    pub price: Price,
    pub change: PriceChange,
    pub change_rate: Percent,
    pub open: Price,
    pub high: Price,
    pub low: Price,
    pub base_price: Price,
    pub upper_limit: Price,
    pub lower_limit: Price,
    pub volume: Quantity,
    pub turnover: Option<Amount>,
}

impl Quote {
    pub const fn new(symbol, source, price, change, change_rate, open, high, low,
                     base_price, upper_limit, lower_limit, volume) -> Self;
    pub const fn with_turnover(self, turnover: Amount) -> Self;
}

#[non_exhaustive]
pub struct OrderBook {
    pub symbol: Symbol,
    pub source: QuoteSource,
    pub asks: Vec<Level>,                // lowest price first
    pub bids: Vec<Level>,                // highest price first
    pub total_ask_quantity: Quantity,
    pub total_bid_quantity: Quantity,
}

impl OrderBook {
    pub const fn new(symbol, source, asks, bids, total_ask_quantity, total_bid_quantity) -> Self;
}

#[non_exhaustive]
#[derive(Clone, Copy)]
pub struct Level { pub price: Price, pub quantity: Quantity }

impl Level {
    pub const fn new(price: Price, quantity: Quantity) -> Self;
}

#[non_exhaustive]
#[derive(Clone, Copy, Hash)]
pub enum CandlePeriod { Day, Week, Month, Year }

#[non_exhaustive]
pub struct Candle {
    pub date: Date,
    pub open: Price,
    pub high: Price,
    pub low: Price,
    pub close: Price,
    pub volume: Quantity,
    pub turnover: Amount,
}

impl Candle {
    pub const fn new(date, open, high, low, close, volume, turnover) -> Self;
}

#[non_exhaustive]
pub struct MinuteCandle {
    pub start: Timestamp,
    pub open: Price,
    pub high: Price,
    pub low: Price,
    pub close: Price,
    pub volume: Quantity,
}

impl MinuteCandle {
    pub const fn new(start, open, high, low, close, volume) -> Self;
}

#[non_exhaustive]
pub struct Trade {
    pub symbol: Symbol,
    pub source: QuoteSource,
    pub venue: Option<Venue>,
    pub time: Timestamp,
    pub price: Price,
    pub quantity: Quantity,
    pub side: Option<Side>,
    pub change: PriceChange,
    pub change_rate: Percent,
    pub volume: Quantity,
    pub turnover: Amount,
}

impl Trade {
    pub const fn new(symbol, source, time, price, quantity, change, change_rate,
                     volume, turnover) -> Self;
    pub const fn with_venue(self, venue: Venue) -> Self;
    pub const fn with_side(self, side: Side) -> Self;
}
```

## Requirements

- **CORE-MARKET-1**: `Quote::new` puts each argument in the field of the same position, and a `Quote` serializes as a map of its field names in declaration order.
- **CORE-MARKET-2**: `Quote::turnover` is `None` after `new` and is set by `with_turnover`. `None` serializes as `null`.
- **CORE-MARKET-3**: `Level::new` and `OrderBook::new` put each argument in the field of the same position. `asks` and `bids` keep the order they were given in.
- **CORE-MARKET-4**: `Candle::new` and `MinuteCandle::new` put each argument in the field of the same position. A candle's date serializes as `YYYY-MM-DD` and a minute candle's start as RFC 3339 text in UTC (ADR-0015).
- **CORE-MARKET-5**: `CandlePeriod` and `Side` serialize as the snake_case name of the variant. `CandlePeriod` is `#[non_exhaustive]`; `Side` is not, because buy and sell are the only sides.
- **CORE-MARKET-6**: `Trade::new` puts each argument in the field of the same position.
- **CORE-MARKET-7**: `Trade::venue` and `Trade::side` are `None` after `new` and are set by `with_venue` and `with_side`.
- **CORE-MARKET-8**: Every type here is `Clone`, `Debug`, `PartialEq`, `Eq` and `Serialize`, and is `Send` and `Sync`. `Level`, `CandlePeriod` and `Side` are also `Copy`, and the two enums are `Hash`.

## Edge cases

- **Arguments of the same type**: `Quote::new` takes seven prices in a row. The tests give every argument a different value, so two written in the wrong order fail CORE-MARKET-1.
- **A candle's date for a week, month or year**: KIS gives the first trading day of a week and the last trading day of a month or year; Kiwoom gives the first trading day of the period. The common type passes on what the broker gave ([kis-candle](kis-candle.md), [kiwoom-candle](kiwoom-candle.md)).
- **Rounded turnover**: Kiwoom reports the turnover of a daily candle and of a realtime trade in millions of won, so the last six digits are zero.
- **A period this version does not know**: `CandlePeriod` can gain a variant. A broker crate that meets one it does not know returns an `Unsupported` error without sending a request.

## Verification

Each requirement is checked by a test named `core_market_N_…` in `crates/hoga-core/src/market/tests.rs`.
