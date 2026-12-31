//! Order book query (`docs/spec/toss-order-book.md`).
//!
//! A test named `toss_book_N` refers to requirement `TOSS-BOOK-N` of the spec.

use hoga_core::{Level, LiveMode, OrderBook, QuoteSource, Result, Symbol};
use serde::Deserialize;
use serde_json::Value;

use crate::client::Toss;
use crate::http::{ApiGroup, Path, Request};
use crate::quote::consolidated;
use crate::wire::{Fields, korean_code};

const PATH: &str = "/api/v1/orderbook";
const FIELDS: Fields = Fields("order book");

impl<M: LiveMode> Toss<M> {
    /// The order book of a symbol on the consolidated feed of KRX and NXT, the only source
    /// Toss Securities offers.
    ///
    /// ```no_run
    /// use hoga_toss::{Symbol, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let book = toss.order_book(Symbol::kr("005930")?).await?;
    /// if let (Some(ask), Some(bid)) = (book.asks.first(), book.bids.first()) {
    ///     println!("best ask {} x {}, best bid {} x {}", ask.price, ask.quantity, bid.price, bid.quantity);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The same as [`order_book_on`](Self::order_book_on).
    pub async fn order_book(&self, symbol: Symbol) -> Result<OrderBook> {
        self.order_book_on(symbol, QuoteSource::Consolidated).await
    }

    /// The order book of a symbol, naming the source. Only
    /// [`QuoteSource::Consolidated`] is supported.
    ///
    /// Asks come from the lowest price and bids from the highest, as Toss Securities sent
    /// them; the number of levels is whatever the response holds. The totals of the book are
    /// `None`: the response has none, and the sum of the levels shown is not the total.
    ///
    /// The feed merges two venues whose orders do not match each other, so the best ask can
    /// be at or below the best bid. A program that takes the difference of the best prices
    /// must expect zero or a negative number.
    ///
    /// ```no_run
    /// use hoga_toss::{QuoteSource, Symbol, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let book = toss
    ///     .order_book_on(Symbol::kr("005930")?, QuoteSource::Consolidated)
    ///     .await?;
    /// assert!(book.total_ask_quantity.is_none());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`](hoga_core::ErrorKind::Unsupported): the source is not the
    ///   consolidated feed, or the symbol is not on the Korean market. No request is sent.
    /// - [`ErrorKind::NotFound`](hoga_core::ErrorKind::NotFound): Toss Securities has no such
    ///   symbol.
    /// - [`ErrorKind::Decode`](hoga_core::ErrorKind::Decode): the response does not have the
    ///   expected shape.
    /// - Any other reason the request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn order_book_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
    ) -> Result<OrderBook> {
        consolidated(source.into())?;
        let code = korean_code(&symbol)?;
        let request = Request::get(
            Path::fixed(PATH),
            ApiGroup::MarketData,
            vec![("symbol", code.to_owned())],
        );
        let raw = self.query(request).await?;
        raw.result::<Wire>()?.book(symbol)
    }
}

/// The fields read from the response. `timestamp` is not read (TOSS-BOOK-11).
#[derive(Deserialize)]
pub(crate) struct Wire {
    #[serde(default)]
    currency: Option<Value>,
    asks: Vec<WireLevel>,
    bids: Vec<WireLevel>,
}

impl Wire {
    /// The order book of the consolidated feed. The REST query and the realtime frame have
    /// the same shape (TOSS-RT-33).
    pub(crate) fn book(&self, symbol: Symbol) -> Result<OrderBook> {
        FIELDS.expect_won(self.currency.as_ref())?;
        Ok(OrderBook::new(
            symbol,
            QuoteSource::Consolidated,
            levels(&self.asks)?,
            levels(&self.bids)?,
        ))
    }
}

/// One level, read leniently so that a wrong value is reported by field.
#[derive(Deserialize)]
struct WireLevel {
    #[serde(default)]
    price: Option<Value>,
    #[serde(default)]
    volume: Option<Value>,
}

/// The levels in the order of the response (TOSS-BOOK-5). Neighbours are not checked against
/// each other (TOSS-BOOK-9).
fn levels(wire: &[WireLevel]) -> Result<Vec<Level>> {
    wire.iter()
        .map(|level| {
            Ok(Level::new(
                FIELDS.won("price", level.price.as_ref())?,
                FIELDS.shares("volume", level.volume.as_ref())?,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests;
