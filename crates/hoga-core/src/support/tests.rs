//! Tests for the supported scope. `core_support_N` in a name points at `CORE-SUPPORT-N` in
//! `core-support.md`.

use super::*;
use crate::{Price, Quantity, Symbol};

const SOURCES: [QuoteSource; 3] = [
    QuoteSource::Venue(Venue::Krx),
    QuoteSource::Venue(Venue::Nxt),
    QuoteSource::Consolidated,
];
const PERIODS: [CandlePeriod; 4] = [
    CandlePeriod::Day,
    CandlePeriod::Week,
    CandlePeriod::Month,
    CandlePeriod::Year,
];
const ROUTINGS: [Routing; 3] = [
    Routing::Venue(Venue::Krx),
    Routing::Venue(Venue::Nxt),
    Routing::Smart,
];

fn limit() -> OrderType {
    OrderType::Limit(Price::from(70_000_u32))
}

#[test]
fn core_support_1_none_supports_nothing_and_all_supports_everything() {
    let (none, all) = (MarketDataSupport::none(), MarketDataSupport::all());
    for source in SOURCES {
        assert!(!none.source(source));
        assert!(all.source(source));
    }
    for period in PERIODS {
        assert!(!none.period(period));
        assert!(all.period(period));
    }
    assert!(!none.symbol_list());
    assert!(all.symbol_list());

    let (none, all) = (TradingSupport::none(), TradingSupport::all());
    for routing in ROUTINGS {
        assert!(!none.routing(routing));
        assert!(all.routing(routing));
    }
    for order_type in [limit(), OrderType::Market] {
        assert!(!none.order_type(&order_type));
        assert!(all.order_type(&order_type));
    }
}

#[test]
fn core_support_2_each_with_adds_one_thing_to_market_data() {
    for added in SOURCES {
        let support = MarketDataSupport::none().with_source(added);
        for source in SOURCES {
            assert_eq!(support.source(source), source == added);
        }
        assert!(PERIODS.iter().all(|period| !support.period(*period)));
        assert!(!support.symbol_list());
    }
    for added in PERIODS {
        let support = MarketDataSupport::none().with_period(added);
        for period in PERIODS {
            assert_eq!(support.period(period), period == added);
        }
        assert!(SOURCES.iter().all(|source| !support.source(*source)));
    }
    let listed = MarketDataSupport::none().with_symbol_list();
    assert!(listed.symbol_list());
    assert!(!listed.source(Venue::Krx));

    // A venue is asked about as the quote source it is.
    assert!(
        MarketDataSupport::none()
            .with_source(Venue::Nxt)
            .source(Venue::Nxt)
    );
    let everything = SOURCES
        .iter()
        .fold(MarketDataSupport::none(), |support, source| {
            support.with_source(*source)
        });
    let everything = PERIODS
        .iter()
        .fold(everything, |support, period| support.with_period(*period));
    assert_eq!(everything.with_symbol_list(), MarketDataSupport::all());
}

#[test]
fn core_support_3_each_with_adds_one_thing_to_trading() {
    for added in ROUTINGS {
        let support = TradingSupport::none().with_routing(added);
        for routing in ROUTINGS {
            assert_eq!(support.routing(routing), routing == added);
        }
        assert!(!support.order_type(&limit()));
        assert!(!support.order_type(&OrderType::Market));
    }
    let limits = TradingSupport::none().with_limit_orders();
    assert!(limits.order_type(&limit()));
    assert!(limits.order_type(&OrderType::Limit(Price::ZERO)));
    assert!(!limits.order_type(&OrderType::Market));
    let markets = TradingSupport::none().with_market_orders();
    assert!(markets.order_type(&OrderType::Market));
    assert!(!markets.order_type(&limit()));

    let everything = ROUTINGS
        .iter()
        .fold(TradingSupport::none(), |support, routing| {
            support.with_routing(*routing)
        });
    assert_eq!(
        everything.with_limit_orders().with_market_orders(),
        TradingSupport::all()
    );
}

#[test]
fn core_support_4_an_order_needs_its_routing_and_its_order_type() {
    let symbol = Symbol::kr("005930").unwrap();
    let quantity = Quantity::from(1_u32);
    let limit = Order::buy(symbol, quantity)
        .limit(Price::from(70_000_u32))
        .unwrap();
    let market = Order::sell(symbol, quantity).market().unwrap();
    let support = TradingSupport::none()
        .with_routing(Venue::Krx)
        .with_limit_orders();

    assert!(support.order(&limit));
    assert!(!support.order(&market));
    assert!(!support.order(&limit.clone().on(Venue::Nxt)));
    assert!(!support.order(&limit.smart()));
    assert!(TradingSupport::all().order(&market.smart()));
}

#[test]
fn core_support_7_the_defaults_are_krx_unless_set() {
    let krx = QuoteSource::Venue(Venue::Krx);
    assert_eq!(MarketDataSupport::none().default_source(), krx);
    assert_eq!(MarketDataSupport::all().default_source(), krx);
    assert_eq!(
        TradingSupport::none().default_routing(),
        Routing::Venue(Venue::Krx)
    );
    assert_eq!(
        TradingSupport::all().default_routing(),
        Routing::Venue(Venue::Krx)
    );

    let market_data = MarketDataSupport::none().with_default_source(QuoteSource::Consolidated);
    assert_eq!(market_data.default_source(), QuoteSource::Consolidated);
    // Naming a default does not add it to what is supported.
    assert!(!market_data.source(QuoteSource::Consolidated));

    let trading = TradingSupport::none().with_default_routing(Routing::Smart);
    assert_eq!(trading.default_routing(), Routing::Smart);
    assert!(!trading.routing(Routing::Smart));
}

#[test]
fn core_support_8_an_order_without_a_routing_is_judged_by_the_default_routing() {
    let order = Order::buy(Symbol::kr("005930").unwrap(), Quantity::from(1_u32))
        .market()
        .unwrap();
    let smart_only = TradingSupport::none()
        .with_routing(Routing::Smart)
        .with_market_orders();

    // The default routing is KRX, which this value does not take.
    assert!(!smart_only.order(&order));
    assert!(
        smart_only
            .with_default_routing(Routing::Smart)
            .order(&order)
    );
    assert!(
        !smart_only
            .with_default_routing(Routing::Smart)
            .order(&order.on(Venue::Krx))
    );
}

#[test]
fn core_support_5_the_values_are_plain_data() {
    fn plain<T: Copy + Send + Sync + std::fmt::Debug + Eq + std::hash::Hash + 'static>() {}
    plain::<MarketDataSupport>();
    plain::<TradingSupport>();

    const MARKET: MarketDataSupport = MarketDataSupport::none()
        .with_period(CandlePeriod::Day)
        .with_symbol_list();
    const TRADING: TradingSupport = TradingSupport::none().with_limit_orders();
    assert!(MARKET.period(CandlePeriod::Day));
    assert!(TRADING.order_type(&limit()));
}
