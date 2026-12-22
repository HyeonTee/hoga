//! Quote query (`docs/spec/kiwoom-quote.md`).

use hoga_core::{
    Error, ErrorKind, Market, Mode, Percent, Price, PriceChange, Quantity, QuoteSource, Result,
    Symbol, Venue,
};
use serde::Deserialize;

use crate::client::Kiwoom;
use crate::http::{Query, Request};
use crate::wire::{Fields, Text};

const PATH: &str = "/api/dostk/stkinfo";
const API_ID: &str = "ka10001";
const FIELDS: Fields = Fields("quote");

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

impl<M: Mode> Kiwoom<M> {
    /// Checks that the symbol exists and trades on the chosen venue, by asking for its quote.
    ///
    /// The candle queries answer a symbol that does not exist the same way as a range without
    /// trading. They call this when they are about to return nothing, so that a mistyped
    /// symbol is an error instead of an empty list.
    pub(crate) async fn ensure_listed(&self, symbol: Symbol, source: QuoteSource) -> Result<()> {
        let raw = self.query(request(symbol, source)?).await?;
        raw.decode::<Wire<'_>>()?.check_code(symbol, source)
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
    /// A missing symbol also gets a success response, with every field an empty string. The
    /// symbol code is checked before any other field.
    fn check_code(&self, symbol: Symbol, source: QuoteSource) -> Result<()> {
        match self.stk_cd.as_ref().and_then(Text::as_str) {
            None | Some("") => Err(not_found()),
            Some(code) if code != wire_code(symbol, source)? => Err(Error::new(
                ErrorKind::Decode,
                "quote response: it is not for the requested symbol",
            )),
            Some(_) => Ok(()),
        }
    }

    fn into_quote(self, symbol: Symbol, source: QuoteSource) -> Result<Quote> {
        self.check_code(symbol, source)?;

        Ok(Quote {
            symbol,
            source,
            price: FIELDS.price("cur_prc", &self.cur_prc)?,
            change: FIELDS.signed("pred_pre", &self.pred_pre)?,
            change_rate: FIELDS.signed("flu_rt", &self.flu_rt)?,
            open: FIELDS.price("open_pric", &self.open_pric)?,
            high: FIELDS.price("high_pric", &self.high_pric)?,
            low: FIELDS.price("low_pric", &self.low_pric)?,
            base_price: FIELDS.price("base_pric", &self.base_pric)?,
            upper_limit: FIELDS.price("upl_pric", &self.upl_pric)?,
            lower_limit: FIELDS.price("lst_pric", &self.lst_pric)?,
            volume: FIELDS.plain("trde_qty", &self.trde_qty)?,
        })
    }
}

/// The error for a symbol that does not exist or does not trade on the chosen venue. Kiwoom
/// Securities does not tell the two apart.
pub(crate) fn not_found() -> Error {
    Error::new(
        ErrorKind::NotFound,
        "no such symbol, or the symbol does not trade on the chosen venue",
    )
}

#[cfg(test)]
mod tests;
