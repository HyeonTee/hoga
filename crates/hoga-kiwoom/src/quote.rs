//! Quote query (`docs/spec/kiwoom-quote.md`).

use std::str::FromStr;

use hoga_core::{
    Error, ErrorKind, Market, Mode, Percent, Price, PriceChange, Quantity, QuoteSource, Result,
    Symbol, Venue,
};
use serde::Deserialize;

use crate::client::Kiwoom;
use crate::http::{Query, Request};
use crate::wire::Text;

const PATH: &str = "/api/dostk/stkinfo";
const API_ID: &str = "ka10001";

/// The last price of one symbol and the summary that comes with it.
///
/// The values are what Kiwoom Securities sent, with one exception: Kiwoom prefixes a price with
/// `+` or `-` to show its direction against the previous close, and that prefix is dropped. The
/// response carries no timestamp and no turnover, so neither does this type.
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
}

impl<M: Mode> Kiwoom<M> {
    /// Queries the quote on KRX.
    ///
    /// Use [`quote_on`](Self::quote_on) for NXT (Nextrade) or the consolidated quote.
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, Symbol};
    ///
    /// # async fn example() -> hoga_kiwoom::Result<()> {
    /// let kiwoom = Kiwoom::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    ///
    /// let samsung = Symbol::kr("005930")?;
    /// let quote = kiwoom.quote(samsung).await?;
    /// println!("{samsung} last price {} ({}%)", quote.price, quote.change_rate);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The same as [`quote_on`](Self::quote_on).
    pub async fn quote(&self, symbol: Symbol) -> Result<Quote> {
        self.quote_on(symbol, Venue::Krx).await
    }

    /// Queries the quote on the chosen venue, or the consolidated quote.
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, QuoteSource, Symbol, Venue};
    ///
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    ///
    /// let nxt = kiwoom.quote_on(samsung, Venue::Nxt).await?;
    /// let all = kiwoom.quote_on(samsung, QuoteSource::Consolidated).await?;
    /// assert!(all.volume >= nxt.volume);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::NotFound`]: there is no such symbol, or it does not trade on the chosen
    ///   venue. Kiwoom does not tell the two cases apart.
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market, or this version does
    ///   not know the venue. No request is sent.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape.
    /// - Any other reason the request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn quote_on(&self, symbol: Symbol, source: impl Into<QuoteSource>) -> Result<Quote> {
        let source = source.into();
        let request = request(symbol, source)?;
        let raw = self.query(request).await?;
        raw.decode::<Wire<'_>>()?.into_quote(symbol, source)
    }
}

#[derive(serde::Serialize)]
struct Body<'a> {
    stk_cd: &'a str,
}

fn request(symbol: Symbol, source: QuoteSource) -> Result<Request<Query>> {
    Request::query(
        PATH,
        API_ID,
        &Body {
            stk_cd: &wire_code(symbol, source)?,
        },
    )
}

/// The symbol code as the market data queries take it (`stk_cd`): the code alone for KRX,
/// `_NX` appended for NXT and `_AL` for the consolidated quote. The quote, candle and order
/// book queries share it.
///
/// A symbol that is not on the Korean market, or a quote source this version does not know, is
/// rejected instead of being replaced with another value (ADR-0004).
pub(crate) fn wire_code(symbol: Symbol, source: QuoteSource) -> Result<String> {
    // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
    match symbol.market() {
        Market::Kr => {}
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "Kiwoom market data queries support only symbols on the Korean market",
            ));
        }
    }
    let suffix = match source {
        QuoteSource::Venue(Venue::Krx) => "",
        QuoteSource::Venue(Venue::Nxt) => "_NX",
        QuoteSource::Consolidated => "_AL",
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "Kiwoom market data queries do not support this venue",
            ));
        }
    };
    Ok(format!("{}{suffix}", symbol.code()))
}

/// The fields read from the response. The HTTP layer has already looked at the fields that
/// decide the outcome (`return_code`). Deserializing does not fail here even when the shape is
/// wrong, so that the error can name the field at fault and the response for a missing symbol
/// can be recognized first. Strings borrow from the body.
#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(borrow)]
    stk_cd: Option<Text<'a>>,
    #[serde(borrow)]
    cur_prc: Option<Text<'a>>,
    #[serde(borrow)]
    pred_pre: Option<Text<'a>>,
    #[serde(borrow)]
    flu_rt: Option<Text<'a>>,
    #[serde(borrow)]
    open_pric: Option<Text<'a>>,
    #[serde(borrow)]
    high_pric: Option<Text<'a>>,
    #[serde(borrow)]
    low_pric: Option<Text<'a>>,
    #[serde(borrow)]
    base_pric: Option<Text<'a>>,
    #[serde(borrow)]
    upl_pric: Option<Text<'a>>,
    #[serde(borrow)]
    lst_pric: Option<Text<'a>>,
    #[serde(borrow)]
    trde_qty: Option<Text<'a>>,
}

impl Wire<'_> {
    fn into_quote(self, symbol: Symbol, source: QuoteSource) -> Result<Quote> {
        // A missing symbol also gets a success response, with every field an empty string.
        // Check the symbol code before any other field.
        match self.stk_cd.as_ref().and_then(Text::as_str) {
            None | Some("") => {
                return Err(Error::new(
                    ErrorKind::NotFound,
                    "no such symbol, or the symbol does not trade on the chosen venue",
                ));
            }
            Some(code) if code != wire_code(symbol, source)? => {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "quote response: it is not for the requested symbol",
                ));
            }
            Some(_) => {}
        }

        Ok(Quote {
            symbol,
            source,
            price: price("cur_prc", &self.cur_prc)?,
            change: signed("pred_pre", &self.pred_pre)?,
            change_rate: signed("flu_rt", &self.flu_rt)?,
            open: price("open_pric", &self.open_pric)?,
            high: price("high_pric", &self.high_pric)?,
            low: price("low_pric", &self.low_pric)?,
            base_price: price("base_pric", &self.base_pric)?,
            upper_limit: price("upl_pric", &self.upl_pric)?,
            lower_limit: price("lst_pric", &self.lst_pric)?,
            volume: plain("trde_qty", &self.trde_qty)?,
        })
    }
}

/// Parses a price. Kiwoom prefixes a price with `+` or `-` to show its direction against the
/// previous close. The prefix is not part of the value, so it is dropped (KIWOOM-QUOTE-12).
fn price(name: &'static str, value: &Option<Text<'_>>) -> Result<Price> {
    let text = text(value).map(|text| text.strip_prefix(['+', '-']).unwrap_or(text));
    parse(name, text.filter(|text| starts_with_digit(text)))
}

/// Parses a value whose sign is part of it: the change and the change rate. A leading `+` is
/// dropped and a leading `-` is kept.
fn signed<T: FromStr>(name: &'static str, value: &Option<Text<'_>>) -> Result<T> {
    let text = text(value).map(|text| text.strip_prefix('+').unwrap_or(text));
    parse(
        name,
        text.filter(|text| starts_with_digit(text.strip_prefix('-').unwrap_or(text))),
    )
}

/// Parses a value that carries no sign.
fn plain<T: FromStr>(name: &'static str, value: &Option<Text<'_>>) -> Result<T> {
    parse(name, text(value).filter(|text| starts_with_digit(text)))
}

fn text<'a>(value: &'a Option<Text<'_>>) -> Option<&'a str> {
    value.as_ref().and_then(Text::as_str)
}

/// Whether the text begins with a digit, which rules out a second sign and blanks.
fn starts_with_digit(text: &str) -> bool {
    text.bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_digit())
}

/// Converts the text straight to a decimal type (ADR-0005). The error carries only the field's
/// name.
fn parse<T: FromStr>(name: &'static str, text: Option<&str>) -> Result<T> {
    text.and_then(|text| text.parse().ok())
        .ok_or_else(|| unreadable(name))
}

fn unreadable(name: &'static str) -> Error {
    Error::new(
        ErrorKind::Decode,
        format!("quote response: field `{name}` is missing or unreadable"),
    )
}

#[cfg(test)]
mod tests;
