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
/// The values are what the broker sent. It carries no time.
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
    /// Change from the previous close. Negative when the price fell. `None` when the broker's
    /// quote does not carry it.
    pub change: Option<PriceChange>,
    /// Change rate. `3.91` means 3.91%. `None` when the broker's quote does not carry it.
    pub change_rate: Option<Percent>,
    /// Open. `None` when the broker's quote does not carry it.
    pub open: Option<Price>,
    /// High. `None` when the broker's quote does not carry it.
    pub high: Option<Price>,
    /// Low. `None` when the broker's quote does not carry it.
    pub low: Option<Price>,
    /// Base price. The change from the previous close and the upper and lower price limits are
    /// computed from it. It is usually the previous close. `None` when the broker's quote does
    /// not carry it.
    pub base_price: Option<Price>,
    /// Upper price limit. `None` when the broker's quote does not carry it.
    pub upper_limit: Option<Price>,
    /// Lower price limit. `None` when the broker's quote does not carry it.
    pub lower_limit: Option<Price>,
    /// Cumulative volume. In a consolidated quote, the sum over the venues. `None` when the
    /// broker's quote does not carry it.
    pub volume: Option<Quantity>,
    /// Cumulative turnover. In a consolidated quote, the sum over the venues. `None` when the
    /// broker's quote does not carry it.
    pub turnover: Option<Amount>,
}

impl Quote {
    /// Creates a quote from what every broker supplies: the symbol, the source and the last
    /// price. The rest is added with the `with_*` methods.
    #[must_use]
    pub const fn new(symbol: Symbol, source: QuoteSource, price: Price) -> Self {
        Self {
            symbol,
            source,
            price,
            change: None,
            change_rate: None,
            open: None,
            high: None,
            low: None,
            base_price: None,
            upper_limit: None,
            lower_limit: None,
            volume: None,
            turnover: None,
        }
    }

    /// Sets the change from the previous close.
    #[must_use]
    pub const fn with_change(mut self, change: PriceChange) -> Self {
        self.change = Some(change);
        self
    }

    /// Sets the change rate.
    #[must_use]
    pub const fn with_change_rate(mut self, change_rate: Percent) -> Self {
        self.change_rate = Some(change_rate);
        self
    }

    /// Sets the open.
    #[must_use]
    pub const fn with_open(mut self, open: Price) -> Self {
        self.open = Some(open);
        self
    }

    /// Sets the high.
    #[must_use]
    pub const fn with_high(mut self, high: Price) -> Self {
        self.high = Some(high);
        self
    }

    /// Sets the low.
    #[must_use]
    pub const fn with_low(mut self, low: Price) -> Self {
        self.low = Some(low);
        self
    }

    /// Sets the base price.
    #[must_use]
    pub const fn with_base_price(mut self, base_price: Price) -> Self {
        self.base_price = Some(base_price);
        self
    }

    /// Sets the upper price limit.
    #[must_use]
    pub const fn with_upper_limit(mut self, upper_limit: Price) -> Self {
        self.upper_limit = Some(upper_limit);
        self
    }

    /// Sets the lower price limit.
    #[must_use]
    pub const fn with_lower_limit(mut self, lower_limit: Price) -> Self {
        self.lower_limit = Some(lower_limit);
        self
    }

    /// Sets the cumulative volume.
    #[must_use]
    pub const fn with_volume(mut self, volume: Quantity) -> Self {
        self.volume = Some(volume);
        self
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
    /// Asks, lowest price (the best ask) first. Most brokers give up to 10 levels.
    pub asks: Vec<Level>,
    /// Bids, highest price (the best bid) first. Most brokers give up to 10 levels.
    pub bids: Vec<Level>,
    /// Total ask quantity. It is the value the broker gave; hoga does not check that it equals
    /// the sum of `asks`, and does not make it up from them. `None` when the broker's order
    /// book does not carry it.
    pub total_ask_quantity: Option<Quantity>,
    /// Total bid quantity, with the same rules.
    pub total_bid_quantity: Option<Quantity>,
}

impl OrderBook {
    /// Creates an order book from what every broker supplies. The arguments are in the order
    /// of the fields.
    #[must_use]
    pub const fn new(
        symbol: Symbol,
        source: QuoteSource,
        asks: Vec<Level>,
        bids: Vec<Level>,
    ) -> Self {
        Self {
            symbol,
            source,
            asks,
            bids,
            total_ask_quantity: None,
            total_bid_quantity: None,
        }
    }

    /// Sets the total ask and bid quantities the broker gave.
    #[must_use]
    pub const fn with_totals(mut self, ask: Quantity, bid: Quantity) -> Self {
        self.total_ask_quantity = Some(ask);
        self.total_bid_quantity = Some(bid);
        self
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
    /// does. `None` when the broker's candle does not carry it.
    pub turnover: Option<Amount>,
}

impl Candle {
    /// Creates a candle from what every broker supplies. The arguments are in the order of
    /// the fields.
    #[must_use]
    pub const fn new(
        date: Date,
        open: Price,
        high: Price,
        low: Price,
        close: Price,
        volume: Quantity,
    ) -> Self {
        Self {
            date,
            open,
            high,
            low,
            close,
            volume,
            turnover: None,
        }
    }

    /// Sets the turnover.
    #[must_use]
    pub const fn with_turnover(mut self, turnover: Amount) -> Self {
        self.turnover = Some(turnover);
        self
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
    /// When the trade happened.
    pub time: Timestamp,
    /// The price of the trade.
    pub price: Price,
    /// The quantity of the trade.
    pub quantity: Quantity,
    /// The side that took the trade: [`Side::Buy`] when a buyer met a waiting sell order,
    /// [`Side::Sell`] when a seller met a waiting buy order. `None` when the broker does not
    /// say.
    pub side: Option<Side>,
    /// Change from the previous close. Negative when the price fell. `None` when the broker's
    /// trade does not carry it.
    pub change: Option<PriceChange>,
    /// Change rate. `3.91` means 3.91%. `None` when the broker's trade does not carry it.
    pub change_rate: Option<Percent>,
    /// Cumulative volume of the day, including this trade. For a consolidated subscription it
    /// is the sum over the venues. `None` when the broker's trade does not carry it; it
    /// cannot be made up by adding trades, because a realtime feed may drop some.
    pub volume: Option<Quantity>,
    /// Cumulative turnover of the day. A broker may round it; the broker crate's
    /// documentation says so where it does. `None` when the broker's trade does not carry it.
    pub turnover: Option<Amount>,
}

impl Trade {
    /// Creates a trade from what every broker supplies. The arguments are in the order of the
    /// fields.
    #[must_use]
    pub const fn new(
        symbol: Symbol,
        source: QuoteSource,
        time: Timestamp,
        price: Price,
        quantity: Quantity,
    ) -> Self {
        Self {
            symbol,
            source,
            venue: None,
            time,
            price,
            quantity,
            side: None,
            change: None,
            change_rate: None,
            volume: None,
            turnover: None,
        }
    }

    /// Sets the change from the previous close.
    #[must_use]
    pub const fn with_change(mut self, change: PriceChange) -> Self {
        self.change = Some(change);
        self
    }

    /// Sets the change rate.
    #[must_use]
    pub const fn with_change_rate(mut self, change_rate: Percent) -> Self {
        self.change_rate = Some(change_rate);
        self
    }

    /// Sets the cumulative volume of the day.
    #[must_use]
    pub const fn with_volume(mut self, volume: Quantity) -> Self {
        self.volume = Some(volume);
        self
    }

    /// Sets the cumulative turnover of the day.
    #[must_use]
    pub const fn with_turnover(mut self, turnover: Amount) -> Self {
        self.turnover = Some(turnover);
        self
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
