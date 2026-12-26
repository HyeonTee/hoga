//! The common interface of `hoga-core`, implemented for Kiwoom Securities (ADR-0003, the `kiwoom-traits` spec).
//!
//! Each method hands the call to the inherent method of the same name, so calling through a
//! trait and calling directly do the same thing.

use std::ops::RangeInclusive;

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::Date;
use hoga_core::realtime::Subscription;
use hoga_core::{
    Account, BuyingPower, Candle, CandlePeriod, ListedSymbol, MarketData, MinuteCandle, Mode,
    Order, OrderBook, OrderRecord, OrderRef, OrderType, OrderUpdate, OrdersAllowed, Portfolio,
    Price, Quote, QuoteSource, RealtimeMarketData, RealtimeOrders, Result, Symbol, Trade, Trading,
};
use hoga_core::{MarketDataSupport, TradingSupport};

use crate::client::Kiwoom;
use crate::realtime::Realtime;
impl<M: Mode> MarketData for Kiwoom<M> {
    async fn quote_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Quote> {
        Kiwoom::quote_on(self, symbol, source).await
    }

    async fn order_book_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> Result<OrderBook> {
        Kiwoom::order_book_on(self, symbol, source).await
    }

    async fn candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>> {
        Kiwoom::candles_on(self, symbol, source, period, dates).await
    }

    async fn minute_candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
        date: Date,
    ) -> Result<Vec<MinuteCandle>> {
        Kiwoom::minute_candles_on(self, symbol, source, date).await
    }

    async fn symbols(&self) -> Result<Vec<ListedSymbol>> {
        Kiwoom::symbols(self).await
    }

    fn market_data_support(&self) -> MarketDataSupport {
        Kiwoom::market_data_support(self)
    }
}

impl<M: Mode> Account for Kiwoom<M> {
    async fn portfolio(&self) -> Result<Portfolio> {
        Kiwoom::portfolio(self).await
    }

    async fn buying_power(&self, symbol: Symbol, order_type: OrderType) -> Result<BuyingPower> {
        Kiwoom::buying_power(self, symbol, order_type).await
    }

    async fn orders(&self) -> Result<Vec<OrderRecord>> {
        Kiwoom::orders(self).await
    }

    async fn find_orders(&self, order: &Order, since: Timestamp) -> Result<Vec<OrderRecord>> {
        Kiwoom::find_orders(self, order, since).await
    }
}

impl<M: OrdersAllowed> Trading for Kiwoom<M> {
    async fn place(&self, order: &Order) -> Result<OrderRef> {
        Kiwoom::place(self, order).await
    }

    async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef> {
        Kiwoom::amend(self, order, price).await
    }

    async fn cancel(&self, order: &OrderRef) -> Result<()> {
        Kiwoom::cancel(self, order).await
    }

    fn trading_support(&self) -> TradingSupport {
        Kiwoom::trading_support(self)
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
}

impl RealtimeOrders for Realtime {
    async fn order_updates(&self) -> Result<Subscription<OrderUpdate>> {
        Realtime::order_updates(self).await
    }
}

#[cfg(test)]
mod tests;
