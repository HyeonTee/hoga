//! Tests for the common interface as Kiwoom Securities implements it. `kiwoom_trait_N` in a
//! test name refers to `KIWOOM-TRAIT-N` in the spec.

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::{Date, date};
use hoga_core::{
    Account, Broker, CandlePeriod, DynBroker, ErrorKind, LiveReadOnly, LiveTrading, MarketData,
    Order, OrderRef, OrderType, Paper, Price, Quantity, QuoteSource, RateLimiter,
    RealtimeMarketData, RealtimeOrders, Result, RetryPolicy, Routing, Symbol, Trading, Venue,
};

use crate::client::tests::{issued, paper};
use crate::http::test_server::{FakeServer, Reply};
use crate::{Kiwoom, Realtime};

/// What the server received for one call: the method, the target and the body of each request.
type Sent = Vec<(String, String, Vec<u8>)>;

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
        .map(|request| (request.method, request.target, request.body))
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

/// A client that already holds a token.
async fn client(server: &FakeServer) -> Kiwoom<Paper> {
    server.script(std::iter::once(issued()).chain(std::iter::repeat_with(empty).take(64)));
    paper(server)
        .rate_limiter(RateLimiter::unlimited())
        .retry(RetryPolicy::none())
        .token_in_memory()
        .build()
        .await
        .unwrap()
}

#[test]
fn kiwoom_trait_1_each_value_implements_what_it_can_do() {
    fn market<T: MarketData>() {}
    fn account<T: Account>() {}
    fn trading<T: Trading>() {}
    fn broker<T: Broker>() {}
    fn realtime<T: RealtimeMarketData + RealtimeOrders>() {}

    // Compiling is passing.
    market::<Kiwoom<Paper>>();
    market::<Kiwoom<LiveReadOnly>>();
    market::<Kiwoom<LiveTrading>>();
    account::<Kiwoom<Paper>>();
    account::<Kiwoom<LiveReadOnly>>();
    account::<Kiwoom<LiveTrading>>();
    trading::<Kiwoom<Paper>>();
    trading::<Kiwoom<LiveTrading>>();
    broker::<Kiwoom<Paper>>();
    broker::<Kiwoom<LiveTrading>>();
    realtime::<Realtime>();
}

#[tokio::test]
async fn kiwoom_trait_2_a_call_through_a_trait_does_what_the_method_does() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server).await;
    let reference = OrderRef::new(samsung(), "0000012345", Routing::default()).unwrap();

    same!(
        &server,
        kiwoom.quote(samsung()),
        MarketData::quote(&kiwoom, samsung())
    );
    same!(
        &server,
        kiwoom.quote_on(samsung(), Venue::Nxt),
        MarketData::quote_on(&kiwoom, samsung(), Venue::Nxt)
    );
    same!(
        &server,
        kiwoom.order_book(samsung()),
        MarketData::order_book(&kiwoom, samsung())
    );
    same!(
        &server,
        kiwoom.order_book_on(samsung(), QuoteSource::Consolidated),
        MarketData::order_book_on(&kiwoom, samsung(), QuoteSource::Consolidated)
    );
    same!(
        &server,
        kiwoom.candles(samsung(), CandlePeriod::Day, day()..=day()),
        MarketData::candles(&kiwoom, samsung(), CandlePeriod::Day, day()..=day())
    );
    same!(
        &server,
        kiwoom.candles_on(samsung(), Venue::Nxt, CandlePeriod::Week, day()..=day()),
        MarketData::candles_on(
            &kiwoom,
            samsung(),
            Venue::Nxt,
            CandlePeriod::Week,
            day()..=day()
        )
    );
    same!(
        &server,
        kiwoom.minute_candles(samsung(), day()),
        MarketData::minute_candles(&kiwoom, samsung(), day())
    );
    same!(
        &server,
        kiwoom.minute_candles_on(samsung(), Venue::Nxt, day()),
        MarketData::minute_candles_on(&kiwoom, samsung(), Venue::Nxt, day())
    );
    same!(&server, kiwoom.symbols(), MarketData::symbols(&kiwoom));
    same!(&server, kiwoom.portfolio(), Account::portfolio(&kiwoom));
    same!(
        &server,
        kiwoom.buying_power(samsung(), OrderType::Market),
        Account::buying_power(&kiwoom, samsung(), OrderType::Market)
    );
    same!(&server, kiwoom.orders(), Account::orders(&kiwoom));
    same!(
        &server,
        kiwoom.find_orders(&order(), Timestamp::UNIX_EPOCH),
        Account::find_orders(&kiwoom, &order(), Timestamp::UNIX_EPOCH)
    );
    same!(
        &server,
        kiwoom.place(&order()),
        Trading::place(&kiwoom, &order())
    );
    same!(
        &server,
        kiwoom.amend(&reference, Price::from(70_100_u32)),
        Trading::amend(&kiwoom, &reference, Price::from(70_100_u32))
    );
    same!(
        &server,
        kiwoom.cancel(&reference),
        Trading::cancel(&kiwoom, &reference)
    );
}

#[tokio::test]
async fn kiwoom_trait_3_a_client_can_be_chosen_at_run_time() {
    async fn quote(broker: &impl Broker) -> Option<ErrorKind> {
        broker
            .quote(samsung())
            .await
            .err()
            .map(|error| error.kind())
    }

    let server = FakeServer::start().await;
    let kiwoom = client(&server).await;
    let direct = observe(&server, kiwoom.quote(samsung())).await;

    let boxed: Box<dyn DynBroker> = Box::new(kiwoom);
    let before = server.requests().len();
    assert_eq!(quote(&boxed).await, direct.0);
    assert_eq!(server.requests().len(), before + direct.1.len());
}

#[tokio::test]
async fn kiwoom_trait_6_the_supported_scope_is_everything_hoga_has() {
    let server = FakeServer::start().await;
    let kiwoom = client(&server).await;

    assert_eq!(
        kiwoom.market_data_support(),
        hoga_core::MarketDataSupport::all()
    );
    assert_eq!(kiwoom.trading_support(), hoga_core::TradingSupport::all());
    assert_eq!(
        MarketData::market_data_support(&kiwoom),
        kiwoom.market_data_support()
    );
    assert_eq!(Trading::trading_support(&kiwoom), kiwoom.trading_support());
    let chosen: Box<dyn DynBroker> = Box::new(kiwoom);
    assert_eq!(chosen.trading_support(), hoga_core::TradingSupport::all());
}
