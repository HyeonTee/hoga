//! The common traits, implemented by handing each call to the state (TEST-FAKE-1).

use std::ops::RangeInclusive;

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::Date;
use hoga_core::realtime::Subscription;
use hoga_core::{
    Account, BuyingPower, Candle, CandlePeriod, ListedSymbol, MarketData, MinuteCandle, Order,
    OrderBook, OrderRecord, OrderRef, OrderType, OrderUpdate, Portfolio, Price, Quote, QuoteSource,
    RealtimeMarketData, RealtimeOrders, Result, Symbol, Trade, Trading,
};

use crate::{Call, FakeBroker};

impl MarketData for FakeBroker {
    async fn quote_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Quote> {
        let source = source.into();
        self.query(Call::Quote, |state| state.quote(symbol, source))
    }

    async fn order_book_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> Result<OrderBook> {
        let source = source.into();
        self.query(Call::OrderBook, |state| state.order_book(symbol, source))
    }

    async fn candles_on(
        &self,
        symbol: Symbol,
        _source: impl Into<QuoteSource> + Send,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>> {
        self.query(Call::Candles, |state| {
            Ok(state.candles(symbol, period, &dates))
        })
    }

    async fn minute_candles_on(
        &self,
        symbol: Symbol,
        _source: impl Into<QuoteSource> + Send,
        date: Date,
    ) -> Result<Vec<MinuteCandle>> {
        self.query(Call::MinuteCandles, |state| {
            Ok(state.minute_candles(symbol, date))
        })
    }

    async fn symbols(&self) -> Result<Vec<ListedSymbol>> {
        self.query(Call::Symbols, |state| Ok(state.symbols()))
    }
}

impl Account for FakeBroker {
    async fn portfolio(&self) -> Result<Portfolio> {
        self.query(Call::Portfolio, |state| Ok(state.portfolio()))
    }

    async fn buying_power(&self, symbol: Symbol, order_type: OrderType) -> Result<BuyingPower> {
        self.query(Call::BuyingPower, |state| {
            state.buying_power(symbol, order_type)
        })
    }

    async fn orders(&self) -> Result<Vec<OrderRecord>> {
        self.query(Call::Orders, |state| Ok(state.orders()))
    }

    async fn find_orders(&self, order: &Order, since: Timestamp) -> Result<Vec<OrderRecord>> {
        self.query(Call::FindOrders, |state| state.find_orders(order, since))
    }
}

impl Trading for FakeBroker {
    async fn place(&self, order: &Order) -> Result<OrderRef> {
        self.mutate(Call::Place, |state| state.place(order))
    }

    async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef> {
        self.mutate(Call::Amend, |state| state.amend(order, price))
    }

    async fn cancel(&self, order: &OrderRef) -> Result<()> {
        self.mutate(Call::Cancel, |state| state.cancel(order))
    }
}

impl RealtimeMarketData for FakeBroker {
    async fn trades_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Subscription<Trade>> {
        let source = source.into();
        self.query(Call::Trades, |state| {
            state.subscribe_trades(symbols, source)
        })
    }

    async fn order_books_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource> + Send,
    ) -> Result<Subscription<OrderBook>> {
        let source = source.into();
        self.query(Call::OrderBooks, |state| {
            state.subscribe_order_books(symbols, source)
        })
    }
}

impl RealtimeOrders for FakeBroker {
    async fn order_updates(&self) -> Result<Subscription<OrderUpdate>> {
        self.query(Call::OrderUpdates, |state| {
            Ok(state.subscribe_order_updates())
        })
    }
}
