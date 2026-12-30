//! Tests for the common interface. `core_trait_N` in a name points at `CORE-TRAIT-N` in
//! `core-traits.md`.
//!
//! The broker here answers every call with an error that names the method and what it was
//! given, so a test can tell which method a call reached without building a response.

use std::str::FromStr;

use jiff::civil::date;

use super::*;
use crate::{Error, ErrorKind, Quantity};

struct Echo;

fn called<T>(what: String) -> Result<T> {
    Err(Error::new(ErrorKind::Unsupported, what))
}

impl MarketData for Echo {
    async fn quote_on(&self, _: Symbol, source: impl Into<QuoteSource> + Send) -> Result<Quote> {
        called(format!("quote {:?}", source.into()))
    }

    async fn order_book_on(
        &self,
        _: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> Result<OrderBook> {
        called(format!("order_book {:?}", source.into()))
    }

    async fn candles_on(
        &self,
        _: Symbol,
        source: impl Into<QuoteSource> + Send,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>> {
        called(format!(
            "candles {:?} {period:?} {}..={}",
            source.into(),
            dates.start(),
            dates.end()
        ))
    }

    async fn minute_candles_on(
        &self,
        _: Symbol,
        source: impl Into<QuoteSource> + Send,
        date: Date,
    ) -> Result<Vec<MinuteCandle>> {
        called(format!("minute_candles {:?} {date}", source.into()))
    }

    async fn symbols(&self) -> Result<Vec<ListedSymbol>> {
        called("symbols".to_owned())
    }

    fn market_data_support(&self) -> MarketDataSupport {
        narrow_market_data()
    }
}

impl Account for Echo {
    async fn portfolio(&self) -> Result<Portfolio> {
        called("portfolio".to_owned())
    }

    async fn buying_power(&self, _: Symbol, order_type: OrderType) -> Result<BuyingPower> {
        called(format!("buying_power {order_type:?}"))
    }

    async fn orders(&self) -> Result<Vec<OrderRecord>> {
        called("orders".to_owned())
    }

    async fn find_orders(&self, order: &Order, since: Timestamp) -> Result<Vec<OrderRecord>> {
        called(format!("find_orders {} {since}", order.quantity()))
    }
}

impl Trading for Echo {
    async fn place(&self, order: &Order) -> Result<OrderRef> {
        called(format!("place {}", order.quantity()))
    }

    async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef> {
        called(format!("amend {} {price}", order.number()))
    }

    async fn cancel(&self, order: &OrderRef) -> Result<()> {
        called(format!("cancel {}", order.number()))
    }

    fn trading_support(&self) -> TradingSupport {
        narrow_trading()
    }
}

/// What [`Echo`] says it supports: something that is neither everything nor nothing.
fn narrow_market_data() -> MarketDataSupport {
    MarketDataSupport::none().with_source(Venue::Nxt)
}

fn narrow_trading() -> TradingSupport {
    TradingSupport::none().with_market_orders()
}

/// A broker that says nothing about what it supports.
struct Silent;

impl MarketData for Silent {
    async fn quote_on(&self, _: Symbol, _: impl Into<QuoteSource> + Send) -> Result<Quote> {
        called(String::new())
    }

    async fn order_book_on(
        &self,
        _: Symbol,
        _: impl Into<QuoteSource> + Send,
    ) -> Result<OrderBook> {
        called(String::new())
    }

    async fn candles_on(
        &self,
        _: Symbol,
        _: impl Into<QuoteSource> + Send,
        _: CandlePeriod,
        _: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>> {
        called(String::new())
    }

    async fn minute_candles_on(
        &self,
        _: Symbol,
        _: impl Into<QuoteSource> + Send,
        _: Date,
    ) -> Result<Vec<MinuteCandle>> {
        called(String::new())
    }

    async fn symbols(&self) -> Result<Vec<ListedSymbol>> {
        called(String::new())
    }
}

impl Trading for Silent {
    async fn place(&self, _: &Order) -> Result<OrderRef> {
        called(String::new())
    }

    async fn amend(&self, _: &OrderRef, _: Price) -> Result<OrderRef> {
        called(String::new())
    }

    async fn cancel(&self, _: &OrderRef) -> Result<()> {
        called(String::new())
    }
}

impl RealtimeMarketData for Echo {
    async fn trades_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Subscription<Trade>> {
        called(format!("trades {} {:?}", symbols.len(), source.into()))
    }

    async fn order_books_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Subscription<OrderBook>> {
        called(format!("order_books {} {:?}", symbols.len(), source.into()))
    }
}

/// A broker whose default source is the consolidated feed. Every call goes on to [`Echo`].
struct Whole;

impl MarketData for Whole {
    async fn quote_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Quote> {
        Echo.quote_on(symbol, source).await
    }

    async fn order_book_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> Result<OrderBook> {
        Echo.order_book_on(symbol, source).await
    }

    async fn candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>> {
        Echo.candles_on(symbol, source, period, dates).await
    }

    async fn minute_candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
        date: Date,
    ) -> Result<Vec<MinuteCandle>> {
        Echo.minute_candles_on(symbol, source, date).await
    }

    async fn symbols(&self) -> Result<Vec<ListedSymbol>> {
        Echo.symbols().await
    }

    fn market_data_support(&self) -> MarketDataSupport {
        MarketDataSupport::none()
            .with_source(QuoteSource::Consolidated)
            .with_default_source(QuoteSource::Consolidated)
    }
}

impl RealtimeMarketData for Whole {
    async fn trades_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Subscription<Trade>> {
        Echo.trades_on(symbols, source).await
    }

    async fn order_books_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Subscription<OrderBook>> {
        Echo.order_books_on(symbols, source).await
    }

    fn default_source(&self) -> QuoteSource {
        QuoteSource::Consolidated
    }
}

impl RealtimeOrders for Echo {
    async fn order_updates(&self) -> Result<Subscription<OrderUpdate>> {
        called("order_updates".to_owned())
    }
}

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn order() -> Order {
    Order::buy(samsung(), Quantity::from_str("3").unwrap())
        .market()
        .unwrap()
}

fn reference() -> OrderRef {
    OrderRef::new(samsung(), "0000012345", crate::Routing::default()).unwrap()
}

/// What the call reached, as [`Echo`] reports it.
fn reached<T>(result: Result<T>) -> String {
    match result {
        Ok(_) => "a value".to_owned(),
        Err(error) => error.to_string(),
    }
}

/// Every method of the three client traits, called through `broker`.
async fn every_call(broker: &(impl Broker + ?Sized)) -> Vec<String> {
    let day = date(2026, 12, 24);
    vec![
        reached(broker.quote_on(samsung(), Venue::Nxt).await),
        reached(broker.quote(samsung()).await),
        reached(
            broker
                .order_book_on(samsung(), QuoteSource::Consolidated)
                .await,
        ),
        reached(broker.order_book(samsung()).await),
        reached(
            broker
                .candles_on(samsung(), Venue::Nxt, CandlePeriod::Week, day..=day)
                .await,
        ),
        reached(
            broker
                .candles(samsung(), CandlePeriod::Day, day..=day)
                .await,
        ),
        reached(broker.minute_candles_on(samsung(), Venue::Nxt, day).await),
        reached(broker.minute_candles(samsung(), day).await),
        reached(broker.symbols().await),
        reached(broker.portfolio().await),
        reached(broker.buying_power(samsung(), OrderType::Market).await),
        reached(broker.orders().await),
        reached(broker.find_orders(&order(), Timestamp::UNIX_EPOCH).await),
        reached(broker.place(&order()).await),
        reached(
            broker
                .amend(&reference(), Price::from_str("70000").unwrap())
                .await,
        ),
        reached(broker.cancel(&reference()).await),
    ]
}

fn expected() -> Vec<String> {
    [
        "quote Venue(Nxt)",
        "quote Venue(Krx)",
        "order_book Consolidated",
        "order_book Venue(Krx)",
        "candles Venue(Nxt) Week 2026-12-24..=2026-12-24",
        "candles Venue(Krx) Day 2026-12-24..=2026-12-24",
        "minute_candles Venue(Nxt) 2026-12-24",
        "minute_candles Venue(Krx) 2026-12-24",
        "symbols",
        "portfolio",
        "buying_power Market",
        "orders",
        "find_orders 3 1970-01-01T00:00:00Z",
        "place 3",
        "amend 0000012345 70000",
        "cancel 0000012345",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Every method of the two realtime traits, called through `realtime`.
async fn every_stream(
    realtime: &(impl RealtimeMarketData + RealtimeOrders + ?Sized),
) -> Vec<String> {
    let symbols = [samsung(), samsung()];
    vec![
        reached(realtime.trades_on(&symbols, Venue::Nxt).await),
        reached(realtime.trades(&symbols).await),
        reached(
            realtime
                .order_books_on(&symbols, QuoteSource::Consolidated)
                .await,
        ),
        reached(realtime.order_books(&symbols).await),
        reached(realtime.order_updates().await),
    ]
}

fn expected_streams() -> Vec<String> {
    [
        "trades 2 Venue(Nxt)",
        "trades 2 Venue(Krx)",
        "order_books 2 Consolidated",
        "order_books 2 Venue(Krx)",
        "order_updates",
    ]
    .map(str::to_owned)
    .to_vec()
}

#[tokio::test]
async fn core_trait_1_every_method_passes_on_what_it_was_given() {
    assert_eq!(every_call(&Echo).await, expected());
    assert_eq!(every_stream(&Echo).await, expected_streams());
}

#[tokio::test]
async fn core_trait_2_the_short_forms_ask_the_default_source() {
    // KRX, unless the broker says otherwise.
    let krx = "quote Venue(Krx)";
    assert_eq!(reached(Echo.quote(samsung()).await), krx);
    assert_eq!(reached(Echo.quote_on(samsung(), Venue::Krx).await), krx);
    assert_eq!(
        reached(Echo.trades(&[samsung()]).await),
        reached(Echo.trades_on(&[samsung()], Venue::Krx).await)
    );
    assert_eq!(Echo.default_source(), QuoteSource::Venue(Venue::Krx));

    let day = date(2026, 12, 30);
    assert_eq!(reached(Whole.quote(samsung()).await), "quote Consolidated");
    assert_eq!(
        reached(Whole.order_book(samsung()).await),
        "order_book Consolidated"
    );
    assert_eq!(
        reached(Whole.candles(samsung(), CandlePeriod::Day, day..=day).await),
        "candles Consolidated Day 2026-12-30..=2026-12-30"
    );
    assert_eq!(
        reached(Whole.minute_candles(samsung(), day).await),
        "minute_candles Consolidated 2026-12-30"
    );
    assert_eq!(
        reached(Whole.trades(&[samsung()]).await),
        "trades 1 Consolidated"
    );
    assert_eq!(
        reached(Whole.order_books(&[samsung()]).await),
        "order_books 1 Consolidated"
    );
}

#[tokio::test]
async fn core_trait_11_pointers_and_dyn_companions_ask_the_default_source_of_the_broker() {
    async fn books(realtime: impl RealtimeMarketData) -> (QuoteSource, String) {
        (
            realtime.default_source(),
            reached(realtime.order_books(&[samsung()]).await),
        )
    }
    let whole = (
        QuoteSource::Consolidated,
        "order_books 1 Consolidated".to_owned(),
    );

    let market: Box<dyn DynMarketData> = Box::new(Whole);
    assert_eq!(reached(market.quote(samsung()).await), "quote Consolidated");
    assert_eq!(
        reached(Arc::new(Whole).order_book(samsung()).await),
        "order_book Consolidated"
    );

    let realtime: Arc<dyn DynRealtimeMarketData> = Arc::new(Whole);
    assert_eq!(realtime.default_source(), QuoteSource::Consolidated);
    assert_eq!(
        reached(realtime.trades(&[samsung()]).await),
        "trades 1 Consolidated"
    );
    assert_eq!(books(&Whole).await, whole);
    assert_eq!(books(Box::new(Whole)).await, whole);
    assert_eq!(books(Arc::new(Whole)).await, whole);
    assert_eq!(books(realtime).await, whole);
}

#[test]
fn core_trait_3_a_type_with_the_three_client_traits_is_a_broker() {
    fn broker<T: Broker + ?Sized>() {}

    broker::<Echo>();
    broker::<dyn DynBroker>();
    broker::<Box<dyn DynBroker>>();
}

#[tokio::test]
async fn core_trait_4_a_pointer_to_a_broker_is_a_broker() {
    let boxed = Box::new(Echo);
    let shared = Arc::new(Echo);

    assert_eq!(every_call(&&Echo).await, expected());
    assert_eq!(every_call(&boxed).await, expected());
    assert_eq!(every_call(&shared).await, expected());
    assert_eq!(every_stream(&&Echo).await, expected_streams());
    assert_eq!(every_stream(&boxed).await, expected_streams());
    assert_eq!(every_stream(&shared).await, expected_streams());
}

#[tokio::test]
async fn core_trait_5_a_dyn_companion_is_used_like_any_broker() {
    let boxed: Box<dyn DynBroker> = Box::new(Echo);
    let shared: Arc<dyn DynBroker> = Arc::new(Echo);
    assert_eq!(every_call(&boxed).await, expected());
    assert_eq!(every_call(&shared).await, expected());
    assert_eq!(every_call(&*boxed).await, expected());

    let market: Box<dyn DynMarketData> = Box::new(Echo);
    let account: Box<dyn DynAccount> = Box::new(Echo);
    let trading: Box<dyn DynTrading> = Box::new(Echo);
    assert_eq!(reached(market.quote(samsung()).await), "quote Venue(Krx)");
    assert_eq!(reached(account.orders().await), "orders");
    assert_eq!(
        reached(trading.cancel(&reference()).await),
        "cancel 0000012345"
    );

    let trades: Box<dyn DynRealtimeMarketData> = Box::new(Echo);
    let orders: Arc<dyn DynRealtimeOrders> = Arc::new(Echo);
    assert_eq!(
        reached(trades.order_books(&[samsung()]).await),
        "order_books 1 Venue(Krx)"
    );
    assert_eq!(reached(orders.order_updates().await), "order_updates");
}

#[tokio::test]
async fn core_trait_6_the_futures_can_move_between_threads() {
    fn send<T: Send>(value: T) -> T {
        value
    }
    fn shareable<T: Send + Sync + ?Sized>() {}

    shareable::<dyn DynBroker>();
    shareable::<dyn DynMarketData>();
    shareable::<dyn DynAccount>();
    shareable::<dyn DynTrading>();
    shareable::<dyn DynRealtimeMarketData>();
    shareable::<dyn DynRealtimeOrders>();

    let broker: Arc<dyn DynBroker> = Arc::new(Echo);
    let task = tokio::spawn(send(async move { every_call(&broker).await }));
    assert_eq!(task.await.unwrap(), expected());

    let task = tokio::spawn(send(async { every_call(&Echo).await }));
    assert_eq!(task.await.unwrap(), expected());
    let task = tokio::spawn(send(async { every_stream(&Echo).await }));
    assert_eq!(task.await.unwrap(), expected_streams());
}

#[test]
fn core_trait_9_the_supported_scope_is_everything_unless_the_broker_says() {
    assert_eq!(Silent.market_data_support(), MarketDataSupport::all());
    assert_eq!(Silent.trading_support(), TradingSupport::all());
    assert_eq!(Echo.market_data_support(), narrow_market_data());
    assert_eq!(Echo.trading_support(), narrow_trading());
}

#[test]
fn core_trait_10_pointers_and_dyn_companions_pass_the_supported_scope_on() {
    fn scope(broker: &(impl Broker + ?Sized)) -> (MarketDataSupport, TradingSupport) {
        (broker.market_data_support(), broker.trading_support())
    }
    let narrow = (narrow_market_data(), narrow_trading());

    assert_eq!(scope(&&Echo), narrow);
    assert_eq!(scope(&Box::new(Echo)), narrow);
    assert_eq!(scope(&Arc::new(Echo)), narrow);
    let chosen: Box<dyn DynBroker> = Box::new(Echo);
    assert_eq!(scope(&chosen), narrow);
    assert_eq!(scope(&*chosen), narrow);
    let market: Arc<dyn DynMarketData> = Arc::new(Echo);
    assert_eq!(market.market_data_support(), narrow.0);
    let trading: &dyn DynTrading = &Echo;
    assert_eq!(trading.trading_support(), narrow.1);
}
