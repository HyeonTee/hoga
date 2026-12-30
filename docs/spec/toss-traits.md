# Toss and the common interface

- Status: Draft
- Related ADRs: ADR-0002, ADR-0003, ADR-0006, ADR-0022
- Related specs: [core-traits](core-traits.md), [core-support](core-support.md), [toss-client](toss-client.md), [toss-account](toss-account.md), [toss-realtime](toss-realtime.md)

## Requirement status

| Status | Requirements |
|---|---|
| Not implemented | TOSS-TRAIT-1~7 |

## Scope

Covers which values of `hoga-toss` implement which trait of the common interface ([core-traits](core-traits.md)), and what they report as their supported scope. What each call does is covered by the spec of the query.

## Public API

```rust
impl<M: Mode> MarketData for Toss<M>;
impl<M: Mode> MarketData for TossAccount<M>;
impl<M: Mode> Account for TossAccount<M>;
impl<M: OrdersAllowed> Trading for TossAccount<M>;
impl RealtimeMarketData for Realtime;
impl RealtimeOrders for TossOrders;
```

`hoga-toss` re-exports the traits and their `dyn` companions.

## Requirements

- **TOSS-TRAIT-1**: `Toss<M>` implements `MarketData` in both modes. `TossAccount<M>` implements `MarketData` and `Account` in both modes and `Trading` in `LiveTrading`, so an account handle of that mode is a `Broker`. `Realtime` implements `RealtimeMarketData` and `TossOrders` implements `RealtimeOrders`.
- **TOSS-TRAIT-2**: Every trait method calls the inherent method of the same name with the same arguments, so it sends the same requests and returns the same result or error. The market data methods of `TossAccount` call those of its client.
- **TOSS-TRAIT-3**: A client or an account handle can be used as a `dyn` companion: a `Box<dyn DynBroker>` made from an account handle sends what the direct call sends.
- **TOSS-TRAIT-4**: Through the realtime traits a call makes the same checks and subscriptions as the method of `Realtime` or `TossOrders`.
- **TOSS-TRAIT-5**: `TossAccount<LiveReadOnly>` is not a `Trading` and so not a `Broker`. Code that asks for one does not compile.
- **TOSS-TRAIT-6**: `market_data_support` answers true for the consolidated feed and false for KRX and NXT, true for the day period and false for week, month and year, and true for the list of symbols. `trading_support` answers true for limit and market orders, true for an order without a routing and for the smart routing, and false for an order that names a venue. Both are the same in both modes.
- **TOSS-TRAIT-7**: A trait method called without a quote source (`quote`, `order_book`, `candles`, `minute_candles`, `trades`, `order_books`) uses the consolidated feed, and an order without a routing goes by consolidated routing (ADR-0022).

## Verification

Each requirement is checked by a test named `toss_trait_N_…`. What must not compile (TOSS-TRAIT-5) is checked with a `compile_fail` example in the documentation of `TossAccount`.
