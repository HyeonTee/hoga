# ADR-0002: Build foundation types first, and extract common traits from two implementations

- Status: Accepted
- Date: 2026-12-17

## Context

hoga's value is that the same types and the same streams work whatever the broker. But a common interface drawn from a single broker absorbs that broker's particulars: its request units, code schemes, pagination and realtime subscription model. When the second broker is added, the interface either breaks or the new broker is forced into a shape that does not fit.

Not every common type carries this risk, though. The error model, secrets, decimal types, symbol and venue, the token store and the rate limiter have already been decided in other ADRs, independently of any broker. Deferring those as well would change every type path when the second broker is added, and in the meantime `hoga-kis` would become a temporary home for broker-neutral types.

## Decision

Common types are divided into two groups and handled differently.

**Foundation types are built in `hoga-core` now.** These are the types whose shape does not change when another broker is implemented.

- The error model (`Error`, `ErrorKind`, `BrokerError`; ADR-0010)
- Secrets and the account identifier (ADR-0011)
- Decimal types (`Price`, `Quantity`, `Amount`, `PriceChange`; ADR-0005)
- Symbol and venue (`Symbol`, `Venue`, `Routing`; ADR-0004)
- The token store (`TokenStore` and its default implementations; ADR-0008)
- The rate limiter (ADR-0009)
- Modes and environments (ADR-0006), and the retry policy for queries (ADR-0007)

**Trait signatures and response types are extracted after two brokers are implemented.** These are the things whose shape cannot be settled from a single broker.

- The capability traits (`MarketData`, `Account`, `Trading`, `RealtimeMarketData`, `RealtimeOrders`; ADR-0003)
- Response types (`Quote`, `Order`, `Balance`, candles, trades and so on) and order request types

1. v0.1 releases `hoga-core` and `hoga-kis`. Response types and methods live inside `hoga-kis`.
2. In v0.2, after `hoga-kiwoom` is implemented, the response types and methods that the two implementations actually share move up into `hoga-core` and become traits.
3. The public types of `hoga-kis` are designed to be broker-neutral from the start. The public API does not expose the TR codes, field names or string codes of Korea Investment & Securities (KIS). Broker-specific features go in a separate module (`raw`).
4. `hoga-core` contains no broker names, endpoints or error codes. Broker crates do not know about each other and depend only on `hoga-core`.

The crate layout and how users depend on the crates are decided in ADR-0016.

## Alternatives considered

- **Design the traits first**: the common interface is on show from the first release, but an unproven abstraction gets promised under SemVer.
- **Put everything, foundation types included, in `hoga-kis` and move it in v0.2**: v0.1 has a single crate, which is simple. But this defers types that are already decided, so it gains nothing, and every type path changes in v0.2.
- **Extract after three brokers are implemented**: the abstraction would be more accurate, but the period without a common interface is too long. The third and fourth brokers are used to validate the extracted interface.

## Consequences

- Going from v0.1 to v0.2, what changes is the path of the response types, the fields that become `Option` because not every broker supplies them, and how account methods of `hoga-kis` are called (on a value bound to an account, ADR-0003). Methods that the traits cover stay available as inherent methods too, so they can be called without importing a trait. The paths of the foundation types stay the same. This is before 1.0, so we accept it and provide a migration guide.
- v0.1 users use a KIS-only API with no common traits.
- The foundation types in `hoga-core` are subject to SemVer from v0.1. If the second broker reveals a part that does not fit, it is fixed together with the relevant ADR.
- The exact trait signatures are not settled before v0.2. What is decided before then is the direction.
