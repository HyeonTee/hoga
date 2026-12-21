# ADR-0003: Split the common interface into capability traits

- Status: Accepted
- Date: 2026-12-17

## Context

Brokers differ in the features they offer. Some provide no realtime data, or its scope is unclear ([Toss Securities](../brokers/toss.md)), and some leave features out of paper trading. If every feature goes into one trait, unsupported methods can still be called, and that only shows up when they are called during market hours.

## Decision

The common interface is split into four traits.

| Trait | Contents |
|---|---|
| `MarketData` | Quote, order book, candle and symbol information queries |
| `Account` | Balance, position, order history and fill history queries |
| `Trading` | Place, amend and cancel orders |
| `Realtime` | Realtime trades, order book, and updates on your own orders |

- `Trading` holds only requests that change the state of the account. Order history and fill history are queries, so they go in `Account`. A client that does not implement `Trading` (live read-only, ADR-0006) can therefore still see its own orders and fills, and the trait boundary coincides with the boundary of "requests that must not be resent" (ADR-0007).
- A broker client implements only the traits it supports. Code that uses an unsupported feature does not compile.
- When only part of a trait is unsupported (a particular order type, a particular venue, a feature missing from paper trading), the call returns an `Unsupported` error before any network request is sent.
- So that callers can know what is `Unsupported` before calling, each client provides a way to query its supported scope as a value. This is built in v0.2, when the traits are extracted (ADR-0002).
- There is a convenience trait, `Broker`, for types that implement all four traits. `Broker` adds no methods.
- Trait methods are declared as `async fn`, and static dispatch is the default. The returned futures are `Send`.
- For callers that choose a broker at run time, each trait has a companion trait that can be used as `dyn` (for example `DynTrading`). The companion trait returns boxed futures and is implemented automatically for every type that implements the original trait. Only users of `dyn` pay the boxing cost.
- The traits are not sealed. Third parties can implement other brokers.
- Live order permission is expressed the same way. A client without the permission does not implement `Trading` (ADR-0006).

## Alternatives considered

- **One trait and run-time errors**: the simplest, but support is not visible at compile time.
- **One trait and a capability query method**: callers can check before calling, but nothing forces them to. This approach is used only as a supplement, for the finer differences within a trait.
- **Putting the order history query in `Trading`**: placing an order and checking its result sit in one trait, but a client without order permission cannot see its own orders, and `Trading` ends up mixing requests that may be retried with requests that may not.
- **One trait per method**: precise, but the bounds in strategy code grow long.
- **Every method returns a boxed future**: one trait covers `dyn` as well, but users for whom static dispatch is enough pay an allocation on every call.
- **Sealing the traits**: methods can be added freely, but third parties cannot implement brokers that hoga does not cover.

## Consequences

- Strategy code asks only for the traits it needs, so a program that only queries also works with a broker that has no realtime data.
- When a feature spans two traits, someone has to judge where it belongs. The test is "if a broker did not support this feature, what else would be missing along with it?".
- Adding a method to a trait breaks external implementations. Added methods get a default implementation (returning `Unsupported`).

## Open questions

- **Splitting `Realtime` further**: the market data stream and the updates on your own orders may differ in authentication and connection. If a broker is found to offer only one of the two, the trait is split.
