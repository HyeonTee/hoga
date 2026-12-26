//! Tests for the common interface as Korea Investment & Securities (KIS) implements it.
//! `kis_trait_N` in a test name refers to `KIS-TRAIT-N` in the spec. The account number is made
//! up.

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::{Date, date};
use hoga_core::{
    Account, AccountId, Broker, CandlePeriod, DynBroker, DynMarketData, ErrorKind, LiveReadOnly,
    LiveTrading, MarketData, Order, OrderRef, OrderType, Paper, Price, Quantity, QuoteSource,
    RateLimiter, RealtimeMarketData, RealtimeOrders, Result, RetryPolicy, Routing, Symbol, Trading,
    Venue,
};

use crate::client::tests::{issued, live, live_trading, paper};
use crate::http::test_server::{FakeServer, Reply};
use crate::{Kis, KisAccount, KisOrders, Realtime};

const ACCOUNT: &str = "50123456-01";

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

/// A client that already holds a token, and its handle on the account.
async fn client(server: &FakeServer) -> (Kis<Paper>, KisAccount<Paper>) {
    server.script(std::iter::once(issued()).chain(std::iter::repeat_with(empty).take(64)));
    let kis = paper(server)
        .rate_limiter(RateLimiter::unlimited())
        .retry(RetryPolicy::none())
        .token_in_memory()
        .build()
        .await
        .unwrap();
    let account = kis.account(AccountId::new(ACCOUNT).unwrap()).unwrap();
    (kis, account)
}

#[test]
fn kis_trait_1_each_value_implements_what_it_can_do() {
    fn market<T: MarketData>() {}
    fn account<T: Account>() {}
    fn trading<T: Trading>() {}
    fn broker<T: Broker>() {}
    fn trades<T: RealtimeMarketData>() {}
    fn updates<T: RealtimeOrders>() {}

    // Compiling is passing.
    market::<Kis<Paper>>();
    market::<Kis<LiveReadOnly>>();
    market::<Kis<LiveTrading>>();
    market::<KisAccount<LiveReadOnly>>();
    account::<KisAccount<Paper>>();
    account::<KisAccount<LiveReadOnly>>();
    account::<KisAccount<LiveTrading>>();
    trading::<KisAccount<Paper>>();
    trading::<KisAccount<LiveTrading>>();
    broker::<KisAccount<Paper>>();
    broker::<KisAccount<LiveTrading>>();
    trades::<Realtime>();
    updates::<KisOrders>();
}

#[tokio::test]
async fn kis_trait_2_the_account_handle_serves_market_data_through_its_client() {
    let server = FakeServer::start().await;
    let (kis, account) = client(&server).await;

    same!(
        &server,
        kis.quote(samsung()),
        MarketData::quote(&account, samsung())
    );
    same!(
        &server,
        kis.quote_on(samsung(), Venue::Nxt),
        MarketData::quote_on(&account, samsung(), Venue::Nxt)
    );
    same!(
        &server,
        kis.order_book(samsung()),
        MarketData::order_book(&account, samsung())
    );
    same!(
        &server,
        kis.order_book_on(samsung(), QuoteSource::Consolidated),
        MarketData::order_book_on(&account, samsung(), QuoteSource::Consolidated)
    );
    same!(
        &server,
        kis.candles(samsung(), CandlePeriod::Day, day()..=day()),
        MarketData::candles(&account, samsung(), CandlePeriod::Day, day()..=day())
    );
    same!(
        &server,
        kis.candles_on(samsung(), Venue::Nxt, CandlePeriod::Week, day()..=day()),
        MarketData::candles_on(
            &account,
            samsung(),
            Venue::Nxt,
            CandlePeriod::Week,
            day()..=day()
        )
    );
    same!(
        &server,
        kis.minute_candles(samsung(), day()),
        MarketData::minute_candles(&account, samsung(), day())
    );
    same!(
        &server,
        kis.minute_candles_on(samsung(), Venue::Nxt, day()),
        MarketData::minute_candles_on(&account, samsung(), Venue::Nxt, day())
    );
}

#[tokio::test]
async fn kis_trait_4_a_call_through_a_trait_does_what_the_method_does() {
    let server = FakeServer::start().await;
    let (kis, account) = client(&server).await;
    let reference = OrderRef::new(samsung(), "0000012345", Routing::default())
        .unwrap()
        .with_branch("06010")
        .unwrap();

    same!(
        &server,
        kis.quote(samsung()),
        MarketData::quote(&kis, samsung())
    );
    same!(
        &server,
        kis.quote_on(samsung(), Venue::Nxt),
        MarketData::quote_on(&kis, samsung(), Venue::Nxt)
    );
    same!(
        &server,
        kis.order_book(samsung()),
        MarketData::order_book(&kis, samsung())
    );
    same!(
        &server,
        kis.order_book_on(samsung(), QuoteSource::Consolidated),
        MarketData::order_book_on(&kis, samsung(), QuoteSource::Consolidated)
    );
    same!(
        &server,
        kis.candles(samsung(), CandlePeriod::Day, day()..=day()),
        MarketData::candles(&kis, samsung(), CandlePeriod::Day, day()..=day())
    );
    same!(
        &server,
        kis.candles_on(samsung(), Venue::Nxt, CandlePeriod::Week, day()..=day()),
        MarketData::candles_on(
            &kis,
            samsung(),
            Venue::Nxt,
            CandlePeriod::Week,
            day()..=day()
        )
    );
    same!(
        &server,
        kis.minute_candles(samsung(), day()),
        MarketData::minute_candles(&kis, samsung(), day())
    );
    same!(
        &server,
        kis.minute_candles_on(samsung(), Venue::Nxt, day()),
        MarketData::minute_candles_on(&kis, samsung(), Venue::Nxt, day())
    );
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
async fn kis_trait_5_a_handle_can_be_chosen_at_run_time() {
    async fn quote(broker: &impl Broker) -> Option<ErrorKind> {
        broker
            .quote(samsung())
            .await
            .err()
            .map(|error| error.kind())
    }

    let server = FakeServer::start().await;
    let (kis, account) = client(&server).await;
    let direct = observe(&server, kis.quote(samsung())).await;

    let boxed: Box<dyn DynBroker> = Box::new(account);
    let before = server.requests().len();
    assert_eq!(quote(&boxed).await, direct.0);
    assert_eq!(server.requests().len(), before + direct.1.len());

    let market: std::sync::Arc<dyn DynMarketData> = std::sync::Arc::new(kis);
    let through = observe(&server, market.quote(samsung())).await;
    assert_eq!(through, direct);
}

#[cfg(not(feature = "symbols"))]
#[tokio::test]
async fn kis_trait_3_the_symbol_list_is_unsupported_without_the_feature() {
    let server = FakeServer::start().await;
    let (kis, account) = client(&server).await;
    let before = server.requests().len();

    for error in [
        MarketData::symbols(&kis).await.unwrap_err(),
        MarketData::symbols(&account).await.unwrap_err(),
    ] {
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        assert!(error.to_string().contains("symbols"), "{error}");
    }
    assert_eq!(server.requests().len(), before);
}

#[cfg(feature = "symbols")]
#[test]
fn kis_trait_3_the_symbol_list_is_the_method_of_the_client() {
    // The files come from a fixed address (KIS-SYMBOL-2), so the call is not made here. What is
    // checked is that both values offer it with the feature on.
    fn offers<T: MarketData>(value: &T) -> impl Future + use<'_, T> {
        value.symbols()
    }
    let _ = offers::<Kis<Paper>>;
    let _ = offers::<KisAccount<Paper>>;
}

#[tokio::test]
async fn kis_trait_8_market_data_support_is_the_same_in_every_mode() {
    let server = FakeServer::start().await;
    let (kis, account) = client(&server).await;

    let support = kis.market_data_support();
    for source in [
        QuoteSource::Venue(Venue::Krx),
        QuoteSource::Venue(Venue::Nxt),
        QuoteSource::Consolidated,
    ] {
        assert!(support.source(source));
    }
    for period in [
        CandlePeriod::Day,
        CandlePeriod::Week,
        CandlePeriod::Month,
        CandlePeriod::Year,
    ] {
        assert!(support.period(period));
    }
    assert_eq!(support.symbol_list(), cfg!(feature = "symbols"));

    // The trait and the account handle answer what the client answers.
    assert_eq!(MarketData::market_data_support(&kis), support);
    assert_eq!(MarketData::market_data_support(&account), support);
    let chosen: Box<dyn DynBroker> = Box::new(account);
    assert_eq!(chosen.market_data_support(), support);

    let live_server = FakeServer::start().await;
    live_server.script([issued()]);
    let live = live(&live_server).token_in_memory().build().await.unwrap();
    assert_eq!(live.market_data_support(), support);
}

#[tokio::test]
async fn kis_trait_9_orders_for_nxt_are_supported_on_the_live_server_only() {
    let server = FakeServer::start().await;
    let (_, paper) = client(&server).await;
    let live_server = FakeServer::start().await;
    live_server.script([issued()]);
    let live = live_trading(&live_server)
        .token_in_memory()
        .build()
        .await
        .unwrap()
        .account(AccountId::new(ACCOUNT).unwrap())
        .unwrap();

    for support in [paper.trading_support(), live.trading_support()] {
        assert!(support.routing(Venue::Krx));
        assert!(support.routing(Routing::Smart));
        assert!(support.order_type(&OrderType::Market));
        assert!(support.order_type(&OrderType::Limit(Price::from(1_u32))));
    }
    assert!(!paper.trading_support().routing(Venue::Nxt));
    assert!(live.trading_support().routing(Venue::Nxt));
    assert!(!paper.trading_support().order(&order().on(Venue::Nxt)));

    assert_eq!(Trading::trading_support(&paper), paper.trading_support());
    assert_eq!(Trading::trading_support(&live), live.trading_support());
    let chosen: Box<dyn DynBroker> = Box::new(paper.clone());
    assert_eq!(chosen.trading_support(), paper.trading_support());
}
