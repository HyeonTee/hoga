//! The common interface of `hoga-core`, implemented for Korea Investment & Securities (KIS) (ADR-0003, the `kis-traits` spec).
//!
//! Each method hands the call to the inherent method of the same name, so calling through a
//! trait and calling directly do the same thing.

use std::ops::RangeInclusive;

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::Date;
use hoga_core::realtime::Subscription;
use hoga_core::{
    Account, BuyingPower, Candle, CandlePeriod, ListedSymbol, MarketData, MarketDataSupport,
    MinuteCandle, Mode, Order, OrderBook, OrderRecord, OrderRef, OrderType, OrderUpdate,
    OrdersAllowed, Portfolio, Price, Quote, QuoteSource, RealtimeMarketData, RealtimeOrders,
    Result, Symbol, Trade, Trading, TradingSupport,
};

#[cfg(not(feature = "symbols"))]
use hoga_core::{Error, ErrorKind};

use crate::account::KisAccount;
use crate::client::Kis;
use crate::realtime::{KisOrders, Realtime};
impl<M: Mode> MarketData for Kis<M> {
    async fn quote_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Quote> {
        Kis::quote_on(self, symbol, source).await
    }

    async fn order_book_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> Result<OrderBook> {
        Kis::order_book_on(self, symbol, source).await
    }

    async fn candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>> {
        Kis::candles_on(self, symbol, source, period, dates).await
    }

    async fn minute_candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
        date: Date,
    ) -> Result<Vec<MinuteCandle>> {
        Kis::minute_candles_on(self, symbol, source, date).await
    }

    /// Without the `symbols` feature this is an `Unsupported` error (KIS-TRAIT-3).
    async fn symbols(&self) -> Result<Vec<ListedSymbol>> {
        #[cfg(feature = "symbols")]
        {
            Kis::symbols(self).await
        }
        #[cfg(not(feature = "symbols"))]
        {
            Err(Error::new(
                ErrorKind::Unsupported,
                "the list of symbols needs the `symbols` feature of hoga-kis",
            ))
        }
    }

    fn market_data_support(&self) -> MarketDataSupport {
        Kis::market_data_support(self)
    }
}

/// The account handle serves market data through its client, so that it is a
/// [`Broker`](hoga_core::Broker) by itself (KIS-TRAIT-2).
impl<M: Mode> MarketData for KisAccount<M> {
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

    /// Without the `symbols` feature this is an `Unsupported` error (KIS-TRAIT-3).
    async fn symbols(&self) -> Result<Vec<ListedSymbol>> {
        #[cfg(feature = "symbols")]
        {
            Kis::symbols(self.client()).await
        }
        #[cfg(not(feature = "symbols"))]
        {
            Err(Error::new(
                ErrorKind::Unsupported,
                "the list of symbols needs the `symbols` feature of hoga-kis",
            ))
        }
    }

    fn market_data_support(&self) -> MarketDataSupport {
        Kis::market_data_support(self.client())
    }
}

impl<M: Mode> Account for KisAccount<M> {
    async fn portfolio(&self) -> Result<Portfolio> {
        KisAccount::portfolio(self).await
    }

    async fn buying_power(&self, symbol: Symbol, order_type: OrderType) -> Result<BuyingPower> {
        KisAccount::buying_power(self, symbol, order_type).await
    }

    async fn orders(&self) -> Result<Vec<OrderRecord>> {
        KisAccount::orders(self).await
    }

    async fn find_orders(&self, order: &Order, since: Timestamp) -> Result<Vec<OrderRecord>> {
        KisAccount::find_orders(self, order, since).await
    }
}

impl<M: OrdersAllowed> Trading for KisAccount<M> {
    async fn place(&self, order: &Order) -> Result<OrderRef> {
        KisAccount::place(self, order).await
    }

    async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef> {
        KisAccount::amend(self, order, price).await
    }

    async fn cancel(&self, order: &OrderRef) -> Result<()> {
        KisAccount::cancel(self, order).await
    }

    fn trading_support(&self) -> TradingSupport {
        KisAccount::trading_support(self)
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

impl RealtimeOrders for KisOrders {
    async fn order_updates(&self) -> Result<Subscription<OrderUpdate>> {
        KisOrders::order_updates(self).await
    }
}

#[cfg(test)]
mod tests;
