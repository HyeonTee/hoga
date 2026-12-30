# Common market data types

- Status: Implemented
- Related ADRs: ADR-0002, ADR-0004, ADR-0005, ADR-0015, ADR-0016, ADR-0022
- Related specs: [core-types](core-types.md), [core-realtime](core-realtime.md)

## Scope

Covers the market data types that have the same shape whatever the broker: `Quote`, `OrderBook`, `Level`, `Candle`, `MinuteCandle`, `CandlePeriod`, `Trade` and `Side`. They are defined in `hoga-core`, and every broker crate re-exports them, so a program reads the same type from any broker.

How each broker fills them (which response field becomes which value, what is rounded, which trading day a candle's date is) is covered by that broker's spec for the query. Account and order types are not covered here.

These types were defined once in `hoga-kis` and once in `hoga-kiwoom` until the second broker showed what they have in common (ADR-0002).

## Rules for a common type

- A value every broker supplies is a plain field. A value only some brokers supply is an `Option`, and `None` means the broker does not give it, not that it is zero.
- A value that means the same but is defined a little differently by two brokers shares one field. The field's documentation says that it differs, and the broker crate's documentation of the query says how.
- The structs are `#[non_exhaustive]`. Another crate builds one with `new`, which takes the plain fields in declaration order, and sets an optional field with `with_<field>`. A field added later is always optional, so `new` does not change.
- A broker crate does not fill an optional field with a value the broker did not give for that query: not with a second request, and not with a figure worked out from other fields (ADR-0022).

## Public API

```rust
pub enum Side { Buy, Sell }

#[non_exhaustive]
pub struct Quote {
    pub symbol: Symbol,
    pub source: QuoteSource,
    pub price: Price,
    pub change: Option<PriceChange>,
    pub change_rate: Option<Percent>,
    pub open: Option<Price>,
    pub high: Option<Price>,
    pub low: Option<Price>,
    pub base_price: Option<Price>,
    pub upper_limit: Option<Price>,
    pub lower_limit: Option<Price>,
    pub volume: Option<Quantity>,
    pub turnover: Option<Amount>,
}

impl Quote {
    pub const fn new(symbol, source, price) -> Self;
    // One `with_<field>` for each optional field: with_change, with_change_rate, with_open,
    // with_high, with_low, with_base_price, with_upper_limit, with_lower_limit, with_volume,
    // with_turnover.
}

#[non_exhaustive]
pub struct OrderBook {
    pub symbol: Symbol,
    pub source: QuoteSource,
    pub asks: Vec<Level>,                // lowest price first
    pub bids: Vec<Level>,                // highest price first
    pub total_ask_quantity: Option<Quantity>,
    pub total_bid_quantity: Option<Quantity>,
}

impl OrderBook {
    pub const fn new(symbol, source, asks, bids) -> Self;
    pub const fn with_totals(self, ask: Quantity, bid: Quantity) -> Self;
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
    pub turnover: Option<Amount>,
}

impl Candle {
    pub const fn new(date, open, high, low, close, volume) -> Self;
    pub const fn with_turnover(self, turnover: Amount) -> Self;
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
    pub change: Option<PriceChange>,
    pub change_rate: Option<Percent>,
    pub volume: Option<Quantity>,
    pub turnover: Option<Amount>,
}

impl Trade {
    pub const fn new(symbol, source, time, price, quantity) -> Self;
    pub const fn with_venue(self, venue: Venue) -> Self;
    pub const fn with_side(self, side: Side) -> Self;
    pub const fn with_change(self, change: PriceChange) -> Self;
    pub const fn with_change_rate(self, change_rate: Percent) -> Self;
    pub const fn with_volume(self, volume: Quantity) -> Self;
    pub const fn with_turnover(self, turnover: Amount) -> Self;
}
```

## Requirements

- **CORE-MARKET-1**: `Quote::new` takes the symbol, the quote source and the last price, the three values every broker gives. Each `with_<field>` sets the field of its name, and a `Quote` serializes as a map of its field names in declaration order.
- **CORE-MARKET-2**: Every field of a `Quote` but the symbol, the source and the last price is `None` after `new`. `None` serializes as `null`.
- **CORE-MARKET-3**: `Level::new` and `OrderBook::new` put each argument in the field of the same position. `asks` and `bids` keep the order they were given in. The two totals are `None` after `new` and are set together by `with_totals`; they are never added up from the levels.
- **CORE-MARKET-4**: `Candle::new` and `MinuteCandle::new` put each argument in the field of the same position. `Candle::turnover` is `None` after `new` and is set by `with_turnover`. A candle's date serializes as `YYYY-MM-DD` and a minute candle's start as RFC 3339 text in UTC (ADR-0015).
- **CORE-MARKET-5**: `CandlePeriod` and `Side` serialize as the snake_case name of the variant. `CandlePeriod` is `#[non_exhaustive]`; `Side` is not, because buy and sell are the only sides.
- **CORE-MARKET-6**: `Trade::new` puts each argument in the field of the same position.
- **CORE-MARKET-7**: `Trade::venue`, `side`, `change`, `change_rate`, `volume` and `turnover` are `None` after `new` and are each set by the `with_<field>` of their name.
- **CORE-MARKET-8**: Every type here is `Clone`, `Debug`, `PartialEq`, `Eq` and `Serialize`, and is `Send` and `Sync`. `Level`, `CandlePeriod` and `Side` are also `Copy`, and the two enums are `Hash`.

## Edge cases

- **Values of the same type**: a `Quote` holds seven prices. The tests give each a different value, so two set under the wrong name fail CORE-MARKET-1.
- **A broker that gives only the last price**: Toss Securities answers a quote with the last price alone, and its order book has no totals. Those fields are `None`; a program written against the common interface that needs one checks for it ([toss-quote](toss-quote.md), [toss-order-book](toss-order-book.md)).
- **A candle's date for a week, month or year**: KIS gives the first trading day of a week and the last trading day of a month or year; Kiwoom gives the first trading day of the period. The common type passes on what the broker gave ([kis-candle](kis-candle.md), [kiwoom-candle](kiwoom-candle.md)).
- **Rounded turnover**: Kiwoom reports the turnover of a daily candle and of a realtime trade in millions of won, so the last six digits are zero.
- **A period this version does not know**: `CandlePeriod` can gain a variant. A broker crate that meets one it does not know returns an `Unsupported` error without sending a request.

## Verification

Each requirement is checked by a test named `core_market_N_…` in `crates/hoga-core/src/market/tests.rs`.
