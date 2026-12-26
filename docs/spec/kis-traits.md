# KIS and the common interface

- Status: Draft
- Related ADRs: ADR-0002, ADR-0003, ADR-0006, ADR-0018
- Related specs: [core-traits](core-traits.md), [kis-account](kis-account.md), [kis-realtime](kis-realtime.md), [kis-symbols](kis-symbols.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-TRAIT-1~7 |
| Not implemented | Asking a client what it supports before calling (ADR-0003). The market calendar, which is not in the common interface |

## Scope

Covers which values of `hoga-kis` implement which trait of the common interface ([core-traits](core-traits.md)). What each call does is covered by the spec of the query.

## Public API

```rust
impl<M: Mode> MarketData for Kis<M>;
impl<M: Mode> MarketData for KisAccount<M>;
impl<M: Mode> Account for KisAccount<M>;
impl<M: OrdersAllowed> Trading for KisAccount<M>;
impl RealtimeMarketData for Realtime;
impl RealtimeOrders for KisOrders;
```

`hoga-kis` re-exports the traits and their `dyn` companions.

## Requirements

- **KIS-TRAIT-1**: `Kis<M>` implements `MarketData` for every mode. `KisAccount<M>` implements `MarketData` and `Account` for every mode, and `Trading` for the modes that may place orders (`Paper`, `LiveTrading`), so a handle of those modes is a `Broker`. `Realtime` implements `RealtimeMarketData`, and `KisOrders` implements `RealtimeOrders`.
- **KIS-TRAIT-2**: `KisAccount` serves `MarketData` through the client it came from: each call sends what the same call on `Kis` sends. One key reaches several accounts, so `Kis` stands for no account and the handle is the value that is a whole broker.
- **KIS-TRAIT-3**: `MarketData::symbols` is `Kis::symbols`. Built without the `symbols` feature, it returns an `Unsupported` error without sending anything (ADR-0018).
- **KIS-TRAIT-4**: Every other trait method calls the inherent method of the same name with the same arguments, so it sends the same requests and returns the same result or error.
- **KIS-TRAIT-5**: A client and a handle can be used as `dyn` companions: a `Box<dyn DynBroker>` made from a handle and an `Arc<dyn DynMarketData>` made from a client send what the direct call sends.
- **KIS-TRAIT-6**: Through the realtime traits a call makes the same checks and subscriptions as the method of `Realtime` or `KisOrders`.
- **KIS-TRAIT-7**: What a value cannot do, it does not implement. `Kis` is not an `Account`, a `Trading` or a `Broker`; `KisAccount<LiveReadOnly>` is not a `Trading`; `Realtime` is not a `RealtimeOrders`, because order updates need the HTS ID. Code that asks for one of these does not compile.

## Edge cases

- **Market data inherent methods on the handle**: there are none. On a handle, market data is called through the trait or through `client()`.
- **The market calendar**: `market_days` stays an inherent method of `Kis` in the live modes. It is not in the common interface.

## Verification

Each requirement is checked by a test named `kis_trait_N_…` in `crates/hoga-kis/src/traits/tests.rs` (`kis_trait_6` in `crates/hoga-kis/src/realtime/tests.rs`). The test of KIS-TRAIT-3 for a build without the feature runs with `--no-default-features`. What must not compile (KIS-TRAIT-7) is checked with `compile_fail` examples in the documentation of `KisAccount` and `KisOrders`.
