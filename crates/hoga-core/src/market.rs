//! Market data that has the same shape whatever the broker: quotes, order books, candles and
//! trades (the `core-market` spec).
//!
//! A broker crate builds these values with `new`, which takes what every broker supplies, and
//! adds what only some brokers supply with the `with_*` methods. A field that is `None` means
//! the broker does not give that value, not that the value is zero.

use jiff::Timestamp;
use jiff::civil::Date;

use crate::{Amount, Percent, Price, PriceChange, Quantity, QuoteSource, Symbol, Venue};

#[cfg(test)]
mod tests;

/// Buy or sell.
///
/// Buy and sell are the only sides, and no more will be added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Buy.
    Buy,
    /// Sell.
    Sell,
}

/// The last price of one symbol and the summary that comes with it.
///
/// The values are what the broker sent. No broker so far gives a timestamp for the quote, so
/// neither does this type.
///
/// hoga does not check that `price - base_price` equals `change`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Quote {
    /// The symbol that was queried.
    pub symbol: Symbol,
    /// The quote source that was queried: one venue, or consolidated.
    pub source: QuoteSource,
    /// Last price: the price of the most recent trade.
    pub price: Price,
    /// Change from the previous close. Negative when the price fell.
    pub change: PriceChange,
    /// Change rate. `3.91` means 3.91%.
    pub change_rate: Percent,
    /// Open.
    pub open: Price,
    /// High.
    pub high: Price,
    /// Low.
    pub low: Price,
    /// Base price. The change from the previous close and the upper and lower price limits are
    /// computed from it. It is usually the previous close.
    pub base_price: Price,
    /// Upper price limit.
    pub upper_limit: Price,
    /// Lower price limit.
    pub lower_limit: Price,
    /// Cumulative volume. In a consolidated quote, the sum over the venues.
    pub volume: Quantity,
    /// Cumulative turnover. In a consolidated quote, the sum over the venues. `None` when the
    /// broker's quote does not carry it.
    pub turnover: Option<Amount>,
}

impl Quote {
    /// Creates a quote from what every broker supplies. The arguments are in the order of the
    /// fields.
    #[expect(
        clippy::too_many_arguments,
        reason = "one argument per required field; a broker crate calls this in one place"
    )]
    #[must_use]
    pub const fn new(
        symbol: Symbol,
        source: QuoteSource,
        price: Price,
        change: PriceChange,
        change_rate: Percent,
        open: Price,
        high: Price,
        low: Price,
        base_price: Price,
        upper_limit: Price,
        lower_limit: Price,
        volume: Quantity,
    ) -> Self {
        Self {
            symbol,
            source,
            price,
            change,
            change_rate,
            open,
            high,
            low,
            base_price,
            upper_limit,
            lower_limit,
            volume,
            turnover: None,
        }
    }

    /// Sets the cumulative turnover.
    #[must_use]
    pub const fn with_turnover(mut self, turnover: Amount) -> Self {
        self.turnover = Some(turnover);
        self
    }
}

/// The order book of one symbol: the sell and buy orders waiting at each price.
///
/// The values are what the broker sent. It carries no time: no broker so far gives one with a
/// date.
///
/// hoga does not check that the best bid is below the best ask. During a call auction the two
/// can cross.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct OrderBook {
    /// The symbol.
    pub symbol: Symbol,
    /// The quote source that was asked for: one venue, or consolidated.
    pub source: QuoteSource,
    /// Asks, lowest price (the best ask) first. A broker gives up to 10 levels.
    pub asks: Vec<Level>,
    /// Bids, highest price (the best bid) first. A broker gives up to 10 levels.
    pub bids: Vec<Level>,
    /// Total ask quantity. It is the value the broker gave; hoga does not check that it equals
    /// the sum of `asks`.
    pub total_ask_quantity: Quantity,
    /// Total bid quantity. It is the value the broker gave; hoga does not check that it equals
    /// the sum of `bids`.
    pub total_bid_quantity: Quantity,
}

impl OrderBook {
    /// Creates an order book. The arguments are in the order of the fields.
    #[must_use]
    pub const fn new(
        symbol: Symbol,
        source: QuoteSource,
        asks: Vec<Level>,
        bids: Vec<Level>,
        total_ask_quantity: Quantity,
        total_bid_quantity: Quantity,
    ) -> Self {
        Self {
            symbol,
            source,
            asks,
            bids,
            total_ask_quantity,
            total_bid_quantity,
        }
    }
}

/// One level of an order book: a price and the quantity waiting at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Level {
    /// The price of the level.
    pub price: Price,
    /// The quantity waiting at that price.
    pub quantity: Quantity,
}

impl Level {
    /// Creates a level.
    #[must_use]
    pub const fn new(price: Price, quantity: Quantity) -> Self {
        Self { price, quantity }
    }
}

/// The period one candle covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CandlePeriod {
    /// One trading day.
    Day,
    /// One week.
    Week,
    /// One month.
    Month,
    /// One year.
    Year,
}

/// One daily, weekly, monthly or yearly candle.
///
/// Prices are adjusted prices: candles from before a stock split or an ex-rights date are
/// adjusted to the current share count. A candle for a period that has not ended (today's daily
/// candle, this month's monthly candle) holds the values up to the time of the query.
///
/// hoga does not check that `low <= open, close <= high`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Candle {
    /// The candle's date. For a daily candle it is that day. For a longer period it is one
    /// trading day of the period, and which one depends on the broker: the broker crate's
    /// documentation of its candle query says which.
    pub date: Date,
    /// Open.
    pub open: Price,
    /// High.
    pub high: Price,
    /// Low.
    pub low: Price,
    /// Close. For a period that has not ended, the last price so far.
    pub close: Price,
    /// Volume.
    pub volume: Quantity,
    /// Turnover. A broker may round it; the broker crate's documentation says so where it
    /// does.
    pub turnover: Amount,
}

impl Candle {
    /// Creates a candle. The arguments are in the order of the fields.
    #[must_use]
    pub const fn new(
        date: Date,
        open: Price,
        high: Price,
        low: Price,
        close: Price,
        volume: Quantity,
        turnover: Amount,
    ) -> Self {
        Self {
            date,
            open,
            high,
            low,
            close,
            volume,
            turnover,
        }
    }
}

/// One one-minute candle.
///
/// There is no turnover: no broker so far gives the turnover of one minute.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct MinuteCandle {
    /// When the candle starts. A candle that starts at `09:00:00` holds the trades up to
    /// `09:00:59`.
    pub start: Timestamp,
    /// Open.
    pub open: Price,
    /// High.
    pub high: Price,
    /// Low.
    pub low: Price,
    /// Close.
    pub close: Price,
    /// Volume traded in that minute.
    pub volume: Quantity,
}

impl MinuteCandle {
    /// Creates a one-minute candle. The arguments are in the order of the fields.
    #[must_use]
    pub const fn new(
        start: Timestamp,
        open: Price,
        high: Price,
        low: Price,
        close: Price,
        volume: Quantity,
    ) -> Self {
        Self {
            start,
            open,
            high,
            low,
            close,
            volume,
        }
    }
}

/// One trade, as it happened.
///
/// The values are what the broker sent.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Trade {
    /// The symbol.
    pub symbol: Symbol,
    /// The quote source of the subscription: one venue, or consolidated.
    pub source: QuoteSource,
    /// The venue on which this trade happened. For a consolidated subscription it differs
    /// from trade to trade. `None` when the broker does not say.
    pub venue: Option<Venue>,
    /// When the trade happened, to the second.
    pub time: Timestamp,
    /// The price of the trade.
    pub price: Price,
    /// The quantity of the trade.
    pub quantity: Quantity,
    /// The side that took the trade: [`Side::Buy`] when a buyer met a waiting sell order,
    /// [`Side::Sell`] when a seller met a waiting buy order. `None` when the broker does not
    /// say.
    pub side: Option<Side>,
    /// Change from the previous close. Negative when the price fell.
    pub change: PriceChange,
    /// Change rate. `3.91` means 3.91%.
    pub change_rate: Percent,
    /// Cumulative volume of the day, including this trade. For a consolidated subscription it
    /// is the sum over the venues.
    pub volume: Quantity,
    /// Cumulative turnover of the day. A broker may round it; the broker crate's
    /// documentation says so where it does.
    pub turnover: Amount,
}

impl Trade {
    /// Creates a trade from what every broker supplies. The arguments are in the order of the
    /// fields.
    #[expect(
        clippy::too_many_arguments,
        reason = "one argument per required field; a broker crate calls this in one place"
    )]
    #[must_use]
    pub const fn new(
        symbol: Symbol,
        source: QuoteSource,
        time: Timestamp,
        price: Price,
        quantity: Quantity,
        change: PriceChange,
        change_rate: Percent,
        volume: Quantity,
        turnover: Amount,
    ) -> Self {
        Self {
            symbol,
            source,
            venue: None,
            time,
            price,
            quantity,
            side: None,
            change,
            change_rate,
            volume,
            turnover,
        }
    }

    /// Sets the venue on which the trade happened.
    #[must_use]
    pub const fn with_venue(mut self, venue: Venue) -> Self {
        self.venue = Some(venue);
        self
    }

    /// Sets the side that took the trade.
    #[must_use]
    pub const fn with_side(mut self, side: Side) -> Self {
        self.side = Some(side);
        self
    }
}
