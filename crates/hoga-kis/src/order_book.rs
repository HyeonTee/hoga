//! Order book query (`docs/spec/kis-order-book.md`).

use std::fmt;
use std::marker::PhantomData;
use std::str::FromStr;

use hoga_core::{Error, ErrorKind, Mode, Price, Quantity, QuoteSource, Result, Symbol, Venue};
use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};

use crate::client::Kis;
use crate::http::Request;
use crate::quote::division;
use crate::wire::{Object, Text};

const PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn";
const TR_ID: &str = "FHKST01010200";

/// The number of levels Korea Investment & Securities (KIS) gives per side.
const DEPTH: usize = 10;
/// How the level number is spelled in field names: `askp1` through `askp10`.
const LEVEL_NUMBERS: [&str; DEPTH] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"];

/// The order book of one symbol: a table of the sell and buy orders resting at each price.
///
/// The values are exactly what KIS sent. hoga does not check that ask and bid prices do not
/// cross. During a call auction, a bid price can be higher than or equal to an ask price.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct OrderBook {
    /// The symbol that was queried.
    pub symbol: Symbol,
    /// The quote source that was queried: one venue, or consolidated.
    pub source: QuoteSource,
    /// Asks: up to 10 levels, starting from the lowest price (the best ask).
    pub asks: Vec<Level>,
    /// Bids: up to 10 levels, starting from the highest price (the best bid).
    pub bids: Vec<Level>,
    /// Total ask quantity. It is the value KIS gave; hoga does not check that it equals the sum
    /// of `asks`.
    pub total_ask_quantity: Quantity,
    /// Total bid quantity. It is the value KIS gave; hoga does not check that it equals the sum
    /// of `bids`.
    pub total_bid_quantity: Quantity,
}

/// One level of an order book: the quantity of the orders resting at one price.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Level {
    /// Price.
    pub price: Price,
    /// The quantity resting at that price.
    pub quantity: Quantity,
}

impl<M: Mode> Kis<M> {
    /// Queries the order book on KRX.
    ///
    /// ```no_run
    /// use hoga_kis::{Kis, Symbol};
    ///
    /// # async fn example() -> hoga_kis::Result<()> {
    /// let kis = Kis::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    ///
    /// let samsung = Symbol::kr("005930")?;
    /// let book = kis.order_book(samsung).await?;
    /// if let (Some(ask), Some(bid)) = (book.asks.first(), book.bids.first()) {
    ///     println!("ask {} ({}) / bid {} ({})", ask.price, ask.quantity, bid.price, bid.quantity);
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

    /// Queries the order book on the chosen venue, or the two venues' order books combined.
    ///
    /// ```no_run
    /// use hoga_kis::{Kis, QuoteSource, Symbol, Venue};
    ///
    /// # async fn example(kis: Kis) -> hoga_kis::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    ///
    /// let nxt = kis.order_book_on(samsung, Venue::Nxt).await?;
    /// let all = kis.order_book_on(samsung, QuoteSource::Consolidated).await?;
    /// println!("NXT {} levels, consolidated {} levels", nxt.asks.len(), all.asks.len());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::NotFound`]: there is no such symbol, or it does not trade on the chosen
    ///   venue. KIS does not tell the two cases apart.
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market, or this version does
    ///   not know the venue. No request is sent.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape.
    /// - Any other reason the request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn order_book_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
    ) -> Result<OrderBook> {
        let source = source.into();
        let request = Request::get(PATH, TR_ID)
            .param("FID_COND_MRKT_DIV_CODE", division(symbol, source)?)
            .param("FID_INPUT_ISCD", symbol.code());
        let raw = self.query(request).await?;
        raw.decode::<Wire<'_>>()?.into_order_book(symbol, source)
    }
}

/// The response body. The HTTP layer has already looked at the fields that decide the outcome
/// (`rt_cd` and the like).
#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(borrow)]
    output1: Option<Object<Levels<'a>>>,
    #[serde(borrow)]
    output2: Option<Object<Summary<'a>>>,
}

#[derive(Deserialize)]
struct Summary<'a> {
    #[serde(borrow)]
    stck_shrn_iscd: Option<Text<'a>>,
}

/// The fields read from `output1`: forty fields whose names carry the level number, and two
/// totals.
///
/// Deserializing does not fail here even when the shape is wrong. Strings borrow from the body.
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

    /// The slot the named field goes into. Returns `None` for a field that is not read.
    ///
    /// A name is accepted only when what follows the prefix is exactly a level number, so that
    /// other fields with the same beginning, such as `askp_rsqn_icdc1` (change in quantity), are
    /// not mixed in.
    fn slot(&mut self, name: &str) -> Option<&mut Option<Text<'a>>> {
        match name {
            "total_askp_rsqn" => return Some(&mut self.total_ask_quantity),
            "total_bidp_rsqn" => return Some(&mut self.total_bid_quantity),
            _ => {}
        }
        // Try the longer prefixes first. `askp_rsqn1` also starts with `askp`.
        let (column, number) = if let Some(number) = name.strip_prefix("askp_rsqn") {
            (&mut self.ask_quantities, number)
        } else if let Some(number) = name.strip_prefix("bidp_rsqn") {
            (&mut self.bid_quantities, number)
        } else if let Some(number) = name.strip_prefix("askp") {
            (&mut self.ask_prices, number)
        } else if let Some(number) = name.strip_prefix("bidp") {
            (&mut self.bid_prices, number)
        } else {
            return None;
        };
        let index = LEVEL_NUMBERS.iter().position(|known| *known == number)?;
        column.get_mut(index)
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

impl Wire<'_> {
    fn into_order_book(self, symbol: Symbol, source: QuoteSource) -> Result<OrderBook> {
        let Some(Object::Present(summary)) = &self.output2 else {
            return Err(Error::new(
                ErrorKind::Decode,
                "order book response: the `output2` object is missing",
            ));
        };
        // A missing symbol also gets a success response, with the symbol code field left out
        // and an empty output1. Check it before any other field.
        match summary.stck_shrn_iscd.as_ref().and_then(Text::as_str) {
            None | Some("") => {
                return Err(Error::new(
                    ErrorKind::NotFound,
                    "no such symbol, or the symbol does not trade on the chosen venue",
                ));
            }
            Some(code) if code != symbol.code() => {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "order book response: it is not for the requested symbol",
                ));
            }
            Some(_) => {}
        }
        let Some(Object::Present(levels)) = &self.output1 else {
            return Err(Error::new(
                ErrorKind::Decode,
                "order book response: the `output1` object is missing",
            ));
        };

        Ok(OrderBook {
            symbol,
            source,
            asks: side("askp", &levels.ask_prices, &levels.ask_quantities)?,
            bids: side("bidp", &levels.bid_prices, &levels.bid_quantities)?,
            total_ask_quantity: field(&levels.total_ask_quantity)
                .ok_or_else(|| unreadable("total_askp_rsqn"))?,
            total_bid_quantity: field(&levels.total_bid_quantity)
                .ok_or_else(|| unreadable("total_bidp_rsqn"))?,
        })
    }
}

/// Reads one side's levels starting from level 1. A level whose price is 0 has no order, so it
/// is left out.
fn side(
    prefix: &str,
    prices: &[Option<Text<'_>>; DEPTH],
    quantities: &[Option<Text<'_>>; DEPTH],
) -> Result<Vec<Level>> {
    let mut levels = Vec::with_capacity(DEPTH);
    for ((price, quantity), number) in prices.iter().zip(quantities).zip(LEVEL_NUMBERS) {
        let price: Price = field(price).ok_or_else(|| unreadable(&format!("{prefix}{number}")))?;
        let quantity =
            field(quantity).ok_or_else(|| unreadable(&format!("{prefix}_rsqn{number}")))?;
        if !price.as_decimal().is_zero() {
            levels.push(Level { price, quantity });
        }
    }
    Ok(levels)
}

/// Parses one field into a decimal type. Returns `None` when it is missing or unreadable.
fn field<T: FromStr>(value: &Option<Text<'_>>) -> Option<T> {
    value.as_ref().and_then(Text::as_str)?.parse().ok()
}

/// The error carries only the field's name, never its value.
fn unreadable(name: &str) -> Error {
    Error::new(
        ErrorKind::Decode,
        format!("order book response: field `{name}` is missing or unreadable"),
    )
}

#[cfg(test)]
mod tests;
