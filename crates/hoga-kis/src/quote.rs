//! Quote query (`docs/spec/kis-quote.md`).

use std::str::FromStr;

use hoga_core::{Error, ErrorKind, Market, Mode, Quote, QuoteSource, Result, Symbol, Venue};
use serde::Deserialize;

use crate::client::Kis;
use crate::http::{Query, Request};
use crate::wire::{Object, Text};

const PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-price";
const TR_ID: &str = "FHKST01010100";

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
    /// println!("{samsung} last price {}", quote.price);
    /// if let Some(rate) = quote.change_rate {
    ///     println!("{rate}% from the previous close");
    /// }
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
    /// The values are exactly what KIS sent. [`Quote::turnover`] is always `Some`.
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

        Ok(
            Quote::new(symbol, source, field("stck_prpr", &output.stck_prpr)?)
                .with_change(field("prdy_vrss", &output.prdy_vrss)?)
                .with_change_rate(field("prdy_ctrt", &output.prdy_ctrt)?)
                .with_open(field("stck_oprc", &output.stck_oprc)?)
                .with_high(field("stck_hgpr", &output.stck_hgpr)?)
                .with_low(field("stck_lwpr", &output.stck_lwpr)?)
                .with_base_price(field("stck_sdpr", &output.stck_sdpr)?)
                .with_upper_limit(field("stck_mxpr", &output.stck_mxpr)?)
                .with_lower_limit(field("stck_llam", &output.stck_llam)?)
                .with_volume(field("acml_vol", &output.acml_vol)?)
                .with_turnover(field("acml_tr_pbmn", &output.acml_tr_pbmn)?),
        )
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
