# Symbols, venues and decimal types

- Status: Draft
- Related ADRs: ADR-0002, ADR-0004, ADR-0005
- Broker facts: [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | CORE-TYPE-1~5, 7~13, 20~34, 40~45, 50~53 |
| Not implemented | A function that aligns a price to the tick size (ADR-0005) |

## Scope

Covers:

- The symbol `Symbol` and the market `Market`
- The venue `Venue` and the quote source `QuoteSource`
- The price `Price`, the quantity `Quantity`, the amount `Amount`, the price difference `PriceChange` and the percentage `Percent`

Does not cover:

- Order routing. The order spec covers it.
- Tick sizes. Per ADR-0005 they are provided separately as an optional feature.
- Markets and currencies of overseas stocks.

All of these live in `hoga-core` and the broker crates re-export them.

## Public API

```rust
#[non_exhaustive]
pub enum Market { Kr }

/// A symbol. Holds no venue. Can be copied.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Symbol { /* market and symbol code */ }

impl Symbol {
    pub fn kr(code: &str) -> Result<Self>;
    pub fn market(&self) -> Market;
    pub fn code(&self) -> &str;
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Venue { Krx, Nxt }

/// Where an order is sent. The default is KRX.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Routing { Venue(Venue), Smart }

/// Which trades a quote covers.
#[non_exhaustive]
pub enum QuoteSource { Venue(Venue), Consolidated }

/// An account number. Only the last four digits are shown when printed.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccountId { /* digits only */ }

impl AccountId {
    pub fn new(text: &str) -> Result<Self>;
    /// The full number: digits only, without hyphens.
    pub fn expose(&self) -> &str;
}
impl FromStr for AccountId { /* same as new */ }
impl Debug for AccountId { /* AccountId(****7801) */ }
impl Display for AccountId { /* ****7801 */ }

pub struct Price { /* 0 or greater */ }
pub struct Quantity { /* 0 or greater */ }
pub struct Amount { /* signed */ }
pub struct PriceChange { /* signed */ }
pub struct Percent { /* signed. 3.91 is 3.91% */ }

// Common to all five types
impl Price {
    pub const ZERO: Self;
    pub fn as_decimal(&self) -> Decimal;
}
impl FromStr for Price { /* ... */ }

// Price and Quantity, which have a range
impl Price {
    pub fn new(value: Decimal) -> Result<Self>;
    pub fn checked_add(self, other: Self) -> Option<Self>;
    pub fn checked_sub(self, other: Self) -> Option<Self>;
}
impl TryFrom<Decimal> for Price { /* ... */ }
impl From<u32> for Price { /* ... */ }

// Signed Amount, PriceChange and Percent. They accept every Decimal, so construction cannot fail.
impl Amount {
    pub fn new(value: Decimal) -> Self;
}
impl From<Decimal> for Amount { /* ... */ }
impl From<i32> for Amount { /* also i64 and u32 */ }
impl Default for Amount { /* 0 */ }

impl Mul<Quantity> for Price { type Output = Amount; }
impl Sub for Price { type Output = PriceChange; }
```

## Requirements

### Symbols

- **CORE-TYPE-1**: `Symbol::kr` creates a symbol when the symbol code is 1 to 12 characters long and consists only of ASCII digits and uppercase letters. Otherwise it returns an `InvalidRequest` error.
- **CORE-TYPE-2**: The symbol code is stored exactly as received. It is not converted to a number, leading zeros are not removed, and its case is not changed.
- **CORE-TYPE-3**: `Symbol` holds no venue. The same code in the same market is the same symbol wherever it was created (`Eq`, `Hash`). Ordering is by market, then by the string order of the symbol code.
- **CORE-TYPE-4**: The `Display` of `Symbol` prints only the symbol code. `Debug` prints the market and the code.
- **CORE-TYPE-5**: `Symbol` is `Copy`. Creating or copying one does not use the heap.
- **CORE-TYPE-7**: `Market`, `Venue` and `QuoteSource` are enums to which variants can be added (`#[non_exhaustive]`).
- **CORE-TYPE-8**: `Symbol` serializes as one string: the market code, a colon and the symbol code (`KR:005930`). The market code of `Market::Kr` is `KR`. Deserialization is not provided.
- **CORE-TYPE-9**: `Venue` serializes as `krx` or `nxt`. `QuoteSource` serializes as one string: the venue's form, or `consolidated`. Deserialization is not provided.

### Venues

- **CORE-TYPE-10**: `Venue` is `Krx` or `Nxt`.
- **CORE-TYPE-11**: `QuoteSource` is either one venue (`Venue(Venue)`) or several venues combined (`Consolidated`). The default is `Venue(Venue::Krx)` (ADR-0004).
- **CORE-TYPE-12**: `QuoteSource` has no value that corresponds to smart order routing (SOR). Order routing and the quote source are different types.
- **CORE-TYPE-13**: `Venue` can be ordered (`Ord`). The order is the declaration order and carries no meaning. It exists so that `Venue` can be used as a map key.

### Order routing

- **CORE-TYPE-50**: `Routing` is where an order is sent. It is either a specific venue (`Venue(Venue)`) or left to the broker's smart order routing (`Smart`) (ADR-0004). `From<Venue>` is implemented.
- **CORE-TYPE-51**: The default of `Routing` is `Venue(Venue::Krx)`. Smart order routing must be requested explicitly by the user.
- **CORE-TYPE-52**: `Routing` is `Clone`, `Copy`, `Debug`, `PartialEq`, `Eq` and `Hash`, and is `#[non_exhaustive]`. It is a different type from `QuoteSource` and the two do not convert into each other (CORE-TYPE-12).
- **CORE-TYPE-53**: `Routing` serializes as one string: the venue's form (CORE-TYPE-9), or `smart`. Deserialization is not provided.

### Decimal types

- **CORE-TYPE-20**: The values of the five types are stored exactly as decimal numbers. They never pass through floating point.
- **CORE-TYPE-21**: `Price` and `Quantity` accept only values from 0 to 100 trillion (10¹⁴) inclusive. A value outside the range is an `InvalidRequest` error.
- **CORE-TYPE-22**: `Amount`, `PriceChange` and `Percent` accept every decimal number, so creating one from a `Decimal` cannot fail (`new` returns the value directly). All five types store negative zero (`-0`) as 0, so it is never printed as `-0`; `Price` and `Quantity` do not reject negative zero either.
- **CORE-TYPE-23**: Parsing from a string accepts only a notation made of a sign (`-` only), digits and a single decimal point. An empty string, whitespace, `+`, exponent notation, digit separators and a notation that is only a decimal point are `InvalidRequest` errors.
- **CORE-TYPE-24**: A notation with more than 28 decimal places is not rounded; it is rejected with an `InvalidRequest` error.
- **CORE-TYPE-25**: There is no way to create these types from `f64` or `f32`.
- **CORE-TYPE-26**: `Display` prints the value in decimal notation. The number of decimal places received is preserved (`178311.97`, `3.90`).
- **CORE-TYPE-27**: Two values are compared by numeric magnitude. `3.9` and `3.90` are equal.
- **CORE-TYPE-28**: Serialization produces a string, not a JSON number. Deserialization accepts only a string and follows CORE-TYPE-23.
- **CORE-TYPE-29**: `rust_decimal::Decimal` appears in the public API only in `new`, `as_decimal`, `TryFrom<Decimal>` and `From<Decimal>` (ADR-0005). It is re-exported as `hoga_core::rust_decimal` so that users can use the same version of `rust_decimal`.

### Arithmetic

- **CORE-TYPE-30**: `Price × Quantity` is an `Amount`. It does not overflow, thanks to the range in CORE-TYPE-21. When the product has more than 28 significant digits it is rounded by the rules of `Decimal`.
- **CORE-TYPE-31**: `Price - Price` is a `PriceChange`. The result can be negative.
- **CORE-TYPE-32**: Operations that have no meaning are not defined. `Price + Quantity`, `Price + Price` and `Quantity × Quantity` do not compile.
- **CORE-TYPE-33**: Addition and subtraction of `Amount` are done with `checked_add` and `checked_sub`, which return `None` on overflow. No panicking operators are provided.
- **CORE-TYPE-34**: Addition and subtraction of `Price` and `Quantity` are also done with `checked_add` and `checked_sub`, which return `None` when the result is outside the range in CORE-TYPE-21 (including negative results).

### Account numbers

- **CORE-TYPE-40**: `AccountId::new` accepts a string of ASCII digits and hyphens (`-`). There must be 8 to 20 digits, and hyphens may appear only one at a time, between digits. Otherwise it returns an `InvalidRequest` error. The digit count and structure that differ by broker are checked by the broker crate.
- **CORE-TYPE-41**: Hyphens are notation only. `12345678-01` and `1234567801` are the same account and have the same hash. `expose` returns the digits only, without hyphens.
- **CORE-TYPE-42**: `Debug` and `Display` show only the last four digits and mask the rest with `****` (ADR-0011). The length of the masked part does not depend on the length of the number. The full number is available only through `expose`.
- **CORE-TYPE-43**: `AccountId` is not serializable. This keeps the full number from being written to a configuration file or a log by accident.
- **CORE-TYPE-44**: Error messages do not contain the value received.
- **CORE-TYPE-45**: `AccountId` is `Clone`, `Eq`, `Hash` and `Ord`, and can be used as a map key. `FromStr` is the same as `new`.

## Errors

| Situation | Kind |
|---|---|
| The symbol code is malformed | `InvalidRequest` |
| The account number is malformed | `InvalidRequest` |
| The number is malformed or out of range | `InvalidRequest` |

Error messages do not contain the value received. This keeps a value such as an account number, passed in by mistake, out of the logs.

When converting a broker's response to these types fails, the broker crate turns the failure into a `Decode` error.

## Edge cases

- **Length of the symbol code**: Domestic stocks have 6 characters and ETNs have 7, with a leading `Q`. Twelve characters is an upper bound with headroom; it will be revisited when overseas stocks are handled.
- **Symbols that do not exist**: `Symbol` checks the format only. Whether a symbol actually exists can be learned only by asking the broker.
- **Zero**: A price of 0 and a quantity of 0 can be created. Brokers send 0 in some cases, such as the open before the market opens.
- **Masking of account numbers**: Two accounts whose last four digits are the same cannot be told apart in the output. At Korea Investment & Securities (KIS) the last two digits are the product code, so accounts under the same 8-digit account number (`CANO`) with different products are distinguishable, and accounts that differ only in the first six digits are not. A program that uses such accounts together records its own alias alongside.
- **Unit of `Percent`**: The value is a percentage. `3.91` is 3.91%, not 0.0391. It holds the notation the broker sends, unchanged.

## Verification

Requirements verified by code review: CORE-TYPE-12. The absence of something cannot be shown by a test.

What must not compile (CORE-TYPE-7, 25, 32, 43) is checked with `compile_fail` examples in the public documentation.

## Open questions

- How markets of overseas stocks are distinguished (an open question of ADR-0004).
- Whether the upper bound of 100 trillion is enough for overseas products. It will be revisited when a currency with large prices is handled (for example index products denominated in Indonesian rupiah).
