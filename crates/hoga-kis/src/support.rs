//! What the KIS clients support within the common traits, as values (ADR-0003, the
//! `kis-traits` spec).

use hoga_core::{
    CandlePeriod, MarketDataSupport, Mode, OrdersAllowed, QuoteSource, Routing, TradingSupport,
    Venue,
};

use crate::account::KisAccount;
use crate::client::Kis;

impl<M: Mode> Kis<M> {
    /// Which quote sources and candle periods the market data queries take, and whether
    /// [`MarketData::symbols`](hoga_core::MarketData::symbols) returns the list of symbols.
    ///
    /// KIS serves KRX, NXT and the consolidated feed, and daily to yearly candles, in every
    /// mode. The list of symbols is there when the `symbols` feature is on.
    ///
    /// ```no_run
    /// use hoga_kis::{Kis, Paper, Venue};
    ///
    /// # fn example(kis: &Kis<Paper>) {
    /// assert!(kis.market_data_support().source(Venue::Nxt));
    /// # }
    /// ```
    #[must_use]
    pub fn market_data_support(&self) -> MarketDataSupport {
        let support = MarketDataSupport::none()
            .with_source(Venue::Krx)
            .with_source(Venue::Nxt)
            .with_source(QuoteSource::Consolidated)
            .with_period(CandlePeriod::Day)
            .with_period(CandlePeriod::Week)
            .with_period(CandlePeriod::Month)
            .with_period(CandlePeriod::Year);
        if cfg!(feature = "symbols") {
            support.with_symbol_list()
        } else {
            support
        }
    }
}

impl<M: OrdersAllowed> KisAccount<M> {
    /// Which routings and order types [`place`](Self::place) takes.
    ///
    /// Limit and market orders, routed to KRX or by smart order routing, in every mode. An
    /// order for NXT is supported on the live server only: the paper server refuses it.
    ///
    /// ```no_run
    /// use hoga_kis::{KisAccount, Paper, Venue};
    ///
    /// # fn example(account: &KisAccount<Paper>) {
    /// assert!(!account.trading_support().routing(Venue::Nxt));
    /// # }
    /// ```
    #[must_use]
    pub fn trading_support(&self) -> TradingSupport {
        let support = TradingSupport::none()
            .with_routing(Venue::Krx)
            .with_routing(Routing::Smart)
            .with_limit_orders()
            .with_market_orders();
        if M::LIVE {
            support.with_routing(Venue::Nxt)
        } else {
            support
        }
    }
}
