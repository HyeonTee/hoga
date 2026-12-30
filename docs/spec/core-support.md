# The supported scope

- Status: Implemented
- Related ADRs: ADR-0003, ADR-0022
- Related specs: [core-traits](core-traits.md), [kis-traits](kis-traits.md), [kiwoom-traits](kiwoom-traits.md), [test-fake](test-fake.md)

## Scope

Covers `MarketDataSupport` and `TradingSupport`: the values a client gives when asked which arguments its calls take (ADR-0003). A trait says that a client has a kind of call; these values say which quote sources, candle periods, routings and order types those calls take, so that a program can ask before it calls. Which client answers what is in each broker's spec, and the trait methods that return the values are in [core-traits](core-traits.md).

## Public API

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MarketDataSupport { /* private */ }

impl MarketDataSupport {
    pub const fn none() -> Self;
    pub const fn all() -> Self;
    pub fn with_source(self, source: impl Into<QuoteSource>) -> Self;
    pub const fn with_period(self, period: CandlePeriod) -> Self;
    pub const fn with_symbol_list(self) -> Self;
    pub fn with_default_source(self, source: impl Into<QuoteSource>) -> Self;

    pub fn source(&self, source: impl Into<QuoteSource>) -> bool;
    pub const fn period(&self, period: CandlePeriod) -> bool;
    pub const fn symbol_list(&self) -> bool;
    pub const fn default_source(&self) -> QuoteSource;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TradingSupport { /* private */ }

impl TradingSupport {
    pub const fn none() -> Self;
    pub const fn all() -> Self;
    pub fn with_routing(self, routing: impl Into<Routing>) -> Self;
    pub const fn with_limit_orders(self) -> Self;
    pub const fn with_market_orders(self) -> Self;
    pub fn with_default_routing(self, routing: impl Into<Routing>) -> Self;

    pub fn routing(&self, routing: impl Into<Routing>) -> bool;
    pub const fn order_type(&self, order_type: &OrderType) -> bool;
    pub fn order(&self, order: &Order) -> bool;
    pub const fn default_routing(&self) -> Routing;
}
```

## Requirements

- **CORE-SUPPORT-1**: `none()` answers false to every question. `all()` answers true to every question that can be asked with this version of `hoga-core`: every quote source, every candle period and the list of symbols for `MarketDataSupport`, every routing and every order type for `TradingSupport`.
- **CORE-SUPPORT-2**: On `MarketDataSupport`, `with_source`, `with_period` and `with_symbol_list` each make one answer true and leave the others as they were. `source` and `with_source` take a `Venue` as the quote source of that venue.
- **CORE-SUPPORT-3**: On `TradingSupport`, `with_routing`, `with_limit_orders` and `with_market_orders` each make one answer true and leave the others as they were. `order_type` looks at the kind of the order type and not at the price of a limit order.
- **CORE-SUPPORT-4**: `TradingSupport::order` is true when both the routing and the order type of the order are supported. It does not look at the symbol, the quantity, the price or the account.
- **CORE-SUPPORT-5**: Both values are `Copy`, `Debug`, `PartialEq`, `Eq`, `Hash`, `Send` and `Sync`. `none`, `all` and the methods that take no `impl Into` argument are `const fn`.
- **CORE-SUPPORT-6**: A value that `hoga-core` adds later to `QuoteSource`, `Venue`, `CandlePeriod`, `Routing` or `OrderType` cannot be left out of these values: each is matched by name, so the crate does not compile until the new value has its answer.
- **CORE-SUPPORT-7**: `MarketDataSupport::default_source` is the quote source a call uses when the caller names none, and `TradingSupport::default_routing` is where an order goes when it names no routing (the broker's default, ADR-0022). Both are KRX in `none()` and `all()`. `with_default_source` and `with_default_routing` set them and leave what is supported as it was.
- **CORE-SUPPORT-8**: `TradingSupport::order` judges an order that names no routing by the default routing.

## Edge cases

- **What is not covered**: the values say nothing about a symbol (whether it trades on a venue), about trading hours or about the state of an account. A supported order can still be rejected by the broker.
- **A broker crate built against a newer `hoga-core`**: a broker crate builds its value from `none()`, so a quote source or routing it does not know is answered false, as its calls answer `Unsupported`.
- **An implementation outside hoga that says nothing**: it is taken to support everything (`all()`, CORE-TRAIT-9).

## Verification

Each requirement is checked by a test named `core_support_N_…` in `crates/hoga-core/src/support/tests.rs`.

Requirements verified by code review: CORE-SUPPORT-6. It is a property of how `crates/hoga-core/src/support.rs` is written: no `match` in it has a `_` arm.
