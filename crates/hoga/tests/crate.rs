//! Tests for the entry crate. `hoga_crate_N` in a test name refers to `HOGA-CRATE-N` in the
//! spec. They are built with every broker feature on.

use std::any::TypeId;

use hoga::{
    Broker, DynBroker, LiveReadOnly, LiveTrading, MarketData, Paper, RealtimeMarketData,
    RealtimeOrders,
};

#[test]
fn hoga_crate_1_each_broker_is_a_module_behind_its_feature() {
    fn named<T>() -> &'static str {
        std::any::type_name::<T>()
    }

    assert!(named::<hoga::kis::Kis<Paper>>().starts_with("hoga_kis::"));
    assert!(named::<hoga::kiwoom::Kiwoom<Paper>>().starts_with("hoga_kiwoom::"));
    assert!(named::<hoga::toss::Toss<LiveReadOnly>>().starts_with("hoga_toss::"));
}

#[test]
fn hoga_crate_2_the_types_at_the_root_are_those_of_the_brokers() {
    fn same<A: 'static, B: 'static>() -> bool {
        TypeId::of::<A>() == TypeId::of::<B>()
    }

    assert!(same::<hoga::Symbol, hoga::kis::Symbol>());
    assert!(same::<hoga::Symbol, hoga::kiwoom::Symbol>());
    assert!(same::<hoga::Symbol, hoga::toss::Symbol>());
    assert!(same::<hoga::OrderRef, hoga::toss::OrderRef>());
    assert!(same::<
        hoga::Subscription<hoga::OrderUpdate>,
        hoga::toss::Subscription<hoga::toss::OrderUpdate>,
    >());
    assert!(same::<hoga::Quote, hoga::kis::Quote>());
    assert!(same::<hoga::OrderRef, hoga::kiwoom::OrderRef>());
    assert!(same::<hoga::Error, hoga::kis::Error>());
    assert!(same::<
        hoga::Subscription<hoga::Trade>,
        hoga::kis::Subscription<hoga::kis::Trade>,
    >());
    assert!(same::<
        hoga::Subscription<hoga::OrderUpdate>,
        hoga::kiwoom::Subscription<hoga::kiwoom::OrderUpdate>,
    >());
    assert!(same::<hoga::jiff::Timestamp, hoga::kis::jiff::Timestamp>());
    assert!(same::<
        hoga::rust_decimal::Decimal,
        hoga::kiwoom::rust_decimal::Decimal,
    >());
}

#[test]
fn hoga_crate_3_code_written_against_the_root_traits_takes_every_broker() {
    fn broker<T: Broker>() {}
    fn market<T: MarketData>() {}
    fn trades<T: RealtimeMarketData>() {}
    fn updates<T: RealtimeOrders>() {}
    fn chosen_at_run_time<T: Broker + 'static>(broker: T) -> Box<dyn DynBroker> {
        Box::new(broker)
    }

    // Compiling is passing.
    broker::<hoga::kis::KisAccount<Paper>>();
    broker::<hoga::kis::KisAccount<LiveTrading>>();
    broker::<hoga::kiwoom::Kiwoom<Paper>>();
    broker::<hoga::kiwoom::Kiwoom<LiveTrading>>();
    broker::<hoga::toss::TossAccount<LiveTrading>>();
    broker::<Box<dyn DynBroker>>();
    market::<hoga::kis::Kis<Paper>>();
    trades::<hoga::kis::Realtime>();
    trades::<hoga::kiwoom::Realtime>();
    updates::<hoga::kis::KisOrders>();
    updates::<hoga::kiwoom::Realtime>();
    market::<hoga::toss::Toss<LiveReadOnly>>();
    trades::<hoga::toss::Realtime>();
    updates::<hoga::toss::TossOrders>();
    let _ = chosen_at_run_time::<hoga::kis::KisAccount<Paper>>;
    let _ = chosen_at_run_time::<hoga::kiwoom::Kiwoom<Paper>>;
    let _ = chosen_at_run_time::<hoga::toss::TossAccount<LiveTrading>>;
}
