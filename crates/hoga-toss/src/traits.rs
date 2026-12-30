//! The common interface of `hoga-core`, implemented for Toss Securities (ADR-0003, the
//! `toss-traits` spec).
//!
//! Each method hands the call to the inherent method of the same name, so calling through a
//! trait and calling directly do the same thing. An account handle answers the market data
//! queries through its client, so that it is a whole `Broker` by itself.

use std::ops::RangeInclusive;

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::Date;
use hoga_core::realtime::Subscription;
use hoga_core::{
    Account, BuyingPower, Candle, CandlePeriod, ListedSymbol, LiveMode, MarketData,
    MarketDataSupport, MinuteCandle, Order, OrderBook, OrderRecord, OrderRef, OrderType,
    OrderUpdate, OrdersAllowed, Portfolio, Price, Quote, QuoteSource, RealtimeMarketData,
    RealtimeOrders, Result, Symbol, Trade, Trading, TradingSupport,
};

use crate::account::TossAccount;
use crate::client::Toss;
use crate::realtime::{Realtime, TossOrders};

impl<M: LiveMode> MarketData for Toss<M> {
    async fn quote_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Quote> {
        Toss::quote_on(self, symbol, source).await
    }

    async fn order_book_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> Result<OrderBook> {
        Toss::order_book_on(self, symbol, source).await
    }

    async fn candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>> {
        Toss::candles_on(self, symbol, source, period, dates).await
    }

    async fn minute_candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
        date: Date,
    ) -> Result<Vec<MinuteCandle>> {
        Toss::minute_candles_on(self, symbol, source, date).await
    }

    async fn symbols(&self) -> Result<Vec<ListedSymbol>> {
        Toss::symbols(self).await
    }

    fn market_data_support(&self) -> MarketDataSupport {
        Toss::market_data_support(self)
    }
}

impl<M: LiveMode> MarketData for TossAccount<M> {
    async fn quote_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Quote> {
        self.client().quote_on(symbol, source).await
    }

    async fn order_book_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> Result<OrderBook> {
        self.client().order_book_on(symbol, source).await
    }

    async fn candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>> {
        self.client()
            .candles_on(symbol, source, period, dates)
            .await
    }

    async fn minute_candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
        date: Date,
    ) -> Result<Vec<MinuteCandle>> {
        self.client().minute_candles_on(symbol, source, date).await
    }

    async fn symbols(&self) -> Result<Vec<ListedSymbol>> {
        self.client().symbols().await
    }

    fn market_data_support(&self) -> MarketDataSupport {
        TossAccount::market_data_support(self)
    }
}

impl<M: LiveMode> Account for TossAccount<M> {
    async fn portfolio(&self) -> Result<Portfolio> {
        TossAccount::portfolio(self).await
    }

    async fn buying_power(&self, symbol: Symbol, order_type: OrderType) -> Result<BuyingPower> {
        TossAccount::buying_power(self, symbol, order_type).await
    }

    async fn orders(&self) -> Result<Vec<OrderRecord>> {
        TossAccount::orders(self).await
    }

    async fn find_orders(&self, order: &Order, since: Timestamp) -> Result<Vec<OrderRecord>> {
        TossAccount::find_orders(self, order, since).await
    }
}

impl<M: LiveMode + OrdersAllowed> Trading for TossAccount<M> {
    async fn place(&self, order: &Order) -> Result<OrderRef> {
        TossAccount::place(self, order).await
    }

    async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef> {
        TossAccount::amend(self, order, price).await
    }

    async fn cancel(&self, order: &OrderRef) -> Result<()> {
        TossAccount::cancel(self, order).await
    }

    fn trading_support(&self) -> TradingSupport {
        TossAccount::trading_support(self)
    }
}

impl RealtimeMarketData for Realtime {
    async fn trades_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Subscription<Trade>> {
        Realtime::trades_on(self, symbols, source).await
    }

    async fn order_books_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Subscription<OrderBook>> {
        Realtime::order_books_on(self, symbols, source).await
    }

    /// The consolidated feed, the only source of Toss Securities (TOSS-TRAIT-7).
    fn default_source(&self) -> QuoteSource {
        QuoteSource::Consolidated
    }
}

impl RealtimeOrders for TossOrders {
    async fn order_updates(&self) -> Result<Subscription<OrderUpdate>> {
        TossOrders::order_updates(self).await
    }
}

#[cfg(test)]
mod tests;
