//! Quote queries (`docs/spec/toss-quote.md`).
//!
//! A test named `toss_quote_N` refers to requirement `TOSS-QUOTE-N` of the spec.

use hoga_core::{Error, ErrorKind, LiveMode, Price, Quote, QuoteSource, Result, Symbol};
use serde::Deserialize;
use serde_json::Value;

use crate::client::Toss;
use crate::http::{ApiGroup, Path, Query, Request};
use crate::wire::{Fields, korean_code};

const PRICES_PATH: &str = "/api/v1/prices";
const LIMITS_PATH: &str = "/api/v1/price-limits";
const PRICES: Fields = Fields("price");
const LIMITS: Fields = Fields("price limit");

/// The most symbols one price query takes (TOSS-QUOTE-5).
const MAX_SYMBOLS: usize = 200;

/// Today's upper and lower price limits of a symbol.
///
/// ```no_run
/// # async fn example(toss: &hoga_toss::Toss) -> hoga_toss::Result<()> {
/// let samsung = hoga_toss::Symbol::kr("005930")?;
/// let limits = toss.price_limits(samsung).await?;
/// println!("{} to {}", limits.lower, limits.upper);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct PriceLimits {
    /// The symbol the limits belong to.
    pub symbol: Symbol,
    /// The upper limit: the highest price an order may name today.
    pub upper: Price,
    /// The lower limit: the lowest price an order may name today.
    pub lower: Price,
}

impl<M: LiveMode> Toss<M> {
    /// The last price of a symbol on the consolidated feed of KRX and NXT, the only source
    /// Toss Securities offers.
    ///
    /// The price query of Toss Securities returns the last price and nothing else, so every
    /// other field of the [`Quote`] is `None`. The day's open, high, low and volume are on
    /// the daily candle, and the price limits come from
    /// [`price_limits`](Self::price_limits).
    ///
    /// ```no_run
    /// use hoga_toss::{Symbol, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    /// let quote = toss.quote(samsung).await?;
    /// println!("{samsung} last price {}", quote.price);
    /// assert!(quote.volume.is_none());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The same as [`quote_on`](Self::quote_on).
    pub async fn quote(&self, symbol: Symbol) -> Result<Quote> {
        self.quote_on(symbol, QuoteSource::Consolidated).await
    }

    /// The last price of a symbol, naming the source. Only
    /// [`QuoteSource::Consolidated`] is supported: Toss Securities has no way to ask for one
    /// venue.
    ///
    /// ```no_run
    /// use hoga_toss::{ErrorKind, QuoteSource, Symbol, Toss, Venue};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    /// let quote = toss.quote_on(samsung, QuoteSource::Consolidated).await?;
    ///
    /// let error = toss.quote_on(samsung, Venue::Krx).await.unwrap_err();
    /// assert_eq!(error.kind(), ErrorKind::Unsupported);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`]: the source is not the consolidated feed, or the symbol
    ///   is not on the Korean market. No request is sent.
    /// - [`ErrorKind::NotFound`]: Toss Securities has no such symbol.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape.
    /// - Any other reason the request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn quote_on(&self, symbol: Symbol, source: impl Into<QuoteSource>) -> Result<Quote> {
        let source = source.into();
        consolidated(source)?;
        let code = korean_code(&symbol)?;
        let raw = self.query(prices_request(code.to_owned())).await?;
        let prices = raw.result::<Vec<WirePrice>>()?;
        Ok(Quote::new(symbol, source, find(&prices, code)?))
    }

    /// The last prices of up to 200 symbols in one request, in the order asked.
    ///
    /// An empty slice returns an empty list without a request. hoga does not split a longer
    /// list into several calls.
    ///
    /// ```no_run
    /// use hoga_toss::{Symbol, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let symbols = [Symbol::kr("005930")?, Symbol::kr("000660")?];
    /// for quote in toss.quotes(&symbols).await? {
    ///     println!("{} {}", quote.symbol, quote.price);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`]: more than 200 symbols, or the same symbol twice. No
    ///   request is sent.
    /// - [`ErrorKind::Unsupported`]: a symbol is not on the Korean market. No request is sent.
    /// - [`ErrorKind::NotFound`]: the response lacks a symbol that was asked for. The whole
    ///   call fails, and the message names the first such symbol.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape.
    /// - Any other reason the request failed.
    pub async fn quotes(&self, symbols: &[Symbol]) -> Result<Vec<Quote>> {
        if symbols.is_empty() {
            return Ok(Vec::new());
        }
        if symbols.len() > MAX_SYMBOLS {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "one price query takes at most 200 symbols",
            ));
        }
        let mut codes = Vec::with_capacity(symbols.len());
        for symbol in symbols {
            let code = korean_code(symbol)?;
            if codes.contains(&code) {
                return Err(Error::new(
                    ErrorKind::InvalidRequest,
                    format!("the symbol {symbol} is asked for twice"),
                ));
            }
            codes.push(code);
        }

        let raw = self.query(prices_request(codes.join(","))).await?;
        let prices = raw.result::<Vec<WirePrice>>()?;
        symbols
            .iter()
            .zip(&codes)
            .map(|(symbol, code)| {
                Ok(Quote::new(
                    *symbol,
                    QuoteSource::Consolidated,
                    find(&prices, code)?,
                ))
            })
            .collect()
    }

    /// Today's upper and lower price limits of a symbol.
    ///
    /// The limits are today's. The base price they were worked out from is not offered by
    /// Toss Securities.
    ///
    /// ```no_run
    /// use hoga_toss::{Symbol, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let limits = toss.price_limits(Symbol::kr("005930")?).await?;
    /// assert!(limits.lower < limits.upper);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market. No request is
    ///   sent.
    /// - [`ErrorKind::NotFound`]: Toss Securities has no such symbol.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape, or it has no
    ///   limits.
    /// - Any other reason the request failed.
    pub async fn price_limits(&self, symbol: Symbol) -> Result<PriceLimits> {
        let code = korean_code(&symbol)?;
        let request = Request::get(
            Path::fixed(LIMITS_PATH),
            ApiGroup::MarketData,
            vec![("symbol", code.to_owned())],
        );
        let raw = self.query(request).await?;
        let wire = raw.result::<WireLimits>()?;
        LIMITS.expect_won(wire.currency.as_ref())?;
        Ok(PriceLimits {
            symbol,
            upper: LIMITS.won("upperLimitPrice", wire.upper_limit_price.as_ref())?,
            lower: LIMITS.won("lowerLimitPrice", wire.lower_limit_price.as_ref())?,
        })
    }
}

/// Refuses a source other than the consolidated feed before anything is sent
/// (TOSS-QUOTE-3). The other market data queries share it.
pub(crate) fn consolidated(source: QuoteSource) -> Result<()> {
    // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
    match source {
        QuoteSource::Consolidated => Ok(()),
        _ => Err(Error::new(
            ErrorKind::Unsupported,
            "Toss Securities offers only the consolidated feed of KRX and NXT",
        )),
    }
}

fn prices_request(codes: String) -> Request<Query> {
    Request::get(
        Path::fixed(PRICES_PATH),
        ApiGroup::MarketData,
        vec![("symbols", codes)],
    )
}

/// One element of the price response. The fields are read leniently, so that an element
/// nobody asked for cannot fail the call (TOSS-QUOTE-11). `timestamp` is not read
/// (TOSS-QUOTE-12).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WirePrice {
    #[serde(default)]
    symbol: Option<Value>,
    #[serde(default)]
    last_price: Option<Value>,
    #[serde(default)]
    currency: Option<Value>,
}

/// The last price of the element whose symbol is `code` (TOSS-QUOTE-7, 9, 10).
fn find(prices: &[WirePrice], code: &str) -> Result<Price> {
    let Some(element) = prices
        .iter()
        .find(|price| price.symbol.as_ref().and_then(Value::as_str) == Some(code))
    else {
        // A symbol is public information, so the error may name it.
        return Err(Error::new(
            ErrorKind::NotFound,
            format!("the price response has no symbol {code}"),
        ));
    };
    PRICES.expect_won(element.currency.as_ref())?;
    PRICES.won("lastPrice", element.last_price.as_ref())
}

/// The fields read from the price limit response.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireLimits {
    #[serde(default)]
    upper_limit_price: Option<Value>,
    #[serde(default)]
    lower_limit_price: Option<Value>,
    #[serde(default)]
    currency: Option<Value>,
}

#[cfg(test)]
mod tests;
