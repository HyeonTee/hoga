//! What the Toss Securities client supports within the common traits, as values (ADR-0003,
//! the `toss-traits` spec).

use hoga_core::{
    CandlePeriod, LiveMode, MarketDataSupport, OrdersAllowed, QuoteSource, Routing, TradingSupport,
};

use crate::account::TossAccount;
use crate::client::Toss;

/// The market data Toss Securities serves through hoga (TOSS-TRAIT-6).
fn market_data() -> MarketDataSupport {
    MarketDataSupport::none()
        .with_source(QuoteSource::Consolidated)
        .with_default_source(QuoteSource::Consolidated)
        .with_period(CandlePeriod::Day)
        .with_symbol_list()
}

impl<M: LiveMode> Toss<M> {
    /// Which quote sources and candle periods the market data queries take, and whether there
    /// is a list of symbols.
    ///
    /// Toss Securities serves the consolidated feed of KRX and NXT only, which is also the
    /// source a query uses when it names none, daily candles and the list of symbols.
    ///
    /// ```no_run
    /// use hoga_toss::{QuoteSource, Toss, Venue};
    ///
    /// # fn example(toss: &Toss) {
    /// let support = toss.market_data_support();
    /// assert!(support.source(QuoteSource::Consolidated));
    /// assert!(!support.source(Venue::Krx));
    /// assert_eq!(support.default_source(), QuoteSource::Consolidated);
    /// # }
    /// ```
    #[must_use]
    pub fn market_data_support(&self) -> MarketDataSupport {
        market_data()
    }
}

impl<M: LiveMode> TossAccount<M> {
    /// Which quote sources and candle periods the market data queries take: the same as
    /// [`Toss::market_data_support`].
    ///
    /// ```no_run
    /// use hoga_toss::{CandlePeriod, LiveReadOnly, TossAccount};
    ///
    /// # fn example(account: &TossAccount<LiveReadOnly>) {
    /// assert!(account.market_data_support().period(CandlePeriod::Day));
    /// # }
    /// ```
    #[must_use]
    pub fn market_data_support(&self) -> MarketDataSupport {
        market_data()
    }
}

impl<M: LiveMode + OrdersAllowed> TossAccount<M> {
    /// Which routings and order types [`place`](Self::place) takes.
    ///
    /// Limit and market orders by the smart order routing of Toss Securities, which is also
    /// where an order goes when it names no routing. An order that names a venue is not
    /// supported.
    ///
    /// ```no_run
    /// use hoga_toss::{LiveTrading, Routing, TossAccount, Venue};
    ///
    /// # fn example(account: &TossAccount<LiveTrading>) {
    /// let support = account.trading_support();
    /// assert!(support.routing(Routing::Smart));
    /// assert!(!support.routing(Venue::Krx));
    /// assert_eq!(support.default_routing(), Routing::Smart);
    /// # }
    /// ```
    #[must_use]
    pub fn trading_support(&self) -> TradingSupport {
        TradingSupport::none()
            .with_routing(Routing::Smart)
            .with_default_routing(Routing::Smart)
            .with_limit_orders()
            .with_market_orders()
    }
}
