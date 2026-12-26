# Kiwoom and the common interface

- Status: Draft
- Related ADRs: ADR-0002, ADR-0003, ADR-0006
- Related specs: [core-traits](core-traits.md), [kiwoom-client](kiwoom-client.md), [kiwoom-realtime](kiwoom-realtime.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-TRAIT-1~6 |

## Scope

Covers which values of `hoga-kiwoom` implement which trait of the common interface ([core-traits](core-traits.md)). What each call does is covered by the spec of the query.

## Public API

```rust
impl<M: Mode> MarketData for Kiwoom<M>;
impl<M: Mode> Account for Kiwoom<M>;
impl<M: OrdersAllowed> Trading for Kiwoom<M>;
impl RealtimeMarketData for Realtime;
impl RealtimeOrders for Realtime;
```

`hoga-kiwoom` re-exports the traits and their `dyn` companions.

## Requirements

- **KIWOOM-TRAIT-1**: `Kiwoom<M>` implements `MarketData` and `Account` for every mode, and `Trading` for the modes that may place orders (`Paper`, `LiveTrading`), so a client of those modes is a `Broker`. A key of Kiwoom Securities belongs to one account, so the client stands for it. `Realtime` implements `RealtimeMarketData` and `RealtimeOrders`.
- **KIWOOM-TRAIT-2**: Every trait method calls the inherent method of the same name with the same arguments, so it sends the same requests and returns the same result or error.
- **KIWOOM-TRAIT-3**: A client can be used as a `dyn` companion: a `Box<dyn DynBroker>` made from it sends what the direct call sends.
- **KIWOOM-TRAIT-4**: Through the realtime traits a call makes the same checks and subscriptions as the method of `Realtime`.
- **KIWOOM-TRAIT-5**: `Kiwoom<LiveReadOnly>` is not a `Trading` and so not a `Broker`. Code that asks for one does not compile.
- **KIWOOM-TRAIT-6**: `Kiwoom::market_data_support` answers true for KRX, NXT and the consolidated feed, for the day, week, month and year periods and for the list of symbols. `Kiwoom::trading_support` answers true for limit and market orders and for the KRX, NXT and smart routings. Both are the same in every mode: no refusal by routing, quote source or order type has been measured on Kiwoom's servers ([broker facts](../brokers/kiwoom.md)). The trait methods return the same values.

## Verification

Each requirement is checked by a test named `kiwoom_trait_N_…` in `crates/hoga-kiwoom/src/traits/tests.rs` (`kiwoom_trait_4` in `crates/hoga-kiwoom/src/realtime/tests.rs`). What must not compile (KIWOOM-TRAIT-5) is checked with a `compile_fail` example in the documentation of `Kiwoom`.
