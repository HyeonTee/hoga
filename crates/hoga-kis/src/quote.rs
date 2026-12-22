//! Quote query (`docs/spec/kis-quote.md`).

use std::str::FromStr;

use hoga_core::{
    Amount, Error, ErrorKind, Market, Mode, Percent, Price, PriceChange, Quantity, QuoteSource,
    Result, Symbol, Venue,
};
use serde::Deserialize;

use crate::client::Kis;
use crate::http::{Query, Request};
use crate::wire::{Object, Text};

const PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-price";
const TR_ID: &str = "FHKST01010100";

/// The last price of one symbol and the summary that comes with it.
///
/// The values are exactly what Korea Investment & Securities (KIS) sent. The response carries no
/// timestamp for the quote, so neither does this type.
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
    /// Cumulative turnover. In a consolidated quote, the sum over the venues.
    pub turnover: Amount,
}

impl<M: Mode> Kis<M> {
    /// Queries the quote on KRX.
    ///
    /// Use [`quote_on`](Self::quote_on) for NXT (Nextrade) or the consolidated quote.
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
    /// let quote = kis.quote(samsung).await?;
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
    /// use hoga_kis::{Kis, QuoteSource, Symbol, Venue};
    ///
    /// # async fn example(kis: Kis) -> hoga_kis::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    ///
    /// let nxt = kis.quote_on(samsung, Venue::Nxt).await?;
    /// let all = kis.quote_on(samsung, QuoteSource::Consolidated).await?;
    /// assert!(all.volume >= nxt.volume);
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
    pub async fn quote_on(&self, symbol: Symbol, source: impl Into<QuoteSource>) -> Result<Quote> {
        let source = source.into();
        let request = request(symbol, source)?;
        let raw = self.query(request).await?;
        raw.decode::<Wire<'_>>()?.into_quote(symbol, source)
    }
}

fn request(symbol: Symbol, source: QuoteSource) -> Result<Request<Query>> {
    Ok(Request::get(PATH, TR_ID)
        .param("FID_COND_MRKT_DIV_CODE", division(symbol, source)?)
        .param("FID_INPUT_ISCD", symbol.code()))
}

/// The market division code of the market data queries (`FID_COND_MRKT_DIV_CODE`). The quote,
/// candle and order book queries share it.
///
/// A symbol that is not on the Korean market, or a quote source this version does not know, is
/// rejected instead of being replaced with another value (ADR-0004).
pub(crate) fn division(symbol: Symbol, source: QuoteSource) -> Result<&'static str> {
    // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
    match symbol.market() {
        Market::Kr => {}
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "KIS market data queries support only symbols on the Korean market",
            ));
        }
    }
    match source {
        QuoteSource::Venue(Venue::Krx) => Ok("J"),
        QuoteSource::Venue(Venue::Nxt) => Ok("NX"),
        QuoteSource::Consolidated => Ok("UN"),
        _ => Err(Error::new(
            ErrorKind::Unsupported,
            "KIS market data queries do not support this venue",
        )),
    }
}

/// The response body. The HTTP layer has already looked at the fields that decide the outcome
/// (`rt_cd` and the like).
#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(borrow)]
    output: Option<Object<Output<'a>>>,
}

/// The fields read from `output`. Deserializing does not fail here even when the shape is wrong,
/// so that the error can name the field at fault and the response for a missing symbol can be
/// recognized first. Strings borrow from the body.
#[derive(Deserialize)]
struct Output<'a> {
    #[serde(borrow)]
    stck_shrn_iscd: Option<Text<'a>>,
    #[serde(borrow)]
    stck_prpr: Option<Text<'a>>,
    #[serde(borrow)]
    prdy_vrss: Option<Text<'a>>,
    #[serde(borrow)]
    prdy_ctrt: Option<Text<'a>>,
    #[serde(borrow)]
    stck_oprc: Option<Text<'a>>,
    #[serde(borrow)]
    stck_hgpr: Option<Text<'a>>,
    #[serde(borrow)]
    stck_lwpr: Option<Text<'a>>,
    #[serde(borrow)]
    stck_sdpr: Option<Text<'a>>,
    #[serde(borrow)]
    stck_mxpr: Option<Text<'a>>,
    #[serde(borrow)]
    stck_llam: Option<Text<'a>>,
    #[serde(borrow)]
    acml_vol: Option<Text<'a>>,
    #[serde(borrow)]
    acml_tr_pbmn: Option<Text<'a>>,
}

impl Wire<'_> {
    fn into_quote(self, symbol: Symbol, source: QuoteSource) -> Result<Quote> {
        let output = match self.output {
            Some(Object::Present(output)) => Some(output),
            Some(Object::NotObject) | None => None,
        };
        let Some(output) = output else {
            return Err(Error::new(
                ErrorKind::Decode,
                "quote response: the `output` object is missing",
            ));
        };

        // A missing symbol also gets a success response, with only the symbol code field left
        // out. Check it before any other field.
        match output.stck_shrn_iscd.as_ref().and_then(Text::as_str) {
            None | Some("") => {
                return Err(Error::new(
                    ErrorKind::NotFound,
                    "no such symbol, or the symbol does not trade on the chosen venue",
                ));
            }
            Some(code) if code != symbol.code() => {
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
            price: field("stck_prpr", &output.stck_prpr)?,
            change: field("prdy_vrss", &output.prdy_vrss)?,
            change_rate: field("prdy_ctrt", &output.prdy_ctrt)?,
            open: field("stck_oprc", &output.stck_oprc)?,
            high: field("stck_hgpr", &output.stck_hgpr)?,
            low: field("stck_lwpr", &output.stck_lwpr)?,
            base_price: field("stck_sdpr", &output.stck_sdpr)?,
            upper_limit: field("stck_mxpr", &output.stck_mxpr)?,
            lower_limit: field("stck_llam", &output.stck_llam)?,
            volume: field("acml_vol", &output.acml_vol)?,
            turnover: field("acml_tr_pbmn", &output.acml_tr_pbmn)?,
        })
    }
}

/// Parses one field into a decimal type. The error carries only the field's name.
fn field<T: FromStr>(name: &'static str, value: &Option<Text<'_>>) -> Result<T> {
    value
        .as_ref()
        .and_then(Text::as_str)
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Decode,
                format!("quote response: field `{name}` is missing or unreadable"),
            )
        })
}

#[cfg(test)]
mod tests;
