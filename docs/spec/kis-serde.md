# KIS serialization

- Status: Draft
- Related ADRs: ADR-0005, ADR-0011, ADR-0015
- Related specs: [core-types](core-types.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-SERDE-1~5 |
| Not implemented | Deserialization of these values |

## Scope

Covers:

- Writing the values that `hoga-kis` returns to a `serde` format, for example to record market data as JSON

Does not cover:

- Reading them back. A value read from outside would skip the checks made when the broker's response was decoded.
- The serialized form of symbols, venues and decimal types. [core-types](core-types.md) covers it (CORE-TYPE-8, 9, 28).
- The format KIS uses on the wire.

## Public API

`serde::Serialize` is implemented for:

- `Quote`, `OrderBook`, `Level`
- `Candle`, `MinuteCandle`, `CandlePeriod`
- `Portfolio`, `Balance`, `Position`, `BuyingPower`, `MarketDay`
- `Trade`, `Update<T>` when `T` is serializable, `Gap`, `OrderEvent`
- `Side`, `OrderKind`, `OrderRef`, `OrderRecord`
- `ListedSymbol`, `Listing`, `SecurityKind` (with the `symbols` feature; [kis-symbols](kis-symbols.md), KIS-SYMBOL-11)

There is no feature flag: `serde` is already a dependency of the crate (ADR-0005).

## Requirements

- **KIS-SERDE-1**: A struct serializes as a map whose keys are its field names, in declaration order. Symbols, venues and decimal values inside it take the forms of CORE-TYPE-8, 9 and 28.
- **KIS-SERDE-2**: A `Timestamp` serializes as RFC 3339 text in UTC (`2026-12-22T00:30:05Z`), and a `Date` as `YYYY-MM-DD` (ADR-0015).
- **KIS-SERDE-3**: An enum without data (`Side`, `OrderKind`, `CandlePeriod`) serializes as the snake_case name of its variant (`buy`, `amend`, `day`).
- **KIS-SERDE-4**: A value that holds an account number does not implement `Serialize`: `OrderUpdate` (ADR-0011, CORE-ORDER-15). Code that serializes one through this crate does not compile. `Portfolio`, `OrderRef` and `OrderRecord` were among them until they stopped holding the account number ([core-portfolio](core-portfolio.md), KIS-ORDER-20).
- **KIS-SERDE-5**: An enum with data (`Update`, `Gap`, `OrderEvent`) serializes a variant with data as a map with one key, the snake_case name of the variant, and a variant without data as that name alone (`{"data": …}`, `{"gap": "reconnected"}`, `{"dropped": {"count": 3}}`, `"rejected"`).

## Errors

Serialization itself does not fail. An error can come only from the format or the writer the caller chose.

## Edge cases

- **Formats without nesting**: A format such as CSV cannot hold a nested value. `Quote`, `Candle`, `MinuteCandle`, `Trade`, `Position`, `Balance`, `BuyingPower`, `MarketDay` and `Level` are flat; `OrderBook`, `Update` and `OrderEvent` are not.
- **Absent values**: An `Option` that is `None` serializes as the format's null (`price` of an accepted market order).

## Verification

What must not compile (KIS-SERDE-4) is checked with a `compile_fail` example in the public documentation.

## Open questions

- Whether to provide a serialized form of the values that hold an account number, with the number masked or left out.
