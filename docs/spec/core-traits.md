# Common interface

- Status: Implemented
- Related ADRs: ADR-0002, ADR-0003, ADR-0006, ADR-0007, ADR-0022
- Related specs: [core-market](core-market.md), [core-portfolio](core-portfolio.md), [core-order](core-order.md), [core-symbols](core-symbols.md), [core-realtime](core-realtime.md), [core-support](core-support.md), [kis-traits](kis-traits.md), [kiwoom-traits](kiwoom-traits.md)

## Scope

Covers the traits a broker client implements so that one piece of code runs against any broker: `MarketData`, `Account`, `Trading`, `Broker`, `RealtimeMarketData` and `RealtimeOrders`, and their companions for `dyn`. They are defined in `hoga-core`, and every broker crate re-exports them.

Which values of a broker crate implement which trait is covered by that broker's traits spec. What each method does at a broker is covered by the spec of the query. Asking a client what it supports before calling (ADR-0003) is not covered here.

## Public API

```rust
pub trait MarketData: Send + Sync {
    async fn quote_on(&self, symbol: Symbol, source: impl Into<QuoteSource> + Send) -> Result<Quote>;
    async fn order_book_on(&self, symbol: Symbol, source: impl Into<QuoteSource> + Send) -> Result<OrderBook>;
    async fn candles_on(&self, symbol: Symbol, source: impl Into<QuoteSource> + Send,
                        period: CandlePeriod, dates: RangeInclusive<Date>) -> Result<Vec<Candle>>;
    async fn minute_candles_on(&self, symbol: Symbol, source: impl Into<QuoteSource> + Send,
                               date: Date) -> Result<Vec<MinuteCandle>>;
    async fn symbols(&self) -> Result<Vec<ListedSymbol>>;
    fn market_data_support(&self) -> MarketDataSupport;      // provided: everything

    // Provided: the same from the broker's default source.
    async fn quote(&self, symbol: Symbol) -> Result<Quote>;
    async fn order_book(&self, symbol: Symbol) -> Result<OrderBook>;
    async fn candles(&self, symbol: Symbol, period: CandlePeriod, dates: RangeInclusive<Date>) -> Result<Vec<Candle>>;
    async fn minute_candles(&self, symbol: Symbol, date: Date) -> Result<Vec<MinuteCandle>>;
}

pub trait Account: Send + Sync {
    async fn portfolio(&self) -> Result<Portfolio>;
    async fn buying_power(&self, symbol: Symbol, order_type: OrderType) -> Result<BuyingPower>;
    async fn orders(&self) -> Result<Vec<OrderRecord>>;
    async fn find_orders(&self, order: &Order, since: Timestamp) -> Result<Vec<OrderRecord>>;
}

pub trait Trading: Send + Sync {
    async fn place(&self, order: &Order) -> Result<OrderRef>;
    async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef>;
    async fn cancel(&self, order: &OrderRef) -> Result<()>;
    fn trading_support(&self) -> TradingSupport;             // provided: everything
}

pub trait Broker: MarketData + Account + Trading {}          // implemented for every such type

pub trait RealtimeMarketData: Send + Sync {
    async fn trades_on(&self, symbols: &[Symbol], source: impl Into<QuoteSource> + Send) -> Result<Subscription<Trade>>;
    async fn order_books_on(&self, symbols: &[Symbol], source: impl Into<QuoteSource> + Send) -> Result<Subscription<OrderBook>>;

    // Provided: the same from the broker's default source.
    async fn trades(&self, symbols: &[Symbol]) -> Result<Subscription<Trade>>;
    async fn order_books(&self, symbols: &[Symbol]) -> Result<Subscription<OrderBook>>;
    // Provided: KRX.
    fn default_source(&self) -> QuoteSource;
}

pub trait RealtimeOrders: Send + Sync {
    async fn order_updates(&self) -> Result<Subscription<OrderUpdate>>;
}

// Companions for `dyn`. Each has one `dyn_<name>` method per required method of its trait,
// taking a `QuoteSource` and returning a `BoxFuture`.
pub trait DynMarketData: Send + Sync { /* dyn_quote_on, ... */ }
pub trait DynAccount: Send + Sync { /* ... */ }
pub trait DynTrading: Send + Sync { /* ... */ }
pub trait DynBroker: DynMarketData + DynAccount + DynTrading {}
pub trait DynRealtimeMarketData: Send + Sync { /* ... */ }
pub trait DynRealtimeOrders: Send + Sync { /* ... */ }
```

The methods are written here as `async fn`. In the source each is a `fn` that returns `impl Future<Output = …> + Send`, which is what lets the trait promise that the future is `Send`; an implementation writes `async fn`.

## Requirements

- **CORE-TRAIT-1**: Each trait method passes its arguments on unchanged. No method takes an account: the value that implements `Account`, `Trading` or `RealtimeOrders` stands for one (ADR-0003).
- **CORE-TRAIT-2**: The short forms (`quote`, `order_book`, `candles`, `minute_candles`, `trades`, `order_books`) are provided methods that call the `_on` form with the broker's default source (ADR-0022): `market_data_support().default_source()` for the queries, and `RealtimeMarketData::default_source()` for the subscriptions. Both are KRX unless the implementation says otherwise. An implementation writes the `_on` forms and `symbols`.
- **CORE-TRAIT-3**: `Broker` has no methods and is implemented for every type that implements `MarketData`, `Account` and `Trading`, sized or not. The realtime traits are not part of it.
- **CORE-TRAIT-4**: `&T`, `Box<T>` and `Arc<T>` implement a trait when `T` does, by calling `T`. `T` may be unsized.
- **CORE-TRAIT-5**: Every type that implements a trait implements its `dyn` companion, and `dyn DynMarketData`, `dyn DynAccount`, `dyn DynTrading`, `dyn DynBroker`, `dyn DynRealtimeMarketData` and `dyn DynRealtimeOrders` implement the traits they stand for. With CORE-TRAIT-4, a `Box<dyn DynBroker>` or an `Arc<dyn DynBroker>` is a `Broker`, so code written against the traits takes a broker chosen at run time. The methods of a companion are named `dyn_<name>`, so having a trait and its companion in scope makes no call ambiguous. A call through a companion allocates one boxed future; a call on a concrete type allocates none.
- **CORE-TRAIT-6**: Every future a trait method returns is `Send`, and every trait requires `Send + Sync` of its implementor, so a broker can be shared between tasks and its calls can be spawned. The `dyn` companions are `Send + Sync` too.
- **CORE-TRAIT-7**: A value that does not implement a trait cannot be used where the trait is asked for: code that passes a type implementing only `MarketData` where `Trading` is wanted does not compile. Support is not checked at run time.
- **CORE-TRAIT-8**: The traits are not sealed. A type outside hoga can implement them.
- **CORE-TRAIT-9**: `MarketData::market_data_support` and `Trading::trading_support` return what the client supports within the trait ([core-support](core-support.md)). They are provided methods that answer `all()`, so an implementation that says nothing is taken to support every argument. A call with an argument its client answers false for returns an `Unsupported` error before anything is sent.
- **CORE-TRAIT-10**: `&T`, `Box<T>`, `Arc<T>` and the `dyn` companions return the supported scope of the value they stand for, not the provided answer. The companions have `dyn_market_data_support` and `dyn_trading_support` for this.
- **CORE-TRAIT-11**: Through `&T`, `Box<T>`, `Arc<T>` and the `dyn` companions the short forms use the default source of the value they stand for. `DynRealtimeMarketData` has `dyn_default_source` for this.

## Edge cases

- **Part of a trait is unsupported**: a broker that cannot serve a quote source, a period, an order type or a venue returns an `Unsupported` error before sending anything. Each broker's spec says which.
- **A provided method overridden**: an implementation may override a short form. A call through a `dyn` companion reaches the `_on` form directly, so an override must not behave differently from it.
- **A method added later**: it gets a default body that returns `Unsupported`, so implementations outside hoga keep compiling (ADR-0003).
- **Inherent methods of the same name**: the broker crates keep them (ADR-0002). A call on a concrete client reaches the inherent method, which is what the trait method calls, so both do the same thing.

## Verification

Each requirement is checked by a test named `core_trait_N_…` in `crates/hoga-core/src/traits/tests.rs`, against a broker that answers every call with an error naming the method and its arguments. What must not compile (CORE-TRAIT-7) is checked with a `compile_fail` example in the documentation of `Trading`.

Requirements verified by code review: CORE-TRAIT-8. It holds because no trait has a private supertrait or a method that cannot be named; the test broker, which is outside the module, implements all of them.
