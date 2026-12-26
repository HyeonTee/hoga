//! What the Kiwoom client supports within the common traits, as values (ADR-0003, the
//! `kiwoom-traits` spec).

use hoga_core::{
    CandlePeriod, MarketDataSupport, Mode, OrdersAllowed, QuoteSource, Routing, TradingSupport,
    Venue,
};

use crate::client::Kiwoom;

impl<M: Mode> Kiwoom<M> {
    /// Which quote sources and candle periods the market data queries take, and whether there
    /// is a list of symbols.
    ///
    /// Kiwoom serves KRX, NXT and the consolidated feed, daily to yearly candles and the list
    /// of symbols, in every mode.
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, Paper, QuoteSource};
    ///
    /// # fn example(kiwoom: &Kiwoom<Paper>) {
    /// assert!(kiwoom.market_data_support().source(QuoteSource::Consolidated));
    /// # }
    /// ```
    #[must_use]
    pub fn market_data_support(&self) -> MarketDataSupport {
        MarketDataSupport::none()
            .with_source(Venue::Krx)
            .with_source(Venue::Nxt)
            .with_source(QuoteSource::Consolidated)
            .with_period(CandlePeriod::Day)
            .with_period(CandlePeriod::Week)
            .with_period(CandlePeriod::Month)
            .with_period(CandlePeriod::Year)
            .with_symbol_list()
    }
}

impl<M: OrdersAllowed> Kiwoom<M> {
    /// Which routings and order types [`place`](Self::place) takes.
    ///
    /// Limit and market orders, routed to KRX, to NXT or by smart order routing. No refusal
    /// by routing or order type has been measured on Kiwoom's servers, so every mode answers
    /// the same.
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, Paper, Routing};
    ///
    /// # fn example(kiwoom: &Kiwoom<Paper>) {
    /// assert!(kiwoom.trading_support().routing(Routing::Smart));
    /// # }
    /// ```
    #[must_use]
    pub fn trading_support(&self) -> TradingSupport {
        TradingSupport::none()
            .with_routing(Venue::Krx)
            .with_routing(Venue::Nxt)
            .with_routing(Routing::Smart)
            .with_limit_orders()
            .with_market_orders()
    }
}
