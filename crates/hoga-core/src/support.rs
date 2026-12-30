//! What a client supports within a trait it implements, as a value that can be asked before a
//! call is made (ADR-0003, the `core-support` spec).
//!
//! A trait says which kinds of call a client has. These values say which arguments those
//! calls take: a client that implements [`Trading`](crate::Trading) may still be unable to
//! route an order to one venue. A call outside the supported scope fails with
//! [`ErrorKind::Unsupported`](crate::ErrorKind::Unsupported) before anything is sent; asking
//! first avoids the error.

use crate::{CandlePeriod, Order, OrderType, QuoteSource, Routing, Venue};

#[cfg(test)]
mod tests;

/// Which quote sources and candle periods the market data queries of a client take, and
/// whether it has a list of symbols.
///
/// Get it from [`MarketData::market_data_support`](crate::MarketData::market_data_support).
///
/// ```
/// use hoga_core::{CandlePeriod, MarketDataSupport, QuoteSource, Venue};
///
/// let support = MarketDataSupport::none()
///     .with_source(Venue::Krx)
///     .with_period(CandlePeriod::Day);
///
/// assert!(support.source(Venue::Krx));
/// assert!(!support.source(QuoteSource::Consolidated));
/// assert!(!support.symbol_list());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MarketDataSupport {
    krx: bool,
    nxt: bool,
    consolidated: bool,
    day: bool,
    week: bool,
    month: bool,
    year: bool,
    symbol_list: bool,
    default_source: QuoteSource,
}

impl MarketDataSupport {
    /// Supports nothing. A broker crate starts here and adds what it has, so that a value
    /// added to hoga later is not claimed by a crate that does not know it.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            krx: false,
            nxt: false,
            consolidated: false,
            day: false,
            week: false,
            month: false,
            year: false,
            symbol_list: false,
            default_source: QuoteSource::Venue(Venue::Krx),
        }
    }

    /// Supports every quote source and candle period this version of hoga has, and the list
    /// of symbols. It is what a client that does not say otherwise is taken to support.
    #[must_use]
    pub const fn all() -> Self {
        Self {
            krx: true,
            nxt: true,
            consolidated: true,
            day: true,
            week: true,
            month: true,
            year: true,
            symbol_list: true,
            default_source: QuoteSource::Venue(Venue::Krx),
        }
    }

    /// Adds a quote source.
    #[must_use]
    pub fn with_source(mut self, source: impl Into<QuoteSource>) -> Self {
        *self.source_mut(source.into()) = true;
        self
    }

    /// Adds a candle period.
    #[must_use]
    pub const fn with_period(mut self, period: CandlePeriod) -> Self {
        match period {
            CandlePeriod::Day => self.day = true,
            CandlePeriod::Week => self.week = true,
            CandlePeriod::Month => self.month = true,
            CandlePeriod::Year => self.year = true,
        }
        self
    }

    /// Adds the list of symbols.
    #[must_use]
    pub const fn with_symbol_list(mut self) -> Self {
        self.symbol_list = true;
        self
    }

    /// Sets the quote source a query uses when the caller names none (the broker's default).
    /// It is KRX unless set. It does not add the source to what is supported.
    #[must_use]
    pub fn with_default_source(mut self, source: impl Into<QuoteSource>) -> Self {
        self.default_source = source.into();
        self
    }

    /// The quote source a query uses when the caller names none: `quote`, `order_book`,
    /// `candles`, `minute_candles`, `trades` and `order_books` use it.
    #[must_use]
    pub const fn default_source(&self) -> QuoteSource {
        self.default_source
    }

    /// Whether quotes, order books and candles can be asked of this quote source.
    #[must_use]
    pub fn source(&self, source: impl Into<QuoteSource>) -> bool {
        match source.into() {
            QuoteSource::Venue(Venue::Krx) => self.krx,
            QuoteSource::Venue(Venue::Nxt) => self.nxt,
            QuoteSource::Consolidated => self.consolidated,
        }
    }

    /// Whether candles of this period can be asked for.
    #[must_use]
    pub const fn period(&self, period: CandlePeriod) -> bool {
        match period {
            CandlePeriod::Day => self.day,
            CandlePeriod::Week => self.week,
            CandlePeriod::Month => self.month,
            CandlePeriod::Year => self.year,
        }
    }

    /// Whether [`MarketData::symbols`](crate::MarketData::symbols) returns the list of
    /// symbols.
    #[must_use]
    pub const fn symbol_list(&self) -> bool {
        self.symbol_list
    }

    // Every match here names each variant, so adding one to hoga-core does not compile until
    // it has a place in this value.
    const fn source_mut(&mut self, source: QuoteSource) -> &mut bool {
        match source {
            QuoteSource::Venue(Venue::Krx) => &mut self.krx,
            QuoteSource::Venue(Venue::Nxt) => &mut self.nxt,
            QuoteSource::Consolidated => &mut self.consolidated,
        }
    }
}

/// Which routings and order types the orders of a client take.
///
/// Get it from [`Trading::trading_support`](crate::Trading::trading_support).
///
/// ```
/// use hoga_core::{Order, Price, Quantity, Routing, Symbol, TradingSupport, Venue};
///
/// let support = TradingSupport::none()
///     .with_routing(Venue::Krx)
///     .with_limit_orders();
///
/// let order = Order::buy(Symbol::kr("005930")?, Quantity::from(1_u32))
///     .limit(Price::from(70_000_u32))?;
/// assert!(support.order(&order));
/// assert!(!support.order(&order.on(Venue::Nxt)));
/// assert!(!support.routing(Routing::Smart));
/// # Ok::<(), hoga_core::Error>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TradingSupport {
    krx: bool,
    nxt: bool,
    smart: bool,
    limit: bool,
    market: bool,
    default_routing: Routing,
}

impl TradingSupport {
    /// Supports nothing. A broker crate starts here and adds what it has, so that a value
    /// added to hoga later is not claimed by a crate that does not know it.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            krx: false,
            nxt: false,
            smart: false,
            limit: false,
            market: false,
            default_routing: Routing::Venue(Venue::Krx),
        }
    }

    /// Supports every routing and order type this version of hoga has. It is what a client
    /// that does not say otherwise is taken to support.
    #[must_use]
    pub const fn all() -> Self {
        Self {
            krx: true,
            nxt: true,
            smart: true,
            limit: true,
            market: true,
            default_routing: Routing::Venue(Venue::Krx),
        }
    }

    /// Adds a routing.
    #[must_use]
    pub fn with_routing(mut self, routing: impl Into<Routing>) -> Self {
        match routing.into() {
            Routing::Venue(Venue::Krx) => self.krx = true,
            Routing::Venue(Venue::Nxt) => self.nxt = true,
            Routing::Smart => self.smart = true,
        }
        self
    }

    /// Sets where an order goes when it names no routing (the broker's default). It is KRX
    /// unless set. It does not add the routing to what is supported.
    #[must_use]
    pub fn with_default_routing(mut self, routing: impl Into<Routing>) -> Self {
        self.default_routing = routing.into();
        self
    }

    /// Where an order goes when it names no routing.
    #[must_use]
    pub const fn default_routing(&self) -> Routing {
        self.default_routing
    }

    /// Adds limit orders.
    #[must_use]
    pub const fn with_limit_orders(mut self) -> Self {
        self.limit = true;
        self
    }

    /// Adds market orders.
    #[must_use]
    pub const fn with_market_orders(mut self) -> Self {
        self.market = true;
        self
    }

    /// Whether an order can be sent with this routing.
    #[must_use]
    pub fn routing(&self, routing: impl Into<Routing>) -> bool {
        match routing.into() {
            Routing::Venue(Venue::Krx) => self.krx,
            Routing::Venue(Venue::Nxt) => self.nxt,
            Routing::Smart => self.smart,
        }
    }

    /// Whether an order of this type can be placed. The price of a limit order is not looked
    /// at.
    #[must_use]
    pub const fn order_type(&self, order_type: &OrderType) -> bool {
        match order_type {
            OrderType::Limit(_) => self.limit,
            OrderType::Market => self.market,
        }
    }

    /// Whether this order can be placed: both its routing and its order type are supported.
    /// An order that names no routing goes by the default routing. It says nothing about the
    /// symbol, the price or the account.
    #[must_use]
    pub fn order(&self, order: &Order) -> bool {
        self.routing(order.routing().unwrap_or(self.default_routing))
            && self.order_type(&order.order_type())
    }
}
