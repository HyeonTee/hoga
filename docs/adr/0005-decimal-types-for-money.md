# ADR-0005: Represent price, quantity and amount as decimal newtypes

- Status: Accepted
- Date: 2026-12-17

## Context

Floating point cannot represent decimal fractions exactly. An error in a price comparison, a tick size calculation or a sum of amounts sends an order out at the wrong price. Prices and quantities of Korean stocks are integers, but overseas stocks use fractional prices, and fractional quantities are traded as well. Also, if a single `f64` represents both price and quantity, the compiler cannot catch arguments passed in the wrong order.

## Decision

- Price is `Price`, quantity is `Quantity` and amount is `Amount`: three distinct types.
- The internal representation of all three is `rust_decimal::Decimal`.
- `Decimal` appears in the public API only in conversions to and from the newtypes (`Price::as_decimal()`, `Price::try_from(Decimal)` and so on). Function arguments and return values always use the newtypes.
- Numeric strings in broker responses are converted straight to the decimal types, without passing through floating point.
- There is no implicit conversion from `f64` (`From<f64>`). Construction from integers and from strings is provided.
- Only operations that have a meaning are defined. `Price × Quantity = Amount` works; `Price + Quantity` does not compile.
- Values serialize as strings, not numbers. This keeps tools that read JSON numbers as floating point from changing the value. Serialization uses `serde`, and `serde`'s `Serialize` and `Deserialize` appear in the public API. `serde` is the de facto standard of the Rust ecosystem, so it is not put behind a feature flag.
- Negative zero is stored as zero, so that it is never printed as `-0` or rejected as a price.
- Negative prices and negative quantities are rejected at construction. Amounts that can be negative, such as profit and loss, are expressed as `Amount`.
- A price difference (such as the change from the previous close) is a separate signed type, `PriceChange`. The result of `Price - Price` is a `PriceChange`.
- hoga does not block an order by checking whether its price fits the tick size. Tick size rules change and differ by product. The broker rejects a price that does not fit, and that is classified as `OrderRejected`.
- A function that rounds a price to the tick size is provided as an opt-in feature. The documentation states the effective date of the rule table that function uses.

## Alternatives considered

- **`f64`**: the most convenient, but it has the error problem described above.
- **Integers (`i64`, in won)**: enough for Korean stocks and the fastest, but it breaks on overseas stocks and fractional quantities.
- **Our own fixed-point type**: no dependency, but it means rebuilding a proven implementation.
- **Exposing `Decimal` as it is**: no newtypes, which is simple, but nothing stops price and quantity being mixed up.
- **Hiding `Decimal` and providing only integer and string conversions**: the internal representation can change freely, but users who want calculations hoga does not define (average price, rate of return) escape to `f64`, which defeats the purpose of this ADR.
- **Providing the `Decimal` conversions behind a feature flag**: the major version problem is contained inside the flag, but it creates a default state that is of little use without the flag, and more combinations to verify.
- **hoga rejects prices that do not fit the tick size**: it saves requests, but once hoga's rule table goes stale it blocks valid orders.

## Consequences

- `rust_decimal` becomes a dependency that appears in the public API. When that crate's major version goes up, hoga's major version must go up too. The crate has stayed on 1.x for a long time, so we consider this risk low. It is re-exported as `hoga_core::rust_decimal` so that users do not have to match versions (ADR-0016).
- Users can take a `Decimal` out and do calculations that hoga does not define, exactly.
- Arithmetic is slower than floating point. Next to the latency of a broker API this is negligible, and it is consistent with the README's "no ultra-low-latency guarantee".
- Users who need `f64` for statistics or indicators must convert explicitly.
