//! The common interface: what a program can ask of any broker (ADR-0003, the `core-traits`
//! spec).
//!
//! A broker client implements the traits for what it supports, so code that uses a feature a
//! broker lacks does not compile. Code written against the traits runs against every broker:
//!
//! ```
//! use hoga_core::{Broker, Result, Symbol};
//!
//! async fn value_after_quote(broker: &impl Broker, symbol: Symbol) -> Result<()> {
//!     let quote = broker.quote(symbol).await?;
//!     let portfolio = broker.portfolio().await?;
//!     println!("{} trades at {}, positions worth {}", symbol, quote.price, portfolio.balance.valuation);
//!     Ok(())
//! }
//! ```
//!
//! The traits use static dispatch. To choose a broker at run time, hold it as a `dyn`
//! companion (`Box<dyn DynBroker>`): the box implements [`Broker`] too, so the same code takes
//! it, and only then does a call pay for a boxed future.

use std::ops::RangeInclusive;
use std::sync::Arc;

use jiff::Timestamp;
use jiff::civil::Date;

use crate::realtime::Subscription;
use crate::{
    BoxFuture, BuyingPower, Candle, CandlePeriod, ListedSymbol, MarketDataSupport, MinuteCandle,
    Order, OrderBook, OrderRecord, OrderRef, OrderType, OrderUpdate, Portfolio, Price, Quote,
    QuoteSource, Result, Symbol, Trade, TradingSupport, Venue,
};

#[cfg(test)]
mod tests;

/// Quotes, order books, candles and the list of listed symbols.
///
/// Each query comes in two forms: `quote_on` takes the quote source, and `quote` asks the
/// broker's default source ([`MarketDataSupport::default_source`]: KRX unless the broker says
/// otherwise). An
/// implementation writes the `_on` form and [`symbols`](Self::symbols); the short forms are
/// provided.
///
/// A broker that cannot serve a source, a period or a market returns an
/// [`ErrorKind::Unsupported`](crate::ErrorKind::Unsupported) error without sending a request.
///
/// ```
/// use hoga_core::{MarketData, Result, Symbol, Venue};
///
/// async fn spread(market: &impl MarketData, symbol: Symbol) -> Result<()> {
///     let krx = market.quote(symbol).await?;
///     let nxt = market.quote_on(symbol, Venue::Nxt).await?;
///     println!("KRX {} NXT {}", krx.price, nxt.price);
///     Ok(())
/// }
/// ```
pub trait MarketData: Send + Sync {
    /// Queries the quote of a symbol from the chosen quote source.
    fn quote_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> impl Future<Output = Result<Quote>> + Send;

    /// Queries the quote of a symbol from the broker's default source.
    fn quote(&self, symbol: Symbol) -> impl Future<Output = Result<Quote>> + Send {
        self.quote_on(symbol, self.market_data_support().default_source())
    }

    /// Queries the order book of a symbol from the chosen quote source.
    fn order_book_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
    ) -> impl Future<Output = Result<OrderBook>> + Send;

    /// Queries the order book of a symbol from the broker's default source.
    fn order_book(&self, symbol: Symbol) -> impl Future<Output = Result<OrderBook>> + Send {
        self.order_book_on(symbol, self.market_data_support().default_source())
    }

    /// Queries the candles of the chosen quote source whose date falls in `dates`, oldest first.
    fn candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> impl Future<Output = Result<Vec<Candle>>> + Send;

    /// Queries the candles whose date falls in `dates` from the broker's default source,
    /// oldest first.
    fn candles(
        &self,
        symbol: Symbol,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> impl Future<Output = Result<Vec<Candle>>> + Send {
        self.candles_on(
            symbol,
            self.market_data_support().default_source(),
            period,
            dates,
        )
    }

    /// Queries the one-minute candles of a day from the chosen quote source, oldest first.
    fn minute_candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource> + Send,
        date: Date,
    ) -> impl Future<Output = Result<Vec<MinuteCandle>>> + Send;

    /// Queries the one-minute candles of a day from the broker's default source, oldest
    /// first.
    fn minute_candles(
        &self,
        symbol: Symbol,
        date: Date,
    ) -> impl Future<Output = Result<Vec<MinuteCandle>>> + Send {
        self.minute_candles_on(symbol, self.market_data_support().default_source(), date)
    }

    /// Returns every symbol the broker lists.
    fn symbols(&self) -> impl Future<Output = Result<Vec<ListedSymbol>>> + Send;

    /// Which quote sources and candle periods these queries take, and whether there is a list
    /// of symbols. A query outside it fails with
    /// [`ErrorKind::Unsupported`](crate::ErrorKind::Unsupported) before anything is sent.
    ///
    /// The provided method answers that everything is supported.
    fn market_data_support(&self) -> MarketDataSupport {
        MarketDataSupport::all()
    }
}

/// Implements [`MarketData`] for a pointer to a value that implements it.
macro_rules! forward_market_data {
    ($($pointer:ty),+) => {
        $(
        impl<T: MarketData + ?Sized> MarketData for $pointer {
            fn quote_on(
                &self,
                symbol: Symbol,
                source: impl Into<QuoteSource> + Send,
            ) -> impl Future<Output = Result<Quote>> + Send {
                (**self).quote_on(symbol, source)
            }

            fn quote(&self, symbol: Symbol) -> impl Future<Output = Result<Quote>> + Send {
                (**self).quote(symbol)
            }

            fn order_book_on(
                &self,
                symbol: Symbol,
                source: impl Into<QuoteSource> + Send,
            ) -> impl Future<Output = Result<OrderBook>> + Send {
                (**self).order_book_on(symbol, source)
            }

            fn order_book(&self, symbol: Symbol) -> impl Future<Output = Result<OrderBook>> + Send {
                (**self).order_book(symbol)
            }

            fn candles_on(
                &self,
                symbol: Symbol,
                source: impl Into<QuoteSource> + Send,
                period: CandlePeriod,
                dates: RangeInclusive<Date>,
            ) -> impl Future<Output = Result<Vec<Candle>>> + Send {
                (**self).candles_on(symbol, source, period, dates)
            }

            fn candles(
                &self,
                symbol: Symbol,
                period: CandlePeriod,
                dates: RangeInclusive<Date>,
            ) -> impl Future<Output = Result<Vec<Candle>>> + Send {
                (**self).candles(symbol, period, dates)
            }

            fn minute_candles_on(
                &self,
                symbol: Symbol,
                source: impl Into<QuoteSource> + Send,
                date: Date,
            ) -> impl Future<Output = Result<Vec<MinuteCandle>>> + Send {
                (**self).minute_candles_on(symbol, source, date)
            }

            fn minute_candles(
                &self,
                symbol: Symbol,
                date: Date,
            ) -> impl Future<Output = Result<Vec<MinuteCandle>>> + Send {
                (**self).minute_candles(symbol, date)
            }

            fn symbols(&self) -> impl Future<Output = Result<Vec<ListedSymbol>>> + Send {
                (**self).symbols()
            }

            fn market_data_support(&self) -> MarketDataSupport {
                (**self).market_data_support()
            }
        }
        )+
    };
}

forward_market_data!(&T, Box<T>, Arc<T>);

/// [`MarketData`] in a form that can be used as `dyn` (ADR-0003).
///
/// Every type that implements [`MarketData`] implements this, and `dyn DynMarketData` implements
/// [`MarketData`], so there is nothing to call here: hold a `Box<dyn DynMarketData>` or an
/// `Arc<dyn DynMarketData>` and use the methods of [`MarketData`] on it. Each call allocates a boxed
/// future.
pub trait DynMarketData: Send + Sync {
    /// [`MarketData::quote_on`] with a boxed future.
    fn dyn_quote_on<'a>(
        &'a self,
        symbol: Symbol,
        source: QuoteSource,
    ) -> BoxFuture<'a, Result<Quote>>;

    /// [`MarketData::order_book_on`] with a boxed future.
    fn dyn_order_book_on<'a>(
        &'a self,
        symbol: Symbol,
        source: QuoteSource,
    ) -> BoxFuture<'a, Result<OrderBook>>;

    /// [`MarketData::candles_on`] with a boxed future.
    fn dyn_candles_on<'a>(
        &'a self,
        symbol: Symbol,
        source: QuoteSource,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> BoxFuture<'a, Result<Vec<Candle>>>;

    /// [`MarketData::minute_candles_on`] with a boxed future.
    fn dyn_minute_candles_on<'a>(
        &'a self,
        symbol: Symbol,
        source: QuoteSource,
        date: Date,
    ) -> BoxFuture<'a, Result<Vec<MinuteCandle>>>;

    /// [`MarketData::symbols`] with a boxed future.
    fn dyn_symbols<'a>(&'a self) -> BoxFuture<'a, Result<Vec<ListedSymbol>>>;

    /// [`MarketData::market_data_support`].
    fn dyn_market_data_support(&self) -> MarketDataSupport;
}

impl<T: MarketData> DynMarketData for T {
    fn dyn_quote_on<'a>(
        &'a self,
        symbol: Symbol,
        source: QuoteSource,
    ) -> BoxFuture<'a, Result<Quote>> {
        Box::pin(MarketData::quote_on(self, symbol, source))
    }

    fn dyn_order_book_on<'a>(
        &'a self,
        symbol: Symbol,
        source: QuoteSource,
    ) -> BoxFuture<'a, Result<OrderBook>> {
        Box::pin(MarketData::order_book_on(self, symbol, source))
    }

    fn dyn_candles_on<'a>(
        &'a self,
        symbol: Symbol,
        source: QuoteSource,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> BoxFuture<'a, Result<Vec<Candle>>> {
        Box::pin(MarketData::candles_on(self, symbol, source, period, dates))
    }

    fn dyn_minute_candles_on<'a>(
        &'a self,
        symbol: Symbol,
        source: QuoteSource,
        date: Date,
    ) -> BoxFuture<'a, Result<Vec<MinuteCandle>>> {
        Box::pin(MarketData::minute_candles_on(self, symbol, source, date))
    }

    fn dyn_symbols<'a>(&'a self) -> BoxFuture<'a, Result<Vec<ListedSymbol>>> {
        Box::pin(MarketData::symbols(self))
    }

    fn dyn_market_data_support(&self) -> MarketDataSupport {
        MarketData::market_data_support(self)
    }
}

/// Implements [`MarketData`] for a `dyn` companion, so that it is used like any other broker.
macro_rules! dyn_market_data {
    ($($companion:ident),+) => {
        $(
        impl MarketData for dyn $companion + '_ {
            async fn quote_on(
                &self,
                symbol: Symbol,
                source: impl Into<QuoteSource> + Send,
            ) -> Result<Quote> {
                self.dyn_quote_on(symbol, source.into()).await
            }

            async fn order_book_on(
                &self,
                symbol: Symbol,
                source: impl Into<QuoteSource> + Send,
            ) -> Result<OrderBook> {
                self.dyn_order_book_on(symbol, source.into()).await
            }

            async fn candles_on(
                &self,
                symbol: Symbol,
                source: impl Into<QuoteSource> + Send,
                period: CandlePeriod,
                dates: RangeInclusive<Date>,
            ) -> Result<Vec<Candle>> {
                self.dyn_candles_on(symbol, source.into(), period, dates)
                    .await
            }

            async fn minute_candles_on(
                &self,
                symbol: Symbol,
                source: impl Into<QuoteSource> + Send,
                date: Date,
            ) -> Result<Vec<MinuteCandle>> {
                self.dyn_minute_candles_on(symbol, source.into(), date)
                    .await
            }

            async fn symbols(&self) -> Result<Vec<ListedSymbol>> {
                self.dyn_symbols().await
            }

            fn market_data_support(&self) -> MarketDataSupport {
                self.dyn_market_data_support()
            }
        }
        )+
    };
}

dyn_market_data!(DynMarketData, DynBroker);

/// What one account holds, what it can buy, and the orders it has placed.
///
/// The value that implements this stands for one account, so no method takes an account
/// (ADR-0003). Order history is here and not in [`Trading`], so a client that may not place
/// orders can still see its own.
///
/// ```
/// use hoga_core::{Account, Result};
///
/// async fn show(account: &impl Account) -> Result<()> {
///     for position in account.portfolio().await?.positions {
///         println!("{} {}", position.symbol, position.quantity);
///     }
///     Ok(())
/// }
/// ```
pub trait Account: Send + Sync {
    /// Queries the balance and positions of the account.
    fn portfolio(&self) -> impl Future<Output = Result<Portfolio>> + Send;

    /// Queries how much of a symbol the account can buy with an order of the given type.
    fn buying_power(
        &self,
        symbol: Symbol,
        order_type: OrderType,
    ) -> impl Future<Output = Result<BuyingPower>> + Send;

    /// Queries the orders the account placed today.
    fn orders(&self) -> impl Future<Output = Result<Vec<OrderRecord>>> + Send;

    /// Returns today's orders that could be the given order, sent at or after `since`.
    ///
    /// This is how to learn what happened to an order whose outcome is unknown
    /// ([`ErrorKind::OrderOutcomeUnknown`](crate::ErrorKind::OrderOutcomeUnknown), ADR-0007).
    fn find_orders(
        &self,
        order: &Order,
        since: Timestamp,
    ) -> impl Future<Output = Result<Vec<OrderRecord>>> + Send;
}

/// Implements [`Account`] for a pointer to a value that implements it.
macro_rules! forward_account {
    ($($pointer:ty),+) => {
        $(
        impl<T: Account + ?Sized> Account for $pointer {
            fn portfolio(&self) -> impl Future<Output = Result<Portfolio>> + Send {
                (**self).portfolio()
            }

            fn buying_power(
                &self,
                symbol: Symbol,
                order_type: OrderType,
            ) -> impl Future<Output = Result<BuyingPower>> + Send {
                (**self).buying_power(symbol, order_type)
            }

            fn orders(&self) -> impl Future<Output = Result<Vec<OrderRecord>>> + Send {
                (**self).orders()
            }

            fn find_orders(
                &self,
                order: &Order,
                since: Timestamp,
            ) -> impl Future<Output = Result<Vec<OrderRecord>>> + Send {
                (**self).find_orders(order, since)
            }
        }
        )+
    };
}

forward_account!(&T, Box<T>, Arc<T>);

/// [`Account`] in a form that can be used as `dyn` (ADR-0003).
///
/// Every type that implements [`Account`] implements this, and `dyn DynAccount` implements
/// [`Account`], so there is nothing to call here: hold a `Box<dyn DynAccount>` or an
/// `Arc<dyn DynAccount>` and use the methods of [`Account`] on it. Each call allocates a boxed
/// future.
pub trait DynAccount: Send + Sync {
    /// [`Account::portfolio`] with a boxed future.
    fn dyn_portfolio<'a>(&'a self) -> BoxFuture<'a, Result<Portfolio>>;

    /// [`Account::buying_power`] with a boxed future.
    fn dyn_buying_power<'a>(
        &'a self,
        symbol: Symbol,
        order_type: OrderType,
    ) -> BoxFuture<'a, Result<BuyingPower>>;

    /// [`Account::orders`] with a boxed future.
    fn dyn_orders<'a>(&'a self) -> BoxFuture<'a, Result<Vec<OrderRecord>>>;

    /// [`Account::find_orders`] with a boxed future.
    fn dyn_find_orders<'a>(
        &'a self,
        order: &'a Order,
        since: Timestamp,
    ) -> BoxFuture<'a, Result<Vec<OrderRecord>>>;
}

impl<T: Account> DynAccount for T {
    fn dyn_portfolio<'a>(&'a self) -> BoxFuture<'a, Result<Portfolio>> {
        Box::pin(Account::portfolio(self))
    }

    fn dyn_buying_power<'a>(
        &'a self,
        symbol: Symbol,
        order_type: OrderType,
    ) -> BoxFuture<'a, Result<BuyingPower>> {
        Box::pin(Account::buying_power(self, symbol, order_type))
    }

    fn dyn_orders<'a>(&'a self) -> BoxFuture<'a, Result<Vec<OrderRecord>>> {
        Box::pin(Account::orders(self))
    }

    fn dyn_find_orders<'a>(
        &'a self,
        order: &'a Order,
        since: Timestamp,
    ) -> BoxFuture<'a, Result<Vec<OrderRecord>>> {
        Box::pin(Account::find_orders(self, order, since))
    }
}

/// Implements [`Account`] for a `dyn` companion, so that it is used like any other broker.
macro_rules! dyn_account {
    ($($companion:ident),+) => {
        $(
        impl Account for dyn $companion + '_ {
            async fn portfolio(&self) -> Result<Portfolio> {
                self.dyn_portfolio().await
            }

            async fn buying_power(&self, symbol: Symbol, order_type: OrderType) -> Result<BuyingPower> {
                self.dyn_buying_power(symbol, order_type).await
            }

            async fn orders(&self) -> Result<Vec<OrderRecord>> {
                self.dyn_orders().await
            }

            async fn find_orders(&self, order: &Order, since: Timestamp) -> Result<Vec<OrderRecord>> {
                self.dyn_find_orders(order, since).await
            }
        }
        )+
    };
}

dyn_account!(DynAccount, DynBroker);

/// Placing, amending and cancelling orders: the requests that change an account.
///
/// None of these requests is ever sent twice by hoga (ADR-0007). A client that may not place
/// orders does not implement this trait (ADR-0006).
///
/// ```
/// use hoga_core::{Order, Price, Quantity, Result, Symbol, Trading};
///
/// async fn buy_one(broker: &impl Trading, symbol: Symbol, price: Price) -> Result<()> {
///     let order = Order::buy(symbol, Quantity::from(1_u32)).limit(price)?;
///     let placed = broker.place(&order).await?;
///     broker.cancel(&placed).await
/// }
/// ```
///
/// A value that does not implement the trait cannot be used where it is asked for
/// (CORE-TRAIT-7):
///
/// ```compile_fail
/// use hoga_core::{MarketData, Trading};
///
/// fn trade(_: &impl Trading) {}
///
/// fn only_quotes(market: &impl MarketData) {
///     trade(market);
/// }
/// ```
pub trait Trading: Send + Sync {
    /// Places an order and returns the reference to it.
    fn place(&self, order: &Order) -> impl Future<Output = Result<OrderRef>> + Send;

    /// Changes the price of an open order and returns the reference to the amended order.
    fn amend(
        &self,
        order: &OrderRef,
        price: Price,
    ) -> impl Future<Output = Result<OrderRef>> + Send;

    /// Cancels what is left of an open order.
    fn cancel(&self, order: &OrderRef) -> impl Future<Output = Result<()>> + Send;

    /// Which routings and order types [`place`](Self::place) takes. An order outside it fails
    /// with [`ErrorKind::Unsupported`](crate::ErrorKind::Unsupported) before anything is sent.
    ///
    /// The provided method answers that everything is supported.
    fn trading_support(&self) -> TradingSupport {
        TradingSupport::all()
    }
}

/// Implements [`Trading`] for a pointer to a value that implements it.
macro_rules! forward_trading {
    ($($pointer:ty),+) => {
        $(
        impl<T: Trading + ?Sized> Trading for $pointer {
            fn place(&self, order: &Order) -> impl Future<Output = Result<OrderRef>> + Send {
                (**self).place(order)
            }

            fn amend(
                &self,
                order: &OrderRef,
                price: Price,
            ) -> impl Future<Output = Result<OrderRef>> + Send {
                (**self).amend(order, price)
            }

            fn cancel(&self, order: &OrderRef) -> impl Future<Output = Result<()>> + Send {
                (**self).cancel(order)
            }

            fn trading_support(&self) -> TradingSupport {
                (**self).trading_support()
            }
        }
        )+
    };
}

forward_trading!(&T, Box<T>, Arc<T>);

/// [`Trading`] in a form that can be used as `dyn` (ADR-0003).
///
/// Every type that implements [`Trading`] implements this, and `dyn DynTrading` implements
/// [`Trading`], so there is nothing to call here: hold a `Box<dyn DynTrading>` or an
/// `Arc<dyn DynTrading>` and use the methods of [`Trading`] on it. Each call allocates a boxed
/// future.
pub trait DynTrading: Send + Sync {
    /// [`Trading::place`] with a boxed future.
    fn dyn_place<'a>(&'a self, order: &'a Order) -> BoxFuture<'a, Result<OrderRef>>;

    /// [`Trading::amend`] with a boxed future.
    fn dyn_amend<'a>(
        &'a self,
        order: &'a OrderRef,
        price: Price,
    ) -> BoxFuture<'a, Result<OrderRef>>;

    /// [`Trading::cancel`] with a boxed future.
    fn dyn_cancel<'a>(&'a self, order: &'a OrderRef) -> BoxFuture<'a, Result<()>>;

    /// [`Trading::trading_support`].
    fn dyn_trading_support(&self) -> TradingSupport;
}

impl<T: Trading> DynTrading for T {
    fn dyn_place<'a>(&'a self, order: &'a Order) -> BoxFuture<'a, Result<OrderRef>> {
        Box::pin(Trading::place(self, order))
    }

    fn dyn_amend<'a>(
        &'a self,
        order: &'a OrderRef,
        price: Price,
    ) -> BoxFuture<'a, Result<OrderRef>> {
        Box::pin(Trading::amend(self, order, price))
    }

    fn dyn_cancel<'a>(&'a self, order: &'a OrderRef) -> BoxFuture<'a, Result<()>> {
        Box::pin(Trading::cancel(self, order))
    }

    fn dyn_trading_support(&self) -> TradingSupport {
        Trading::trading_support(self)
    }
}

/// Implements [`Trading`] for a `dyn` companion, so that it is used like any other broker.
macro_rules! dyn_trading {
    ($($companion:ident),+) => {
        $(
        impl Trading for dyn $companion + '_ {
            async fn place(&self, order: &Order) -> Result<OrderRef> {
                self.dyn_place(order).await
            }

            async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef> {
                self.dyn_amend(order, price).await
            }

            async fn cancel(&self, order: &OrderRef) -> Result<()> {
                self.dyn_cancel(order).await
            }

            fn trading_support(&self) -> TradingSupport {
                self.dyn_trading_support()
            }
        }
        )+
    };
}

dyn_trading!(DynTrading, DynBroker);

/// A broker that serves market data, an account and orders: [`MarketData`], [`Account`] and
/// [`Trading`] together.
///
/// It adds no methods and is implemented for every type that implements the three. The
/// realtime traits are not part of it, because a realtime connection implements them and not
/// the client.
pub trait Broker: MarketData + Account + Trading {}

impl<T: MarketData + Account + Trading + ?Sized> Broker for T {}

/// [`Broker`] in a form that can be used as `dyn` (ADR-0003).
///
/// `Box<dyn DynBroker>` and `Arc<dyn DynBroker>` implement [`Broker`]:
///
/// ```
/// use hoga_core::{Broker, DynBroker, Result, Symbol};
///
/// async fn price(broker: &impl Broker, symbol: Symbol) -> Result<()> {
///     println!("{}", broker.quote(symbol).await?.price);
///     Ok(())
/// }
///
/// async fn chosen_at_run_time(broker: Box<dyn DynBroker>, symbol: Symbol) -> Result<()> {
///     price(&broker, symbol).await
/// }
/// ```
pub trait DynBroker: DynMarketData + DynAccount + DynTrading {}

impl<T: DynMarketData + DynAccount + DynTrading> DynBroker for T {}

/// Realtime trades and order books. A realtime connection implements this, not the client.
///
/// ```
/// use hoga_core::{RealtimeMarketData, Result, Symbol};
///
/// async fn watch(realtime: &impl RealtimeMarketData, symbol: Symbol) -> Result<()> {
///     let mut trades = realtime.trades(&[symbol]).await?;
///     # let _ = &mut trades;
///     Ok(())
/// }
/// ```
pub trait RealtimeMarketData: Send + Sync {
    /// Subscribes to the trades of the given symbols from the chosen quote source.
    fn trades_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource> + Send,
    ) -> impl Future<Output = Result<Subscription<Trade>>> + Send;

    /// Subscribes to the trades of the given symbols from the default source.
    fn trades(
        &self,
        symbols: &[Symbol],
    ) -> impl Future<Output = Result<Subscription<Trade>>> + Send {
        self.trades_on(symbols, self.default_source())
    }

    /// Subscribes to the order books of the given symbols from the chosen quote source.
    fn order_books_on(
        &self,
        symbols: &[Symbol],
        source: impl Into<QuoteSource> + Send,
    ) -> impl Future<Output = Result<Subscription<OrderBook>>> + Send;

    /// Subscribes to the order books of the given symbols from the default source.
    fn order_books(
        &self,
        symbols: &[Symbol],
    ) -> impl Future<Output = Result<Subscription<OrderBook>>> + Send {
        self.order_books_on(symbols, self.default_source())
    }

    /// The quote source [`trades`](Self::trades) and [`order_books`](Self::order_books) use:
    /// the broker's default source.
    ///
    /// The provided method answers KRX.
    fn default_source(&self) -> QuoteSource {
        QuoteSource::Venue(Venue::Krx)
    }
}

/// Implements [`RealtimeMarketData`] for a pointer to a value that implements it.
macro_rules! forward_realtime_market_data {
    ($($pointer:ty),+) => {
        $(
        impl<T: RealtimeMarketData + ?Sized> RealtimeMarketData for $pointer {
            fn trades_on(
                &self,
                symbols: &[Symbol],
                source: impl Into<QuoteSource> + Send,
            ) -> impl Future<Output = Result<Subscription<Trade>>> + Send {
                (**self).trades_on(symbols, source)
            }

            fn trades(
                &self,
                symbols: &[Symbol],
            ) -> impl Future<Output = Result<Subscription<Trade>>> + Send {
                (**self).trades(symbols)
            }

            fn order_books_on(
                &self,
                symbols: &[Symbol],
                source: impl Into<QuoteSource> + Send,
            ) -> impl Future<Output = Result<Subscription<OrderBook>>> + Send {
                (**self).order_books_on(symbols, source)
            }

            fn order_books(
                &self,
                symbols: &[Symbol],
            ) -> impl Future<Output = Result<Subscription<OrderBook>>> + Send {
                (**self).order_books(symbols)
            }

            fn default_source(&self) -> QuoteSource {
                (**self).default_source()
            }
        }
        )+
    };
}

forward_realtime_market_data!(&T, Box<T>, Arc<T>);

/// [`RealtimeMarketData`] in a form that can be used as `dyn` (ADR-0003).
///
/// Every type that implements [`RealtimeMarketData`] implements this, and `dyn DynRealtimeMarketData` implements
/// [`RealtimeMarketData`], so there is nothing to call here: hold a `Box<dyn DynRealtimeMarketData>` or an
/// `Arc<dyn DynRealtimeMarketData>` and use the methods of [`RealtimeMarketData`] on it. Each call allocates a boxed
/// future.
pub trait DynRealtimeMarketData: Send + Sync {
    /// [`RealtimeMarketData::trades_on`] with a boxed future.
    fn dyn_trades_on<'a>(
        &'a self,
        symbols: &'a [Symbol],
        source: QuoteSource,
    ) -> BoxFuture<'a, Result<Subscription<Trade>>>;

    /// [`RealtimeMarketData::order_books_on`] with a boxed future.
    fn dyn_order_books_on<'a>(
        &'a self,
        symbols: &'a [Symbol],
        source: QuoteSource,
    ) -> BoxFuture<'a, Result<Subscription<OrderBook>>>;

    /// [`RealtimeMarketData::default_source`].
    fn dyn_default_source(&self) -> QuoteSource;
}

impl<T: RealtimeMarketData> DynRealtimeMarketData for T {
    fn dyn_trades_on<'a>(
        &'a self,
        symbols: &'a [Symbol],
        source: QuoteSource,
    ) -> BoxFuture<'a, Result<Subscription<Trade>>> {
        Box::pin(RealtimeMarketData::trades_on(self, symbols, source))
    }

    fn dyn_order_books_on<'a>(
        &'a self,
        symbols: &'a [Symbol],
        source: QuoteSource,
    ) -> BoxFuture<'a, Result<Subscription<OrderBook>>> {
        Box::pin(RealtimeMarketData::order_books_on(self, symbols, source))
    }

    fn dyn_default_source(&self) -> QuoteSource {
        RealtimeMarketData::default_source(self)
    }
}

/// Implements [`RealtimeMarketData`] for a `dyn` companion, so that it is used like any other broker.
macro_rules! dyn_realtime_market_data {
    ($($companion:ident),+) => {
        $(
        impl RealtimeMarketData for dyn $companion + '_ {
            async fn trades_on(
                &self,
                symbols: &[Symbol],
                source: impl Into<QuoteSource> + Send,
            ) -> Result<Subscription<Trade>> {
                self.dyn_trades_on(symbols, source.into()).await
            }

            async fn order_books_on(
                &self,
                symbols: &[Symbol],
                source: impl Into<QuoteSource> + Send,
            ) -> Result<Subscription<OrderBook>> {
                self.dyn_order_books_on(symbols, source.into()).await
            }

            fn default_source(&self) -> QuoteSource {
                self.dyn_default_source()
            }
        }
        )+
    };
}

dyn_realtime_market_data!(DynRealtimeMarketData);

/// Realtime updates on the account's own orders.
///
/// The value that implements this already stands for one account, so the method takes no
/// account (ADR-0003).
///
/// ```
/// use hoga_core::{RealtimeOrders, Result};
///
/// async fn watch(orders: &impl RealtimeOrders) -> Result<()> {
///     let mut updates = orders.order_updates().await?;
///     # let _ = &mut updates;
///     Ok(())
/// }
/// ```
pub trait RealtimeOrders: Send + Sync {
    /// Subscribes to the updates on the account's own orders.
    fn order_updates(&self) -> impl Future<Output = Result<Subscription<OrderUpdate>>> + Send;
}

/// Implements [`RealtimeOrders`] for a pointer to a value that implements it.
macro_rules! forward_realtime_orders {
    ($($pointer:ty),+) => {
        $(
        impl<T: RealtimeOrders + ?Sized> RealtimeOrders for $pointer {
            fn order_updates(&self) -> impl Future<Output = Result<Subscription<OrderUpdate>>> + Send {
                (**self).order_updates()
            }
        }
        )+
    };
}

forward_realtime_orders!(&T, Box<T>, Arc<T>);

/// [`RealtimeOrders`] in a form that can be used as `dyn` (ADR-0003).
///
/// Every type that implements [`RealtimeOrders`] implements this, and `dyn DynRealtimeOrders` implements
/// [`RealtimeOrders`], so there is nothing to call here: hold a `Box<dyn DynRealtimeOrders>` or an
/// `Arc<dyn DynRealtimeOrders>` and use the methods of [`RealtimeOrders`] on it. Each call allocates a boxed
/// future.
pub trait DynRealtimeOrders: Send + Sync {
    /// [`RealtimeOrders::order_updates`] with a boxed future.
    fn dyn_order_updates<'a>(&'a self) -> BoxFuture<'a, Result<Subscription<OrderUpdate>>>;
}

impl<T: RealtimeOrders> DynRealtimeOrders for T {
    fn dyn_order_updates<'a>(&'a self) -> BoxFuture<'a, Result<Subscription<OrderUpdate>>> {
        Box::pin(RealtimeOrders::order_updates(self))
    }
}

/// Implements [`RealtimeOrders`] for a `dyn` companion, so that it is used like any other broker.
macro_rules! dyn_realtime_orders {
    ($($companion:ident),+) => {
        $(
        impl RealtimeOrders for dyn $companion + '_ {
            async fn order_updates(&self) -> Result<Subscription<OrderUpdate>> {
                self.dyn_order_updates().await
            }
        }
        )+
    };
}

dyn_realtime_orders!(DynRealtimeOrders);
