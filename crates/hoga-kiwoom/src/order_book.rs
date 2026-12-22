//! Order book query (`docs/spec/kiwoom-order-book.md`).

use std::fmt;
use std::marker::PhantomData;

#[cfg(doc)]
use hoga_core::ErrorKind;
use hoga_core::{Mode, Price, Quantity, QuoteSource, Result, Symbol, Venue};
use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};

use crate::client::Kiwoom;
use crate::http::Request;
use crate::quote::{not_found, wire_code};
use crate::wire::{Fields, Text, text};

const PATH: &str = "/api/dostk/mrkcond";
const API_ID: &str = "ka10004";
const FIELDS: Fields = Fields("order book");

/// The number of levels on each side of the order book.
const DEPTH: usize = 10;

/// The level numbers as they appear in field names. The best level has its own field names
/// and no number.
const LEVEL_NUMBERS: [&str; DEPTH] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"];

/// The order book of one symbol: the orders waiting at each price.
///
/// The values are what Kiwoom Securities sent, with the direction prefix of each price
/// dropped. This type carries no time: the response has only a time of day, without a date.
///
/// hoga does not check that the best bid is below the best ask. During a call auction the two
/// can cross.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct OrderBook {
    /// The symbol that was queried.
    pub symbol: Symbol,
    /// The quote source that was queried: one venue, or consolidated.
    pub source: QuoteSource,
    /// Asks, lowest price first. At most 10 levels; levels without orders are left out.
    pub asks: Vec<Level>,
    /// Bids, highest price first. At most 10 levels; levels without orders are left out.
    pub bids: Vec<Level>,
    /// Total ask quantity.
    pub total_ask_quantity: Quantity,
    /// Total bid quantity.
    pub total_bid_quantity: Quantity,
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

impl<M: Mode> Kiwoom<M> {
    /// Queries the order book on KRX.
    ///
    /// Use [`order_book_on`](Self::order_book_on) for NXT (Nextrade) or the consolidated order
    /// book.
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, Symbol};
    ///
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let book = kiwoom.order_book(Symbol::kr("005930")?).await?;
    /// if let (Some(ask), Some(bid)) = (book.asks.first(), book.bids.first()) {
    ///     println!("best ask {} / best bid {}", ask.price, bid.price);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The same as [`order_book_on`](Self::order_book_on).
    pub async fn order_book(&self, symbol: Symbol) -> Result<OrderBook> {
        self.order_book_on(symbol, Venue::Krx).await
    }

    /// Queries the order book on the chosen venue, or the consolidated order book.
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, QuoteSource, Symbol, Venue};
    ///
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    ///
    /// let nxt = kiwoom.order_book_on(samsung, Venue::Nxt).await?;
    /// let all = kiwoom.order_book_on(samsung, QuoteSource::Consolidated).await?;
    /// println!("{} and {} ask levels", nxt.asks.len(), all.asks.len());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::NotFound`]: there is no such symbol, or it does not trade on the chosen
    ///   venue. Kiwoom Securities does not tell the two cases apart.
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market, or this version
    ///   does not know the venue. No request is sent.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape.
    /// - Any other reason the request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn order_book_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
    ) -> Result<OrderBook> {
        let source = source.into();
        let request = Request::query(
            PATH,
            API_ID,
            &Body {
                stk_cd: &wire_code(symbol, source)?,
            },
        )?;
        let raw = self.query(request).await?;
        raw.decode::<Levels<'_>>()?.into_order_book(symbol, source)
    }
}

#[derive(serde::Serialize)]
struct Body<'a> {
    stk_cd: &'a str,
}

/// Which side of the book a field belongs to.
#[derive(Clone, Copy)]
enum BookSide {
    Ask,
    Bid,
}

impl BookSide {
    const fn prefix(self) -> &'static str {
        match self {
            Self::Ask => "sel",
            Self::Bid => "buy",
        }
    }
}

/// The name of the field that holds the price (`kind` `bid`) or the quantity (`kind` `req`)
/// of a level. The best level is named differently from the rest.
fn field_name(side: BookSide, index: usize, kind: &str) -> String {
    let prefix = side.prefix();
    match LEVEL_NUMBERS.get(index).filter(|_| index > 0) {
        Some(number) => format!("{prefix}_{number}th_pre_{kind}"),
        None => format!("{prefix}_fpr_{kind}"),
    }
}

/// The fields read from the response, which is one flat object. The HTTP layer has already
/// looked at the field that decides the outcome (`return_code`).
///
/// Deserializing does not fail here even when a field has the wrong shape, so that the error
/// can name the field at fault and the response for a missing symbol can be recognized first.
/// Strings borrow from the body.
struct Levels<'a> {
    ask_prices: [Option<Text<'a>>; DEPTH],
    ask_quantities: [Option<Text<'a>>; DEPTH],
    bid_prices: [Option<Text<'a>>; DEPTH],
    bid_quantities: [Option<Text<'a>>; DEPTH],
    total_ask_quantity: Option<Text<'a>>,
    total_bid_quantity: Option<Text<'a>>,
}

impl<'a> Levels<'a> {
    const fn empty() -> Self {
        Self {
            ask_prices: [const { None }; DEPTH],
            ask_quantities: [const { None }; DEPTH],
            bid_prices: [const { None }; DEPTH],
            bid_quantities: [const { None }; DEPTH],
            total_ask_quantity: None,
            total_bid_quantity: None,
        }
    }

    /// The place a field is stored in. `None` for a field that is not read.
    ///
    /// The names are matched whole: `sel_2th_pre_req_pre` (the change of a quantity) is not
    /// read as the quantity `sel_2th_pre_req`.
    fn slot(&mut self, name: &str) -> Option<&mut Option<Text<'a>>> {
        match name {
            "tot_sel_req" => return Some(&mut self.total_ask_quantity),
            "tot_buy_req" => return Some(&mut self.total_bid_quantity),
            _ => {}
        }
        let (side, rest) = if let Some(rest) = name.strip_prefix("sel_") {
            (BookSide::Ask, rest)
        } else if let Some(rest) = name.strip_prefix("buy_") {
            (BookSide::Bid, rest)
        } else {
            return None;
        };
        let (index, kind) = if let Some(kind) = rest.strip_prefix("fpr_") {
            (0, kind)
        } else {
            let (number, kind) = rest.split_once("th_pre_")?;
            let index = LEVEL_NUMBERS.iter().position(|known| *known == number)?;
            // The best level has no numbered field.
            if index == 0 {
                return None;
            }
            (index, kind)
        };
        let column = match (side, kind) {
            (BookSide::Ask, "bid") => &mut self.ask_prices,
            (BookSide::Ask, "req") => &mut self.ask_quantities,
            (BookSide::Bid, "bid") => &mut self.bid_prices,
            (BookSide::Bid, "req") => &mut self.bid_quantities,
            _ => return None,
        };
        column.get_mut(index)
    }

    fn into_order_book(self, symbol: Symbol, source: QuoteSource) -> Result<OrderBook> {
        // A missing symbol also gets a success response, with every field an empty string.
        // The response has no symbol code, so the best prices are what tells. Check them
        // before any other field.
        let best = [self.ask_prices.first(), self.bid_prices.first()];
        if best
            .iter()
            .all(|price| price.is_some_and(|price| text(price) == Some("")))
        {
            return Err(not_found());
        }

        Ok(OrderBook {
            symbol,
            source,
            asks: side(BookSide::Ask, &self.ask_prices, &self.ask_quantities)?,
            bids: side(BookSide::Bid, &self.bid_prices, &self.bid_quantities)?,
            total_ask_quantity: FIELDS.plain("tot_sel_req", &self.total_ask_quantity)?,
            total_bid_quantity: FIELDS.plain("tot_buy_req", &self.total_bid_quantity)?,
        })
    }
}

impl<'de: 'a, 'a> Deserialize<'de> for Levels<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        deserializer.deserialize_map(LevelsVisitor(PhantomData))
    }
}

struct LevelsVisitor<'a>(PhantomData<&'a ()>);

impl<'de: 'a, 'a> Visitor<'de> for LevelsVisitor<'a> {
    type Value = Levels<'a>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Levels<'a>, A::Error> {
        let mut levels = Levels::empty();
        while let Some(name) = map.next_key::<Text<'a>>()? {
            match name.as_str().and_then(|name| levels.slot(name)) {
                Some(slot) => *slot = Some(map.next_value()?),
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(levels)
    }
}

/// Builds one side of the book. A level whose price is 0 has no order and is left out, but
/// its fields must still be readable.
fn side(
    side: BookSide,
    prices: &[Option<Text<'_>>; DEPTH],
    quantities: &[Option<Text<'_>>; DEPTH],
) -> Result<Vec<Level>> {
    let mut levels = Vec::with_capacity(DEPTH);
    for (index, (price, quantity)) in prices.iter().zip(quantities).enumerate() {
        let price = FIELDS.price(&field_name(side, index, "bid"), price)?;
        let quantity = FIELDS.plain(&field_name(side, index, "req"), quantity)?;
        if !price.as_decimal().is_zero() {
            levels.push(Level { price, quantity });
        }
    }
    Ok(levels)
}

#[cfg(test)]
mod tests;
