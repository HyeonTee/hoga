# Common symbol list types

- Status: Implemented
- Related ADRs: ADR-0002, ADR-0005, ADR-0015
- Related specs: [core-types](core-types.md), [core-market](core-market.md)

## Scope

Covers the types a broker's list of listed symbols is returned in, in the same shape whatever the broker: `ListedSymbol`, `SymbolState`, `Listing`, `SecurityKind` and `TradingWarning`. They are defined in `hoga-core`, and every broker crate re-exports them.

Where each broker gets its list and how it reads a row is covered by that broker's symbol list spec. `Symbol` itself is covered by [core-types](core-types.md).

The types follow the rules for a common type in [core-market](core-market.md).

## Public API

```rust
#[non_exhaustive]
pub struct ListedSymbol {
    pub symbol: Symbol,
    pub name: String,
    pub listing: Listing,
    pub kind: SecurityKind,
    pub nxt: bool,
    pub isin: Option<String>,          // the 12-character standard code
    pub listed_on: Option<Date>,
    pub shares: Option<Quantity>,
    pub base_price: Option<Price>,
    pub state: Option<SymbolState>,
}

impl ListedSymbol {
    pub const fn new(symbol, name, listing, kind, nxt) -> Self;
    pub fn with_isin(self, isin: String) -> Self;
    pub const fn with_listed_on(self, listed_on: Date) -> Self;
    pub const fn with_shares(self, shares: Quantity) -> Self;
    pub const fn with_base_price(self, base_price: Price) -> Self;
    pub const fn with_state(self, state: SymbolState) -> Self;
}

#[non_exhaustive]
#[derive(Clone, Copy, Hash)]
pub struct SymbolState {
    pub halted: bool,
    pub administrative_issue: bool,
    pub warning: Option<TradingWarning>,   // none when the exchange has put no restriction
}

impl SymbolState {
    pub const fn new(halted, administrative_issue, warning) -> Self;
}

#[non_exhaustive]
pub enum Listing { Kospi, Kosdaq, Konex }

#[non_exhaustive]
pub enum SecurityKind {
    Stock, Etf, Etn, Reit, InfrastructureFund, MutualFund,
    BeneficiaryCertificate, Warrant, DepositaryReceipt, ForeignStock, Other,
}

#[non_exhaustive]
pub enum TradingWarning {
    EtfCaution, Liquidation, Overheated, InvestmentRisk, InvestmentWarning, Other,
}
```

The halt, the administrative issue and the warning are one value, `state`, and not three `Option`s: a list reports them together or not at all, so "halted is known but the warning is not" cannot be written. `SymbolState::warning` is an `Option` because a symbol can be under no restriction, so it is an argument of `new`.

## Requirements

- **CORE-SYMBOL-1**: `ListedSymbol::new` puts each argument in the field of the same position, and a `ListedSymbol` serializes as a map of its field names in declaration order. Symbols, dates and decimal values take the forms of [core-types](core-types.md).
- **CORE-SYMBOL-2**: `isin`, `listed_on`, `shares`, `base_price` and `state` are `None` after `new` and are set by the `with_*` method of the same name. `None` serializes as `null`.
- **CORE-SYMBOL-3**: `SymbolState::new` puts each argument in the field of the same position, and a `SymbolState` serializes as a map of `halted`, `administrative_issue` and `warning`.
- **CORE-SYMBOL-4**: `Listing`, `SecurityKind` and `TradingWarning` serialize as the snake_case name of the variant (`kospi`, `infrastructure_fund`, `investment_warning`).
- **CORE-SYMBOL-5**: Every type here is `Clone`, `Debug`, `PartialEq`, `Eq` and `Serialize`, and is `Send` and `Sync`. All but `ListedSymbol` are `Copy` and `Hash`.

## Edge cases

- **A state that is `None`**: the broker's list does not say whether the symbol is halted. It does not mean that the symbol trades freely.
- **Kinds one broker cannot tell apart**: `SecurityKind` has every kind some broker reports. A broker with a coarser list reports the nearest kind: Kiwoom Securities marks shares of foreign companies as `Stock`. Do not compare counts per kind across brokers.
- **A base price that is `None`**: either the list does not carry it, or the broker has no price for the symbol.
- **A kind or warning added later**: the enums are `#[non_exhaustive]`, and a code a broker crate does not know is `Other`.

## Verification

Each requirement is checked by a test named `core_symbol_N_…` in `crates/hoga-core/src/listing/tests.rs`.
