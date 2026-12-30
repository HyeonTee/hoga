//! The market and the account the fake broker keeps, and the rules that change them
//! (the `test-fake` spec).

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::num::NonZeroUsize;
use std::ops::RangeInclusive;
use std::pin::pin;
use std::task::{Context, Waker};

use hoga_core::broker::ErrorExt;
use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::Date;
use hoga_core::jiff::tz;
use hoga_core::realtime::{Publisher, Subscription, WhenFull, channel};
use hoga_core::rust_decimal::Decimal;
use hoga_core::{
    Amount, Balance, BuyingPower, Candle, CandlePeriod, Error, ErrorKind, ListedSymbol,
    MinuteCandle, Order, OrderBook, OrderEvent, OrderKind, OrderRecord, OrderRef, OrderType,
    OrderUpdate, Percent, Portfolio, Position, Price, Quantity, Quote, QuoteSource, Result, Side,
    Symbol, Trade,
};

use crate::Call;

/// How many items a subscription holds before the oldest is dropped (TEST-FAKE-23).
const BUFFER: NonZeroUsize = NonZeroUsize::MIN.saturating_add(1023);

/// How far before `since` an order may have been placed and still be found (TEST-FAKE-19).
const CLOCK_MARGIN_SECONDS: i64 = 60;

/// What a test arranged for the next call of one kind.
pub(crate) enum Planned {
    /// The call does nothing and returns this error.
    Fail(Error),
    /// The call takes effect and its reply is lost.
    LoseReply,
}

/// The prices of one symbol.
struct Ticker {
    price: Price,
    base: Price,
    open: Price,
    high: Price,
    low: Price,
    volume: Quantity,
    turnover: Amount,
}

impl Ticker {
    const fn starting_at(price: Price) -> Self {
        Self {
            price,
            base: price,
            open: price,
            high: price,
            low: price,
            volume: Quantity::ZERO,
            turnover: Amount::ZERO,
        }
    }

    fn move_to(&mut self, price: Price) {
        self.price = price;
        self.high = self.high.max(price);
        self.low = self.low.min(price);
    }

    fn change_rate(&self) -> Percent {
        percent_of(
            (self.price - self.base).as_decimal(),
            self.base.as_decimal(),
        )
    }

    /// The base price moved by 30%, cut to a whole number towards the base price.
    fn limits(&self) -> (Price, Price) {
        let base = self.base.as_decimal();
        let upper = base
            .checked_mul(Decimal::new(13, 1))
            .map(|price| price.trunc());
        let lower = base
            .checked_mul(Decimal::new(7, 1))
            .map(|price| price.ceil());
        (
            upper
                .and_then(|price| Price::new(price).ok())
                .unwrap_or(self.base),
            lower
                .and_then(|price| Price::new(price).ok())
                .unwrap_or(self.base),
        )
    }

    fn quote(&self, symbol: Symbol, source: QuoteSource) -> Quote {
        let (upper, lower) = self.limits();
        Quote::new(symbol, source, self.price)
            .with_change(self.price - self.base)
            .with_change_rate(self.change_rate())
            .with_open(self.open)
            .with_high(self.high)
            .with_low(self.low)
            .with_base_price(self.base)
            .with_upper_limit(upper)
            .with_lower_limit(lower)
            .with_volume(self.volume)
            .with_turnover(self.turnover)
    }
}

/// What the account holds of one symbol.
struct Holding {
    symbol: Symbol,
    quantity: Quantity,
    /// What the quantity cost: the sum of the fills, less the share of what was sold.
    cost: Amount,
}

impl Holding {
    fn average_price(&self) -> Price {
        average(self.cost, self.quantity).unwrap_or(Price::ZERO)
    }
}

/// One realtime subscription to market data.
struct Feed<T> {
    symbols: Vec<Symbol>,
    source: QuoteSource,
    publisher: Publisher<T>,
}

/// Everything the fake broker knows. It is changed only under the lock of
/// [`FakeBroker`](crate::FakeBroker), and nothing here waits.
pub(crate) struct State {
    cash: Amount,
    automatic: bool,
    time: Option<Timestamp>,
    last_number: u64,
    tickers: HashMap<Symbol, Ticker>,
    books: HashMap<Symbol, OrderBook>,
    candles: HashMap<(Symbol, CandlePeriod), Vec<Candle>>,
    minute_candles: HashMap<Symbol, Vec<MinuteCandle>>,
    listed: Vec<ListedSymbol>,
    /// In the order the symbols were first held.
    holdings: Vec<Holding>,
    /// Oldest first.
    orders: Vec<OrderRecord>,
    planned: HashMap<Call, VecDeque<Planned>>,
    trade_feeds: Vec<Feed<Trade>>,
    book_feeds: Vec<Feed<OrderBook>>,
    order_feeds: Vec<Publisher<OrderUpdate>>,
}

impl State {
    pub(crate) fn new() -> Self {
        Self {
            cash: Amount::ZERO,
            automatic: true,
            time: None,
            last_number: 0,
            tickers: HashMap::new(),
            books: HashMap::new(),
            candles: HashMap::new(),
            minute_candles: HashMap::new(),
            listed: Vec::new(),
            holdings: Vec::new(),
            orders: Vec::new(),
            planned: HashMap::new(),
            trade_feeds: Vec::new(),
            book_feeds: Vec::new(),
            order_feeds: Vec::new(),
        }
    }

    // What a test arranges.

    pub(crate) fn plan(&mut self, call: Call, planned: Planned) {
        self.planned.entry(call).or_default().push_back(planned);
    }

    pub(crate) fn take_planned(&mut self, call: Call) -> Option<Planned> {
        self.planned.get_mut(&call)?.pop_front()
    }

    pub(crate) const fn set_cash(&mut self, cash: Amount) {
        self.cash = cash;
    }

    pub(crate) const fn set_automatic_fills(&mut self, automatic: bool) {
        self.automatic = automatic;
    }

    pub(crate) const fn set_time(&mut self, time: Timestamp) {
        self.time = Some(time);
    }

    pub(crate) fn now(&self) -> Timestamp {
        self.time.unwrap_or_else(Timestamp::now)
    }

    pub(crate) fn set_symbols(&mut self, listed: Vec<ListedSymbol>) {
        self.listed = listed;
    }

    pub(crate) fn set_candles(
        &mut self,
        symbol: Symbol,
        period: CandlePeriod,
        candles: Vec<Candle>,
    ) {
        self.candles.insert((symbol, period), candles);
    }

    pub(crate) fn set_minute_candles(&mut self, symbol: Symbol, candles: Vec<MinuteCandle>) {
        self.minute_candles.insert(symbol, candles);
    }

    pub(crate) fn set_position(&mut self, symbol: Symbol, quantity: Quantity, average: Price) {
        self.holdings.retain(|holding| holding.symbol != symbol);
        if quantity > Quantity::ZERO {
            self.holdings.push(Holding {
                symbol,
                quantity,
                cost: average * quantity,
            });
        }
    }

    pub(crate) fn set_base_price(&mut self, symbol: Symbol, base: Price) {
        self.tickers
            .entry(symbol)
            .or_insert_with(|| Ticker::starting_at(base))
            .base = base;
    }

    pub(crate) fn set_price(&mut self, symbol: Symbol, price: Price) {
        self.tickers
            .entry(symbol)
            .and_modify(|ticker| ticker.move_to(price))
            .or_insert_with(|| Ticker::starting_at(price));
        self.fill_what_the_price_reached(symbol);
    }

    pub(crate) fn trade(&mut self, symbol: Symbol, price: Price, quantity: Quantity) {
        let time = self.now();
        let ticker = self
            .tickers
            .entry(symbol)
            .and_modify(|ticker| ticker.move_to(price))
            .or_insert_with(|| Ticker::starting_at(price));
        ticker.volume = plus(ticker.volume, quantity);
        ticker.turnover = add(ticker.turnover, price * quantity);
        let (change, change_rate) = (ticker.price - ticker.base, ticker.change_rate());
        let (volume, turnover) = (ticker.volume, ticker.turnover);

        self.trade_feeds.retain(|feed| !feed.publisher.is_closed());
        for feed in &self.trade_feeds {
            if !feed.symbols.contains(&symbol) {
                continue;
            }
            let trade = Trade::new(symbol, feed.source, time, price, quantity)
                .with_change(change)
                .with_change_rate(change_rate)
                .with_volume(volume)
                .with_turnover(turnover);
            let trade = match feed.source {
                QuoteSource::Venue(venue) => trade.with_venue(venue),
                // The consolidated feed, and any source added later, names no venue.
                _ => trade,
            };
            publish(&feed.publisher, trade);
        }
        self.fill_what_the_price_reached(symbol);
    }

    pub(crate) fn set_order_book(&mut self, book: OrderBook) {
        self.book_feeds.retain(|feed| !feed.publisher.is_closed());
        for feed in &self.book_feeds {
            if feed.symbols.contains(&book.symbol) {
                let mut seen = book.clone();
                seen.source = feed.source;
                publish(&feed.publisher, seen);
            }
        }
        self.books.insert(book.symbol, book);
    }

    pub(crate) fn fill(
        &mut self,
        order: &OrderRef,
        quantity: Quantity,
        price: Price,
    ) -> Result<()> {
        let index = self.open_order(order).ok_or_else(|| {
            Error::new(
                ErrorKind::NotFound,
                "no open order has that number and symbol",
            )
        })?;
        let remaining = self
            .orders
            .get(index)
            .map_or(Quantity::ZERO, |record| record.remaining_quantity);
        if quantity == Quantity::ZERO || quantity > remaining {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "a fill must be of more than 0 and of no more than what remains of the order",
            ));
        }
        self.apply_fill(index, quantity, price);
        Ok(())
    }

    // Market data.

    pub(crate) fn quote(&self, symbol: Symbol, source: QuoteSource) -> Result<Quote> {
        self.tickers
            .get(&symbol)
            .map(|ticker| ticker.quote(symbol, source))
            .ok_or_else(no_price)
    }

    pub(crate) fn order_book(&self, symbol: Symbol, source: QuoteSource) -> Result<OrderBook> {
        let mut book = self.books.get(&symbol).cloned().ok_or_else(|| {
            Error::new(
                ErrorKind::NotFound,
                "the fake broker has no order book for the symbol",
            )
        })?;
        book.source = source;
        Ok(book)
    }

    pub(crate) fn candles(
        &self,
        symbol: Symbol,
        period: CandlePeriod,
        dates: &RangeInclusive<Date>,
    ) -> Vec<Candle> {
        self.candles
            .get(&(symbol, period))
            .into_iter()
            .flatten()
            .filter(|candle| dates.contains(&candle.date))
            .cloned()
            .collect()
    }

    pub(crate) fn minute_candles(&self, symbol: Symbol, date: Date) -> Vec<MinuteCandle> {
        let korea = tz::offset(9);
        self.minute_candles
            .get(&symbol)
            .into_iter()
            .flatten()
            .filter(|candle| korea.to_datetime(candle.start).date() == date)
            .cloned()
            .collect()
    }

    pub(crate) fn symbols(&self) -> Vec<ListedSymbol> {
        self.listed.clone()
    }

    // The account.

    pub(crate) fn portfolio(&self) -> Portfolio {
        let mut purchase = Amount::ZERO;
        let mut valuation = Amount::ZERO;
        let positions = self
            .holdings
            .iter()
            .map(|holding| {
                let average = holding.average_price();
                let price = self
                    .tickers
                    .get(&holding.symbol)
                    .map_or(average, |ticker| ticker.price);
                let worth = price * holding.quantity;
                let profit = sub(worth, holding.cost);
                purchase = add(purchase, holding.cost);
                valuation = add(valuation, worth);
                Position::new(
                    holding.symbol,
                    self.name_of(holding.symbol),
                    holding.quantity,
                    average,
                    holding.cost,
                    price,
                    worth,
                    profit,
                    percent_of(profit.as_decimal(), holding.cost.as_decimal()),
                )
                .with_orderable_quantity(self.orderable(holding.symbol))
            })
            .collect();
        let total = add(self.cash, valuation);
        let balance = Balance::new(purchase, valuation, sub(valuation, purchase))
            .with_deposit(self.cash)
            .with_total_assets(total)
            .with_settled_deposit(self.cash)
            .with_net_assets(total);
        Portfolio::new(balance, positions)
    }

    pub(crate) fn buying_power(
        &self,
        symbol: Symbol,
        order_type: OrderType,
    ) -> Result<BuyingPower> {
        let ticker = self.tickers.get(&symbol).ok_or_else(no_price)?;
        let unit_price = match order_type {
            OrderType::Limit(price) => price,
            OrderType::Market => ticker.limits().0,
            // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
            _ => return Err(unknown_order_type()),
        };
        let cash = self.available_cash().max(Amount::ZERO);
        let quantity = cash
            .as_decimal()
            .checked_div(unit_price.as_decimal())
            .and_then(|quantity| Quantity::new(quantity.trunc()).ok())
            .unwrap_or(Quantity::ZERO);
        // The fake account has no margin buying, so the margin figures are the cash figures.
        Ok(BuyingPower::new(symbol, cash)
            .with_cash(cash)
            .with_quantity(quantity)
            .with_unit_price(unit_price)
            .with_margin_amount(cash)
            .with_margin_quantity(quantity))
    }

    pub(crate) fn orders(&self) -> Vec<OrderRecord> {
        self.orders.iter().rev().cloned().collect()
    }

    pub(crate) fn find_orders(&self, order: &Order, since: Timestamp) -> Result<Vec<OrderRecord>> {
        let price = match order.order_type() {
            OrderType::Limit(price) => Some(price),
            OrderType::Market => None,
            // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
            _ => return Err(unknown_order_type()),
        };
        let earliest = since.as_second().saturating_sub(CLOCK_MARGIN_SECONDS);
        Ok(self
            .orders
            .iter()
            .rev()
            .filter(|record| {
                record.kind == OrderKind::New
                    && record.symbol == order.symbol()
                    && record.side == order.side()
                    && record.quantity == order.quantity()
                    && record.price == price
                    && record.ordered_at.as_second() >= earliest
            })
            .cloned()
            .collect())
    }

    // Orders.

    pub(crate) fn place(&mut self, order: &Order) -> Result<OrderRef> {
        let symbol = order.symbol();
        let last = self
            .tickers
            .get(&symbol)
            .map(|ticker| ticker.price)
            .ok_or_else(|| rejected("the fake broker has no price for the symbol"))?;
        let price = match order.order_type() {
            OrderType::Limit(price) => Some(price),
            OrderType::Market => None,
            // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
            _ => return Err(unknown_order_type().order_not_placed()),
        };
        let quantity = order.quantity();
        match order.side() {
            Side::Buy => {
                if price.unwrap_or(last) * quantity > self.available_cash() {
                    return Err(rejected("the account does not have the cash for the order"));
                }
            }
            Side::Sell => {
                if quantity > self.orderable(symbol) {
                    return Err(rejected("the account does not hold the quantity to sell"));
                }
            }
        }

        let reference = self.next_reference(symbol, order)?;
        let record = OrderRecord::new(
            reference.clone(),
            OrderKind::New,
            None,
            self.now(),
            symbol,
            order.side(),
            quantity,
            price,
            Quantity::ZERO,
            None,
            quantity,
        )
        .with_name(self.name_of(symbol));
        let index = self.add_order(record, OrderEvent::Accepted { quantity, price });
        if self.automatic {
            self.fill_if_the_price_allows(index, Arrival::New);
        }
        Ok(reference)
    }

    pub(crate) fn amend(&mut self, order: &OrderRef, price: Price) -> Result<OrderRef> {
        if price == Price::ZERO {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "the price of an amend must be greater than 0",
            )
            .order_not_placed());
        }
        let index = self.open_order(order).ok_or_else(no_open_order)?;
        let Some(target) = self.orders.get(index) else {
            return Err(no_open_order());
        };
        let (side, quantity) = (target.side, target.remaining_quantity);
        if side == Side::Buy {
            let freed = self.reserved_by(target);
            if price * quantity > add(self.available_cash(), freed) {
                return Err(rejected(
                    "the account does not have the cash for the new price",
                ));
            }
        }

        let symbol = order.symbol();
        let number = self.next_number();
        let reference = OrderRef::new(symbol, &number, order.routing())?;
        let record = OrderRecord::new(
            reference.clone(),
            OrderKind::Amend,
            Some(order.number().to_owned()),
            self.now(),
            symbol,
            side,
            quantity,
            Some(price),
            Quantity::ZERO,
            None,
            quantity,
        )
        .with_name(self.name_of(symbol));
        if let Some(target) = self.orders.get_mut(index) {
            target.remaining_quantity = Quantity::ZERO;
        }
        let price = Some(price);
        let index = self.add_order(record, OrderEvent::Accepted { quantity, price });
        self.report(index, OrderEvent::Confirmed { quantity, price });
        if self.automatic {
            self.fill_if_the_price_allows(index, Arrival::New);
        }
        Ok(reference)
    }

    pub(crate) fn cancel(&mut self, order: &OrderRef) -> Result<()> {
        let index = self.open_order(order).ok_or_else(no_open_order)?;
        let Some(target) = self.orders.get_mut(index) else {
            return Err(no_open_order());
        };
        let (side, quantity) = (target.side, target.remaining_quantity);
        target.remaining_quantity = Quantity::ZERO;
        target.canceled_quantity = Some(plus(
            target.canceled_quantity.unwrap_or(Quantity::ZERO),
            quantity,
        ));

        let symbol = order.symbol();
        let number = self.next_number();
        let mut record = OrderRecord::new(
            OrderRef::new(symbol, &number, order.routing())?,
            OrderKind::Cancel,
            Some(order.number().to_owned()),
            self.now(),
            symbol,
            side,
            quantity,
            None,
            Quantity::ZERO,
            None,
            Quantity::ZERO,
        )
        .with_name(self.name_of(symbol));
        record.canceled_quantity = Some(quantity);
        let price = None;
        let index = self.add_order(record, OrderEvent::Accepted { quantity, price });
        self.report(index, OrderEvent::Confirmed { quantity, price });
        Ok(())
    }

    // Realtime.

    pub(crate) fn subscribe_trades(
        &mut self,
        symbols: &[Symbol],
        source: QuoteSource,
    ) -> Result<Subscription<Trade>> {
        let (feed, subscription) = feed(symbols, source)?;
        self.trade_feeds.push(feed);
        Ok(subscription)
    }

    pub(crate) fn subscribe_order_books(
        &mut self,
        symbols: &[Symbol],
        source: QuoteSource,
    ) -> Result<Subscription<OrderBook>> {
        let (feed, subscription) = feed(symbols, source)?;
        self.book_feeds.push(feed);
        Ok(subscription)
    }

    pub(crate) fn subscribe_order_updates(&mut self) -> Subscription<OrderUpdate> {
        let (publisher, subscription) = channel(BUFFER, WhenFull::DropOldest);
        self.order_feeds.push(publisher);
        subscription
    }

    // The rules.

    fn name_of(&self, symbol: Symbol) -> String {
        self.listed
            .iter()
            .find(|listed| listed.symbol == symbol)
            .map_or_else(|| symbol.code().to_owned(), |listed| listed.name.clone())
    }

    fn next_number(&mut self) -> String {
        self.last_number = self.last_number.saturating_add(1);
        format!("{:010}", self.last_number)
    }

    fn next_reference(&mut self, symbol: Symbol, order: &Order) -> Result<OrderRef> {
        let number = self.next_number();
        // An order that names no routing goes to KRX, the fake broker's default routing.
        OrderRef::new(symbol, &number, order.routing().unwrap_or_default())
    }

    /// The index of the order the reference names, if it still has a remaining quantity.
    fn open_order(&self, order: &OrderRef) -> Option<usize> {
        self.orders.iter().position(|record| {
            is_open(record)
                && record.order.number() == order.number()
                && record.symbol == order.symbol()
        })
    }

    /// The cash an open buy order holds back: its remaining quantity at its price, or at the
    /// last price for a market order.
    fn reserved_by(&self, record: &OrderRecord) -> Amount {
        if !is_open(record) || record.side != Side::Buy {
            return Amount::ZERO;
        }
        let price = record
            .price
            .or_else(|| self.tickers.get(&record.symbol).map(|ticker| ticker.price));
        price.map_or(Amount::ZERO, |price| price * record.remaining_quantity)
    }

    fn available_cash(&self) -> Amount {
        self.orders.iter().fold(self.cash, |cash, record| {
            sub(cash, self.reserved_by(record))
        })
    }

    /// What the account holds of the symbol, less what its open sell orders would sell.
    fn orderable(&self, symbol: Symbol) -> Quantity {
        let held = self
            .holdings
            .iter()
            .find(|holding| holding.symbol == symbol)
            .map_or(Quantity::ZERO, |holding| holding.quantity);
        self.orders
            .iter()
            .filter(|record| {
                is_open(record) && record.side == Side::Sell && record.symbol == symbol
            })
            .fold(held, |left, record| minus(left, record.remaining_quantity))
    }

    /// Adds a row to the order history and reports its first event. Returns the row's index.
    fn add_order(&mut self, record: OrderRecord, event: OrderEvent) -> usize {
        let record = record
            .with_filled_amount(Amount::ZERO)
            .with_rejected_quantity(Quantity::ZERO);
        let record = match record.canceled_quantity {
            Some(_) => record,
            None => record.with_canceled_quantity(Quantity::ZERO),
        };
        self.orders.push(record);
        let index = self.orders.len().saturating_sub(1);
        self.report(index, event);
        index
    }

    /// Sends an update about the order at `index` to every subscriber.
    fn report(&mut self, index: usize, event: OrderEvent) {
        let Some(record) = self.orders.get(index) else {
            return;
        };
        let update = OrderUpdate::new(
            record.order.number().to_owned(),
            record.original.clone(),
            record.kind,
            record.symbol,
            record.side,
            record.quantity,
            event,
        )
        .with_time(self.now())
        .with_open_quantity(record.remaining_quantity)
        .with_filled_quantity(record.filled_quantity);
        self.order_feeds.retain(|publisher| !publisher.is_closed());
        for publisher in &self.order_feeds {
            publish(publisher, update.clone());
        }
    }

    fn fill_what_the_price_reached(&mut self, symbol: Symbol) {
        if !self.automatic {
            return;
        }
        for index in 0..self.orders.len() {
            let waiting = self
                .orders
                .get(index)
                .is_some_and(|record| record.symbol == symbol);
            if waiting {
                self.fill_if_the_price_allows(index, Arrival::Resting);
            }
        }
    }

    /// Fills the whole remaining quantity of the order at `index` if the last price allows it.
    fn fill_if_the_price_allows(&mut self, index: usize, arrival: Arrival) {
        let Some(record) = self.orders.get(index).filter(|record| is_open(record)) else {
            return;
        };
        let Some(last) = self.tickers.get(&record.symbol).map(|ticker| ticker.price) else {
            return;
        };
        let reached = match (record.price, record.side) {
            (None, _) => true,
            (Some(limit), Side::Buy) => last <= limit,
            (Some(limit), Side::Sell) => last >= limit,
        };
        if !reached {
            return;
        }
        // An order that arrives when the price already allows it gets the price of the
        // market; one that waited gets the price it asked for.
        let price = match (record.price, arrival) {
            (Some(limit), Arrival::Resting) => limit,
            (Some(_), Arrival::New) | (None, _) => last,
        };
        let quantity = record.remaining_quantity;
        self.apply_fill(index, quantity, price);
    }

    fn apply_fill(&mut self, index: usize, quantity: Quantity, price: Price) {
        let Some(record) = self.orders.get_mut(index) else {
            return;
        };
        let amount = price * quantity;
        let filled_amount = add(record.filled_amount.unwrap_or(Amount::ZERO), amount);
        record.filled_quantity = plus(record.filled_quantity, quantity);
        record.remaining_quantity = minus(record.remaining_quantity, quantity);
        record.filled_amount = Some(filled_amount);
        record.average_fill_price = average(filled_amount, record.filled_quantity);
        let (symbol, side) = (record.symbol, record.side);

        match side {
            Side::Buy => {
                self.cash = sub(self.cash, amount);
                match self
                    .holdings
                    .iter_mut()
                    .find(|holding| holding.symbol == symbol)
                {
                    Some(holding) => {
                        holding.quantity = plus(holding.quantity, quantity);
                        holding.cost = add(holding.cost, amount);
                    }
                    None => self.holdings.push(Holding {
                        symbol,
                        quantity,
                        cost: amount,
                    }),
                }
            }
            Side::Sell => {
                self.cash = add(self.cash, amount);
                if let Some(holding) = self
                    .holdings
                    .iter_mut()
                    .find(|holding| holding.symbol == symbol)
                {
                    // What is sold leaves at the average price, so the average of what is
                    // left does not change.
                    let sold = quantity.min(holding.quantity);
                    holding.cost = sub(holding.cost, holding.average_price() * sold);
                    holding.quantity = minus(holding.quantity, sold);
                }
                self.holdings
                    .retain(|holding| holding.quantity > Quantity::ZERO);
            }
        }
        self.report(index, OrderEvent::Filled { quantity, price });
    }
}

/// Whether an order met the price as it arrived or while it waited.
#[derive(Clone, Copy)]
enum Arrival {
    New,
    Resting,
}

/// Whether the row is an order that can still be filled, amended or cancelled.
fn is_open(record: &OrderRecord) -> bool {
    record.kind != OrderKind::Cancel && record.remaining_quantity > Quantity::ZERO
}

fn feed<T>(symbols: &[Symbol], source: QuoteSource) -> Result<(Feed<T>, Subscription<T>)> {
    if symbols.is_empty() {
        return Err(Error::new(
            ErrorKind::InvalidRequest,
            "a subscription needs at least one symbol",
        ));
    }
    let (publisher, subscription) = channel(BUFFER, WhenFull::DropOldest);
    let feed = Feed {
        symbols: symbols.to_vec(),
        source,
        publisher,
    };
    Ok((feed, subscription))
}

/// Adds a value to a subscription without waiting.
///
/// Every subscription here drops its oldest item when full, and sending to such a subscription
/// finishes the first time it is polled (CORE-RT-31). Polling it once, with a waker that does
/// nothing, therefore sends the value, and lets the fake broker report in the order things
/// happened while it holds its lock.
fn publish<T>(publisher: &Publisher<T>, value: T) {
    let mut sending = pin!(publisher.send(value));
    let _sent = sending
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()));
}

fn no_price() -> Error {
    Error::new(
        ErrorKind::NotFound,
        "the fake broker has no price for the symbol",
    )
}

fn no_open_order() -> Error {
    rejected("no open order has that number and symbol")
}

fn rejected(message: &'static str) -> Error {
    Error::new(ErrorKind::OrderRejected, message).order_not_placed()
}

fn unknown_order_type() -> Error {
    Error::new(
        ErrorKind::Unsupported,
        "the fake broker does not know this order type",
    )
}

/// `part` as a percentage of `whole`, to two decimal places. Zero when `whole` is zero.
fn percent_of(part: Decimal, whole: Decimal) -> Percent {
    part.checked_mul(Decimal::ONE_HUNDRED)
        .and_then(|scaled| scaled.checked_div(whole))
        .map_or(Percent::ZERO, |rate| Percent::new(rate.round_dp(2)))
}

/// The price per share, to four decimal places. `None` when the quantity is zero.
fn average(amount: Amount, quantity: Quantity) -> Option<Price> {
    amount
        .as_decimal()
        .checked_div(quantity.as_decimal())
        .and_then(|price| Price::new(price.round_dp(4)).ok())
}

// Sums and differences that keep the left value where the result cannot be represented. The
// ranges of the types put that out of reach of any account a test would set up.

fn add(left: Amount, right: Amount) -> Amount {
    left.checked_add(right).unwrap_or(left)
}

fn sub(left: Amount, right: Amount) -> Amount {
    left.checked_sub(right).unwrap_or(left)
}

fn plus(left: Quantity, right: Quantity) -> Quantity {
    left.checked_add(right).unwrap_or(left)
}

/// The difference, or zero when `right` is the larger.
fn minus(left: Quantity, right: Quantity) -> Quantity {
    left.checked_sub(right).unwrap_or(Quantity::ZERO)
}
