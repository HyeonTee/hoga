//! Tests for the common interface as Toss Securities implements it. `toss_trait_N` in a test
//! name refers to `TOSS-TRAIT-N` in the spec. `toss_trait_4` is with the realtime tests.

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::{Date, date};
use hoga_core::{
    Account, Broker, CandlePeriod, DynBroker, DynMarketData, ErrorKind, LiveReadOnly, LiveTrading,
    MarketData, MarketDataSupport, Order, OrderRef, OrderType, Price, Quantity, QuoteSource,
    RateLimiter, RealtimeMarketData, RealtimeOrders, Result, RetryPolicy, Routing, Symbol, Trading,
    TradingSupport, Venue,
};

use crate::client::tests::{issued, trader};
use crate::http::test_server::{FakeServer, Reply};
use crate::{AccountSeq, Realtime, Toss, TossAccount, TossOrders};

/// What the server received for one call: the method, the target, the account header and the
/// body of each request.
type Sent = Vec<(String, String, Option<String>, Vec<u8>)>;

/// An answer no query accepts, so that every call fails the same way after one request.
fn empty() -> Reply {
    Reply::json(200, "{}")
}

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn order() -> Order {
    Order::buy(samsung(), Quantity::from(3_u32))
        .limit(Price::from(70_000_u32))
        .unwrap()
}

fn day() -> Date {
    date(2026, 12, 24)
}

/// Runs a call and returns the kind of its error and what it sent.
async fn observe<T>(
    server: &FakeServer,
    call: impl Future<Output = Result<T>>,
) -> (Option<ErrorKind>, Sent) {
    let before = server.requests().len();
    let kind = call.await.err().map(|error| error.kind());
    let sent = server
        .requests()
        .into_iter()
        .skip(before)
        .map(|request| {
            let account = request.header("x-tossinvest-account").map(str::to_owned);
            (request.method, request.target, account, request.body)
        })
        .collect();
    (kind, sent)
}

/// Checks that a call through a trait does what the inherent method does.
macro_rules! same {
    ($server:expr, $direct:expr, $through:expr) => {{
        let direct = observe($server, $direct).await;
        let through = observe($server, $through).await;
        assert!(
            !direct.1.is_empty() || direct.0.is_some(),
            "the call did something"
        );
        assert_eq!(direct, through, stringify!($through));
    }};
}

/// A client that already holds a token, and one of its accounts.
async fn client(server: &FakeServer) -> (Toss<LiveTrading>, TossAccount<LiveTrading>) {
    server.script(std::iter::once(issued()).chain(std::iter::repeat_with(empty).take(96)));
    let toss = trader(server)
        .rate_limiter(RateLimiter::unlimited())
        .retry(RetryPolicy::none())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let account = toss.account(AccountSeq::new(1).unwrap());
    (toss, account)
}

#[test]
fn toss_trait_1_each_value_implements_what_it_can_do() {
    fn market<T: MarketData>() {}
    fn account<T: Account>() {}
    fn trading<T: Trading>() {}
    fn broker<T: Broker>() {}
    fn realtime<T: RealtimeMarketData>() {}
    fn orders<T: RealtimeOrders>() {}

    // Compiling is passing.
    market::<Toss<LiveReadOnly>>();
    market::<Toss<LiveTrading>>();
    market::<TossAccount<LiveReadOnly>>();
    market::<TossAccount<LiveTrading>>();
    account::<TossAccount<LiveReadOnly>>();
    account::<TossAccount<LiveTrading>>();
    trading::<TossAccount<LiveTrading>>();
    broker::<TossAccount<LiveTrading>>();
    realtime::<Realtime>();
    orders::<TossOrders>();
}

#[tokio::test]
async fn toss_trait_2_a_call_through_a_trait_does_what_the_method_does() {
    let server = FakeServer::start().await;
    let (toss, account) = client(&server).await;
    let reference = OrderRef::new(samsung(), "an-order-id", Routing::Smart).unwrap();
    let source = QuoteSource::Consolidated;

    same!(
        &server,
        toss.quote_on(samsung(), source),
        MarketData::quote_on(&toss, samsung(), source)
    );
    same!(
        &server,
        toss.quote_on(samsung(), Venue::Nxt),
        MarketData::quote_on(&toss, samsung(), Venue::Nxt)
    );
    same!(
        &server,
        toss.order_book_on(samsung(), source),
        MarketData::order_book_on(&toss, samsung(), source)
    );
    same!(
        &server,
        toss.candles_on(samsung(), source, CandlePeriod::Day, day()..=day()),
        MarketData::candles_on(&toss, samsung(), source, CandlePeriod::Day, day()..=day())
    );
    same!(
        &server,
        toss.candles_on(samsung(), source, CandlePeriod::Week, day()..=day()),
        MarketData::candles_on(&toss, samsung(), source, CandlePeriod::Week, day()..=day())
    );
    same!(
        &server,
        toss.minute_candles_on(samsung(), source, day()),
        MarketData::minute_candles_on(&toss, samsung(), source, day())
    );
    same!(&server, toss.symbols(), MarketData::symbols(&toss));

    // An account handle asks its client.
    same!(
        &server,
        toss.quote_on(samsung(), source),
        MarketData::quote_on(&account, samsung(), source)
    );
    same!(
        &server,
        toss.order_book_on(samsung(), source),
        MarketData::order_book_on(&account, samsung(), source)
    );
    same!(
        &server,
        toss.candles_on(samsung(), source, CandlePeriod::Day, day()..=day()),
        MarketData::candles_on(
            &account,
            samsung(),
            source,
            CandlePeriod::Day,
            day()..=day()
        )
    );
    same!(
        &server,
        toss.minute_candles_on(samsung(), source, day()),
        MarketData::minute_candles_on(&account, samsung(), source, day())
    );
    same!(&server, toss.symbols(), MarketData::symbols(&account));

    same!(&server, account.portfolio(), Account::portfolio(&account));
    same!(
        &server,
        account.buying_power(samsung(), OrderType::Market),
        Account::buying_power(&account, samsung(), OrderType::Market)
    );
    same!(&server, account.orders(), Account::orders(&account));
    same!(
        &server,
        account.find_orders(&order(), Timestamp::UNIX_EPOCH),
        Account::find_orders(&account, &order(), Timestamp::UNIX_EPOCH)
    );
    same!(
        &server,
        account.place(&order()),
        Trading::place(&account, &order())
    );
    same!(
        &server,
        account.amend(&reference, Price::from(70_100_u32)),
        Trading::amend(&account, &reference, Price::from(70_100_u32))
    );
    same!(
        &server,
        account.cancel(&reference),
        Trading::cancel(&account, &reference)
    );
}

#[tokio::test]
async fn toss_trait_3_a_client_or_an_account_can_be_chosen_at_run_time() {
    async fn quote(broker: &impl MarketData) -> Option<ErrorKind> {
        broker
            .quote(samsung())
            .await
            .err()
            .map(|error| error.kind())
    }

    let server = FakeServer::start().await;
    let (toss, account) = client(&server).await;
    let direct = observe(&server, toss.quote(samsung())).await;
    assert_eq!(direct.1.len(), 1);

    let boxed: Box<dyn DynMarketData> = Box::new(toss.read_only());
    let before = server.requests().len();
    assert_eq!(quote(&boxed).await, direct.0);
    assert_eq!(server.requests().len(), before + 1);

    let placed = observe(&server, account.place(&order())).await;
    let boxed: Box<dyn DynBroker> = Box::new(account);
    assert_eq!(quote(&boxed).await, direct.0);
    let through = observe(&server, Trading::place(&boxed, &order())).await;
    assert_eq!(through, placed);
    assert_eq!(server.requests().len(), before + 4);
}

#[tokio::test]
async fn toss_trait_6_the_supported_scope_is_what_the_broker_serves() {
    let server = FakeServer::start().await;
    let (toss, account) = client(&server).await;

    let market = MarketDataSupport::none()
        .with_source(QuoteSource::Consolidated)
        .with_default_source(QuoteSource::Consolidated)
        .with_period(CandlePeriod::Day)
        .with_symbol_list();
    assert!(market.source(QuoteSource::Consolidated));
    assert!(!market.source(Venue::Krx) && !market.source(Venue::Nxt));
    assert!(market.period(CandlePeriod::Day));
    for period in [CandlePeriod::Week, CandlePeriod::Month, CandlePeriod::Year] {
        assert!(!market.period(period));
    }
    assert!(market.symbol_list());
    // The same in both modes, on the client and on an account, direct and through the trait.
    assert_eq!(toss.market_data_support(), market);
    assert_eq!(toss.read_only().market_data_support(), market);
    assert_eq!(account.market_data_support(), market);
    assert_eq!(MarketData::market_data_support(&toss), market);
    assert_eq!(
        MarketData::market_data_support(&account.read_only()),
        market
    );

    let trading = account.trading_support();
    assert_eq!(
        trading,
        TradingSupport::none()
            .with_routing(Routing::Smart)
            .with_default_routing(Routing::Smart)
            .with_limit_orders()
            .with_market_orders()
    );
    assert!(trading.order_type(&OrderType::Market));
    assert!(trading.order(&order()));
    let market_order = Order::sell(samsung(), Quantity::from(1_u32))
        .market()
        .unwrap();
    assert!(trading.order(&market_order));
    let smart = Order::buy(samsung(), Quantity::from(1_u32))
        .market()
        .unwrap()
        .smart();
    assert!(trading.order(&smart));
    for venue in [Venue::Krx, Venue::Nxt] {
        assert!(!trading.routing(venue));
        let named = Order::buy(samsung(), Quantity::from(1_u32))
            .market()
            .unwrap()
            .on(venue);
        assert!(!trading.order(&named));
    }
    assert_eq!(Trading::trading_support(&account), trading);
    let chosen: Box<dyn DynBroker> = Box::new(account);
    assert_eq!(chosen.trading_support(), trading);
}

#[tokio::test]
async fn toss_trait_7_a_call_without_a_source_or_a_routing_uses_the_consolidated_ones() {
    let server = FakeServer::start().await;
    let (toss, account) = client(&server).await;
    let source = QuoteSource::Consolidated;

    assert_eq!(toss.market_data_support().default_source(), source);
    assert_eq!(account.trading_support().default_routing(), Routing::Smart);
    same!(
        &server,
        toss.quote_on(samsung(), source),
        MarketData::quote(&toss, samsung())
    );
    same!(
        &server,
        toss.order_book_on(samsung(), source),
        MarketData::order_book(&account, samsung())
    );
    same!(
        &server,
        toss.candles_on(samsung(), source, CandlePeriod::Day, day()..=day()),
        MarketData::candles(&toss, samsung(), CandlePeriod::Day, day()..=day())
    );
    same!(
        &server,
        toss.minute_candles_on(samsung(), source, day()),
        MarketData::minute_candles(&account, samsung(), day())
    );
    // An order that names no routing is sent, and one that names the smart routing is the
    // same request.
    let smart = Order::buy(samsung(), Quantity::from(3_u32))
        .limit(Price::from(70_000_u32))
        .unwrap()
        .smart();
    same!(
        &server,
        account.place(&smart),
        Trading::place(&account, &order())
    );
}

// ---- The requirements of the query specs about the traits ----

#[tokio::test]
async fn toss_quote_16_the_trait_asks_the_consolidated_quote() {
    let server = FakeServer::start().await;
    let (toss, _) = client(&server).await;

    same!(
        &server,
        toss.quote(samsung()),
        MarketData::quote(&toss, samsung())
    );
    let through = observe(&server, MarketData::quote(&toss, samsung())).await;
    assert_eq!(through.1.len(), 1);
    assert!(through.1[0].1.starts_with("/api/v1/prices?"), "{through:?}");
}

#[tokio::test]
async fn toss_portfolio_15_the_trait_calls_portfolio() {
    let server = FakeServer::start().await;
    let (_, account) = client(&server).await;

    same!(&server, account.portfolio(), Account::portfolio(&account));
}

#[tokio::test]
async fn toss_buying_9_the_trait_calls_buying_power() {
    let server = FakeServer::start().await;
    let (_, account) = client(&server).await;
    let limit = OrderType::Limit(Price::from(70_000_u32));

    same!(
        &server,
        account.buying_power(samsung(), limit),
        Account::buying_power(&account, samsung(), limit)
    );
}

#[tokio::test]
async fn toss_order_64_the_traits_call_the_order_methods() {
    let server = FakeServer::start().await;
    let (_, account) = client(&server).await;
    let reference = OrderRef::new(samsung(), "an-order-id", Routing::Smart).unwrap();

    same!(&server, account.orders(), Account::orders(&account));
    same!(
        &server,
        account.find_orders(&order(), Timestamp::UNIX_EPOCH),
        Account::find_orders(&account, &order(), Timestamp::UNIX_EPOCH)
    );
    same!(
        &server,
        account.place(&order()),
        Trading::place(&account, &order())
    );
    same!(
        &server,
        account.amend(&reference, Price::from(70_100_u32)),
        Trading::amend(&account, &reference, Price::from(70_100_u32))
    );
    same!(
        &server,
        account.cancel(&reference),
        Trading::cancel(&account, &reference)
    );
}
