//! A fake broker that runs in memory, for testing code written against hoga's common traits
//! without an account, a key or a network.
//!
//! [`FakeBroker`] implements every common trait: `MarketData`, `Account`, `Trading`,
//! `RealtimeMarketData` and `RealtimeOrders`. A test gives it cash and prices, runs the code
//! under test against it, and reads what the account then holds. It is not a market
//! simulator: one price per symbol, no fees or taxes, no trading hours and no queue of other
//! people's orders. The rules it does follow are few and are listed on [`FakeBroker`].
//!
//! ```
//! use hoga::{Account, Amount, Broker, Order, Price, Quantity, Symbol};
//! use hoga_test::FakeBroker;
//!
//! /// The code under test: written against the traits, so it runs on any broker.
//! async fn buy_one(broker: &impl Broker, symbol: Symbol) -> hoga::Result<()> {
//!     let quote = broker.quote(symbol).await?;
//!     let order = Order::buy(symbol, Quantity::from(1_u32)).limit(quote.price)?;
//!     broker.place(&order).await?;
//!     Ok(())
//! }
//!
//! # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
//! let samsung = Symbol::kr("005930")?;
//! let broker = FakeBroker::new();
//! broker.set_cash(Amount::from(1_000_000_u32));
//! broker.set_price(samsung, Price::from(70_000_u32));
//!
//! buy_one(&broker, samsung).await?;
//!
//! let portfolio = broker.portfolio().await?;
//! assert_eq!(portfolio.balance.deposit, Some(Amount::from(930_000_u32)));
//! assert_eq!(portfolio.positions.len(), 1);
//! # Ok::<(), hoga::Error>(())
//! # })?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Put it under `[dev-dependencies]`; the types it speaks are those of `hoga` and of each
//! broker crate.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hoga_core::broker::ErrorExt;
use hoga_core::jiff::Timestamp;
use hoga_core::{
    Amount, Candle, CandlePeriod, Error, ErrorKind, ListedSymbol, MinuteCandle, OrderBook,
    OrderRef, Price, Quantity, Result, Symbol,
};

mod state;
mod traits;

use state::{Planned, State};

/// A call of the common traits, for naming the call a test wants to fail
/// ([`FakeBroker::fail_next`], [`FakeBroker::lose_next_reply`]).
///
/// A short form and its `_on` form are one call: `Call::Quote` covers `quote` and `quote_on`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Call {
    /// `MarketData::quote` and `quote_on`.
    Quote,
    /// `MarketData::order_book` and `order_book_on`.
    OrderBook,
    /// `MarketData::candles` and `candles_on`.
    Candles,
    /// `MarketData::minute_candles` and `minute_candles_on`.
    MinuteCandles,
    /// `MarketData::symbols`.
    Symbols,
    /// `Account::portfolio`.
    Portfolio,
    /// `Account::buying_power`.
    BuyingPower,
    /// `Account::orders`.
    Orders,
    /// `Account::find_orders`.
    FindOrders,
    /// `Trading::place`.
    Place,
    /// `Trading::amend`.
    Amend,
    /// `Trading::cancel`.
    Cancel,
    /// `RealtimeMarketData::trades` and `trades_on`.
    Trades,
    /// `RealtimeMarketData::order_books` and `order_books_on`.
    OrderBooks,
    /// `RealtimeOrders::order_updates`.
    OrderUpdates,
}

/// A broker that exists only in memory: one account, and the prices a test gives it.
///
/// It implements every common trait, so it is a `Broker` and can stand in a
/// `Box<dyn DynBroker>`. Cloning it gives another handle to the same account, so a test can
/// keep one and hand the other to the code under test.
///
/// # What it does
///
/// - **Prices.** A symbol exists once it has a price ([`set_price`](Self::set_price),
///   [`trade`](Self::trade)). There is one price per symbol, whatever venue is asked about.
///   The quote's open, high and low follow the prices given, its base price is the first
///   price unless [`set_base_price`](Self::set_base_price) says otherwise, and its price
///   limits are the base price moved by 30%.
/// - **Placing.** An order is refused (`OrderRejected`, definitely not placed) when the symbol
///   has no price, when a buy costs more than the cash that open buy orders have not already
///   claimed, or when a sell is of more than the account holds beyond its open sell orders.
///   An accepted order gets the next ten-digit number.
/// - **Filling.** A market order fills at once at the last price. A limit order fills at once
///   at the last price if that price is already as good as its limit; otherwise it waits and
///   fills at its limit when the price reaches it. A fill is of the whole remaining quantity.
///   [`set_automatic_fills`](Self::set_automatic_fills) turns this off, and
///   [`fill`](Self::fill) fills any part of an open order at any price.
/// - **Money.** A fill moves cash and holdings at once. There are no fees, taxes, margin or
///   settlement days.
/// - **Amending and cancelling.** Both act on the whole remaining quantity and add a row of
///   their own to the order history. An amend is a new order with a new number; the order it
///   replaced has nothing remaining.
/// - **Updates.** Each of these steps reaches the `order_updates` subscriptions in the order
///   it happened: `Accepted`, then `Confirmed` for an amend or a cancel, then `Filled`.
/// - **Failures.** [`fail_next`](Self::fail_next) makes one call fail without effect, and
///   [`lose_next_reply`](Self::lose_next_reply) lets one call take effect and loses its
///   answer, which for an order is the `OrderOutcomeUnknown` case.
///
/// Nothing here waits or reaches outside the process, so its futures finish the first time
/// they are polled.
#[derive(Clone)]
pub struct FakeBroker {
    state: Arc<Mutex<State>>,
}

impl FakeBroker {
    /// Creates a broker with no cash, no prices and no orders, that fills orders by itself.
    ///
    /// ```
    /// use hoga::Account;
    /// use hoga_test::FakeBroker;
    ///
    /// # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
    /// let broker = FakeBroker::new();
    /// assert!(broker.orders().await?.is_empty());
    /// # Ok::<(), hoga::Error>(())
    /// # })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(State::new())),
        }
    }

    /// Sets the cash of the account, replacing what it had.
    pub fn set_cash(&self, cash: Amount) {
        self.lock().set_cash(cash);
    }

    /// Sets what the account holds of a symbol and the average price it paid, replacing what
    /// it held. A quantity of 0 removes the position.
    ///
    /// ```
    /// use hoga::{Account, Price, Quantity, Symbol};
    /// use hoga_test::FakeBroker;
    ///
    /// # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
    /// let samsung = Symbol::kr("005930")?;
    /// let broker = FakeBroker::new();
    /// broker.set_position(samsung, Quantity::from(10_u32), Price::from(60_000_u32));
    /// broker.set_price(samsung, Price::from(66_000_u32));
    ///
    /// let portfolio = broker.portfolio().await?;
    /// assert_eq!(portfolio.balance.profit_loss, hoga::Amount::from(60_000_u32));
    /// # Ok::<(), hoga::Error>(())
    /// # })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn set_position(&self, symbol: Symbol, quantity: Quantity, average_price: Price) {
        self.lock().set_position(symbol, quantity, average_price);
    }

    /// Moves the price of a symbol, and fills the waiting orders the new price reaches.
    ///
    /// The first price of a symbol is also its open and, unless
    /// [`set_base_price`](Self::set_base_price) was called, its base price. No trade is
    /// reported to realtime subscribers; [`trade`](Self::trade) does that.
    pub fn set_price(&self, symbol: Symbol, price: Price) {
        self.lock().set_price(symbol, price);
    }

    /// Sets the base price of a symbol: the price its change and its price limits are
    /// measured from. A symbol that had no price gets this one.
    pub fn set_base_price(&self, symbol: Symbol, base_price: Price) {
        self.lock().set_base_price(symbol, base_price);
    }

    /// Reports a trade in the market: moves the price as [`set_price`](Self::set_price) does,
    /// adds to the symbol's volume and turnover, and sends the trade to the `trades`
    /// subscriptions that asked for the symbol.
    ///
    /// ```
    /// use hoga::{Price, Quantity, RealtimeMarketData, Symbol, Update};
    /// use hoga_test::FakeBroker;
    ///
    /// # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
    /// let samsung = Symbol::kr("005930")?;
    /// let broker = FakeBroker::new();
    /// let mut trades = broker.trades(&[samsung]).await?;
    ///
    /// broker.trade(samsung, Price::from(70_000_u32), Quantity::from(3_u32));
    ///
    /// let Some(Update::Data(trade)) = trades.next().await.transpose()? else {
    ///     return Err("no trade".into());
    /// };
    /// assert_eq!(trade.price, Price::from(70_000_u32));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// # })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn trade(&self, symbol: Symbol, price: Price, quantity: Quantity) {
        self.lock().trade(symbol, price, quantity);
    }

    /// Sets the order book of its symbol and sends it to the `order_books` subscriptions that
    /// asked for the symbol. The order book does not take part in filling orders.
    pub fn set_order_book(&self, order_book: OrderBook) {
        self.lock().set_order_book(order_book);
    }

    /// Sets the candles of a symbol for one period. A query returns those whose date is in
    /// the range asked for, in the order given here.
    pub fn set_candles(&self, symbol: Symbol, period: CandlePeriod, candles: Vec<Candle>) {
        self.lock().set_candles(symbol, period, candles);
    }

    /// Sets the minute candles of a symbol. A query returns those that start on the date
    /// asked for in Korean time, in the order given here.
    pub fn set_minute_candles(&self, symbol: Symbol, candles: Vec<MinuteCandle>) {
        self.lock().set_minute_candles(symbol, candles);
    }

    /// Sets the list of listed symbols. Positions and order records take a symbol's name
    /// from this list, and show its code when it is not listed.
    pub fn set_symbols(&self, symbols: Vec<ListedSymbol>) {
        self.lock().set_symbols(symbols);
    }

    /// Chooses whether orders fill by themselves when the price allows it (the default) or
    /// only when [`fill`](Self::fill) says so.
    ///
    /// The change applies to what happens next: orders already waiting are looked at again
    /// when the price of their symbol next moves.
    pub fn set_automatic_fills(&self, automatic: bool) {
        self.lock().set_automatic_fills(automatic);
    }

    /// Fills part or all of an open order at a price, whatever the price of the symbol is.
    ///
    /// ```
    /// use hoga::{Account, Amount, Order, Price, Quantity, Symbol, Trading};
    /// use hoga_test::FakeBroker;
    ///
    /// # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
    /// let samsung = Symbol::kr("005930")?;
    /// let broker = FakeBroker::new();
    /// broker.set_cash(Amount::from(1_000_000_u32));
    /// broker.set_price(samsung, Price::from(70_000_u32));
    /// broker.set_automatic_fills(false);
    ///
    /// let order = Order::buy(samsung, Quantity::from(10_u32)).limit(Price::from(70_000_u32))?;
    /// let placed = broker.place(&order).await?;
    /// broker.fill(&placed, Quantity::from(4_u32), Price::from(70_000_u32))?;
    ///
    /// let orders = broker.orders().await?;
    /// assert_eq!(orders[0].filled_quantity, Quantity::from(4_u32));
    /// assert_eq!(orders[0].remaining_quantity, Quantity::from(6_u32));
    /// # Ok::<(), hoga::Error>(())
    /// # })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::NotFound`] if no open order has the reference's number and symbol.
    /// - [`ErrorKind::InvalidRequest`] if the quantity is 0 or more than what remains of the
    ///   order.
    pub fn fill(&self, order: &OrderRef, quantity: Quantity, price: Price) -> Result<()> {
        self.lock().fill(order, quantity, price)
    }

    /// Fixes the time the broker stamps on orders, trades and updates. Until it is called the
    /// broker reads the system clock.
    pub fn set_time(&self, time: Timestamp) {
        self.lock().set_time(time);
    }

    /// Makes the next call of one kind fail with `error`, without doing anything.
    ///
    /// Each failure is used once. Several for the same call are used in the order they were
    /// given. For `place`, `amend` and `cancel` the error is marked as definitely not placed
    /// (`Error::order_definitely_not_placed`), which is what it is.
    ///
    /// ```
    /// use hoga::{Error, ErrorKind, MarketData, Price, Symbol};
    /// use hoga_test::{Call, FakeBroker};
    ///
    /// # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
    /// let samsung = Symbol::kr("005930")?;
    /// let broker = FakeBroker::new();
    /// broker.set_price(samsung, Price::from(70_000_u32));
    /// broker.fail_next(Call::Quote, Error::new(ErrorKind::RateLimited, "slow down"));
    ///
    /// assert!(broker.quote(samsung).await.is_err());
    /// assert!(broker.quote(samsung).await.is_ok());
    /// # Ok::<(), hoga::Error>(())
    /// # })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn fail_next(&self, call: Call, error: Error) {
        self.lock().plan(call, Planned::Fail(error));
    }

    /// Lets the next call of one kind happen and loses its answer.
    ///
    /// For `place`, `amend` and `cancel` the request takes effect as far as the rules allow,
    /// and the caller gets [`ErrorKind::OrderOutcomeUnknown`] carrying the time the request
    /// was sent, as when a broker's response does not arrive (ADR-0007). `find_orders` then
    /// shows whether the order exists. For any other call the caller gets a timeout, an
    /// [`ErrorKind::Transport`] error.
    ///
    /// ```
    /// use hoga::{Account, Amount, ErrorKind, Order, Price, Quantity, Symbol, Trading};
    /// use hoga_test::{Call, FakeBroker};
    ///
    /// # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
    /// let samsung = Symbol::kr("005930")?;
    /// let broker = FakeBroker::new();
    /// broker.set_cash(Amount::from(1_000_000_u32));
    /// broker.set_price(samsung, Price::from(70_000_u32));
    /// broker.lose_next_reply(Call::Place);
    ///
    /// let order = Order::buy(samsung, Quantity::from(1_u32)).market()?;
    /// let Err(error) = broker.place(&order).await else {
    ///     return Err("the reply was not lost".into());
    /// };
    /// assert_eq!(error.kind(), ErrorKind::OrderOutcomeUnknown);
    ///
    /// let since = error.order_sent_at().ok_or("no time")?;
    /// assert_eq!(broker.find_orders(&order, since).await?.len(), 1);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// # })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn lose_next_reply(&self, call: Call) {
        self.lock().plan(call, Planned::LoseReply);
    }

    /// The state, usable even after a panic elsewhere left the lock poisoned: every change is
    /// finished before the lock is released, and a test that panicked is failing anyway.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers a query, unless the test arranged for it to fail.
    fn query<T>(&self, call: Call, answer: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
        let mut state = self.lock();
        match state.take_planned(call) {
            None => answer(&mut state),
            Some(Planned::Fail(error)) => Err(error),
            Some(Planned::LoseReply) => Err(Error::new(
                ErrorKind::Transport,
                "the fake broker lost the reply, as the test asked",
            )
            .timed_out()),
        }
    }

    /// Carries out a place, amend or cancel, unless the test arranged for it to fail.
    fn mutate<T>(&self, call: Call, act: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
        let mut state = self.lock();
        match state.take_planned(call) {
            None => act(&mut state),
            Some(Planned::Fail(error)) => Err(error.order_not_placed()),
            Some(Planned::LoseReply) => {
                let sent_at = state.now();
                // Whether the request was accepted or refused is what the caller cannot see.
                let _unseen = act(&mut state);
                Err(Error::new(
                    ErrorKind::OrderOutcomeUnknown,
                    "the fake broker lost the reply, as the test asked",
                )
                .with_order_sent_at(sent_at))
            }
        }
    }
}

impl Default for FakeBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for FakeBroker {
    /// Shows nothing of the account: what it holds is read through the traits.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FakeBroker").finish_non_exhaustive()
    }
}
