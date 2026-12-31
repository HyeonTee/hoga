# Specs

A spec states how a feature must behave, and is written before the implementation. Specs are the reference for both the implementation and the tests.

## Rules

1. Public behaviour starts with a spec. Behaviour that is not in a spec is not implemented.
2. A change in behaviour updates the spec in the same commit.
3. Every requirement has an identifier (for example `KIS-AUTH-3`). A test names the identifier it verifies in its name or in a comment.
4. Requirements are written so that they can be checked. State a condition and a result instead of words like "fast" or "appropriately".
5. Specs do not give reasons; they link to an ADR. For broker facts they link to `docs/brokers/`.
6. Identifiers are never reused. When a requirement is removed, its identifier goes with it.

## File names

Files are named `broker-feature.md` (for example `kis-auth.md`, `kis-realtime.md`). Specs that do not depend on a broker are named `core-feature.md` (for example `core-rate-limiter.md`). Specs of what the broker crates share below their public API (`hoga-transport`) are named `transport-feature.md`. The specs of the fake broker for tests (`hoga-test`) are named `test-feature.md`.

## Template

```markdown
# Feature name

- Status: Draft | Accepted | Implemented
- Related ADRs: ADR-NNNN
- Broker facts: docs/brokers/...

## Scope

What this spec covers and what it does not cover.

## Public API

A sketch of the type and function signatures.

## Requirements

- **XXX-1**: Given this condition, the result is this.
- **XXX-2**: ...

## Errors

Which error kind is returned in which situation.

## Edge cases

Empty input, limits, time boundaries, concurrent calls, cancellation.

## Open questions

What must be answered before implementation. This section must be empty when the status is `Accepted`.
```

## Specs

| Spec | Status |
|---|---|
| [kis-auth.md](kis-auth.md) | Draft |
| [kis-http.md](kis-http.md) | Draft |
| [kis-client.md](kis-client.md) | Draft |
| [kis-quote.md](kis-quote.md) | Draft |
| [kis-order-book.md](kis-order-book.md) | Draft |
| [kis-candle.md](kis-candle.md) | Draft |
| [kis-realtime.md](kis-realtime.md) | Draft |
| [kis-buying-power.md](kis-buying-power.md) | Draft |
| [kis-calendar.md](kis-calendar.md) | Draft |
| [kis-raw.md](kis-raw.md) | Draft |
| [kis-symbols.md](kis-symbols.md) | Draft |
| [kis-serde.md](kis-serde.md) | Draft |
| [core-types.md](core-types.md) | Draft |
| [core-rate-limiter.md](core-rate-limiter.md) | Draft |
| [core-portfolio.md](core-portfolio.md) | Implemented |
| [core-order.md](core-order.md) | Implemented |
| [core-symbols.md](core-symbols.md) | Implemented |
| [core-traits.md](core-traits.md) | Implemented |
| [core-support.md](core-support.md) | Implemented |
| [hoga-crate.md](hoga-crate.md) | Implemented |
| [test-fake.md](test-fake.md) | Implemented |
| [kis-portfolio.md](kis-portfolio.md) | Draft |
| [kis-order.md](kis-order.md) | Draft |
| [kis-account.md](kis-account.md) | Draft |
| [kis-traits.md](kis-traits.md) | Draft |
| [kiwoom-auth.md](kiwoom-auth.md) | Draft |
| [kiwoom-http.md](kiwoom-http.md) | Draft |
| [kiwoom-client.md](kiwoom-client.md) | Draft |
| [kiwoom-account.md](kiwoom-account.md) | Draft |
| [kiwoom-traits.md](kiwoom-traits.md) | Draft |
| [kiwoom-raw.md](kiwoom-raw.md) | Draft |
| [kiwoom-quote.md](kiwoom-quote.md) | Draft |
| [kiwoom-order-book.md](kiwoom-order-book.md) | Draft |
| [kiwoom-candle.md](kiwoom-candle.md) | Draft |
| [kiwoom-buying-power.md](kiwoom-buying-power.md) | Draft |
| [kiwoom-portfolio.md](kiwoom-portfolio.md) | Draft |
| [kiwoom-order.md](kiwoom-order.md) | Draft |
| [kiwoom-realtime.md](kiwoom-realtime.md) | Draft |
| [kiwoom-symbols.md](kiwoom-symbols.md) | Draft |
| [toss-auth.md](toss-auth.md) | Draft |
| [toss-client.md](toss-client.md) | Draft |
| [toss-http.md](toss-http.md) | Draft |
| [toss-account.md](toss-account.md) | Draft |
| [toss-quote.md](toss-quote.md) | Draft |
| [toss-order-book.md](toss-order-book.md) | Draft |
| [toss-candle.md](toss-candle.md) | Draft |
| [toss-symbols.md](toss-symbols.md) | Draft |
| [toss-portfolio.md](toss-portfolio.md) | Draft |
| [toss-buying-power.md](toss-buying-power.md) | Draft |
| [toss-order.md](toss-order.md) | Draft |
| [toss-realtime.md](toss-realtime.md) | Draft |
| [toss-raw.md](toss-raw.md) | Implemented |
| [toss-traits.md](toss-traits.md) | Draft |
| [core-token-store.md](core-token-store.md) | Implemented |
| [core-mode.md](core-mode.md) | Implemented |
| [core-error.md](core-error.md) | Implemented |
| [core-retry.md](core-retry.md) | Implemented |
| [core-realtime.md](core-realtime.md) | Implemented |
| [core-market.md](core-market.md) | Implemented |
| [transport-auth.md](transport-auth.md) | Implemented |
| [transport-http.md](transport-http.md) | Implemented |
| [transport-realtime.md](transport-realtime.md) | Implemented |
