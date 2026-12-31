//! The list of listed symbols (`docs/spec/toss-symbols.md`).
//!
//! Toss Securities has two queries: the list of a market, and the details of up to 200
//! symbols. Whether a symbol trades on NXT is only in the details, so the list reads both.
//!
//! A test named `toss_symbol_N` refers to requirement `TOSS-SYMBOL-N` of the spec.

use std::collections::{HashMap, HashSet};

use hoga_core::jiff::civil::Date;
use hoga_core::rust_decimal::Decimal;
use hoga_core::{
    Error, ErrorKind, ListedSymbol, Listing, LiveMode, Quantity, Result, SecurityKind, Symbol,
};
use serde::Deserialize;
use serde_json::Value;

use crate::client::Toss;
use crate::http::{ApiGroup, Path, Request};
use crate::wire::decimal;

const LIST_PATH: &str = "/api/v1/stocks/all";
const DETAILS_PATH: &str = "/api/v1/stocks";

/// The most symbols one details query takes (TOSS-SYMBOL-3).
const BATCH: usize = 200;

/// The markets read, in the order of the result (TOSS-SYMBOL-11).
const MARKETS: [&str; 2] = ["KOSPI", "KOSDAQ"];

impl<M: LiveMode> Toss<M> {
    /// Every active symbol on KOSPI and KOSDAQ that Toss Securities trades: KOSPI first, then
    /// KOSDAQ, each in the order of the broker's list.
    ///
    /// The call reads the list of each market and then the details of every symbol, 200 a
    /// request: about 2,700 symbols make 16 requests and take a few seconds at the default
    /// intervals. The list changes once a day, so read it once a day and keep it.
    ///
    /// What each [`ListedSymbol`] holds:
    ///
    /// - `kind` follows the broker's type; foreign ETFs are [`SecurityKind::Etf`].
    /// - `nxt` says whether the symbol trades on NXT.
    /// - `isin`, `listed_on` and `shares` are given. `listed_on` is `None` when the broker
    ///   has no date.
    /// - `base_price` and `state` are `None`. Toss Securities says whether trading is
    ///   suspended, but not whether a symbol is an administrative issue or carries a
    ///   warning, so hoga does not claim a state.
    ///
    /// KONEX symbols are not read. A symbol that is suspended is in the list.
    ///
    /// ```no_run
    /// use hoga_toss::{Listing, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let symbols = toss.symbols().await?;
    /// let on_nxt = symbols.iter().filter(|listed| listed.nxt).count();
    /// let kosdaq = symbols
    ///     .iter()
    ///     .filter(|listed| listed.listing == Listing::Kosdaq)
    ///     .count();
    /// println!("{} symbols, {kosdaq} on KOSDAQ, {on_nxt} traded on NXT", symbols.len());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Decode`]: an element cannot be read. The error names the market and the
    ///   field and contains nothing from the element.
    /// - Any other reason a request failed. If any request of the call fails, the call fails;
    ///   no partial list is returned.
    pub async fn symbols(&self) -> Result<Vec<ListedSymbol>> {
        // The symbols of both lists, each once, at its first position (TOSS-SYMBOL-16).
        let mut listed: Vec<(Symbol, &'static str)> = Vec::new();
        let mut seen: HashSet<Symbol> = HashSet::new();
        for market in MARKETS {
            let request = Request::get(
                Path::fixed(LIST_PATH),
                ApiGroup::StockAll,
                vec![("market", market.to_owned())],
            );
            let raw = self.query(request).await?;
            for element in raw.result::<Vec<WireListed>>()? {
                let symbol = element
                    .symbol
                    .as_ref()
                    .and_then(Value::as_str)
                    .and_then(|code| Symbol::kr(code).ok())
                    .ok_or_else(|| unreadable(market, "symbol"))?;
                if seen.insert(symbol) {
                    listed.push((symbol, market));
                }
            }
        }

        let mut symbols = Vec::with_capacity(listed.len());
        let mut missing = 0_usize;
        for batch in listed.chunks(BATCH) {
            let codes: Vec<&str> = batch.iter().map(|(symbol, _)| symbol.code()).collect();
            let request = Request::get(
                Path::fixed(DETAILS_PATH),
                ApiGroup::Stock,
                vec![("symbols", codes.join(","))],
            );
            let raw = self.query(request).await?;
            let mut details: HashMap<String, WireDetails> = HashMap::new();
            for element in raw.result::<Vec<WireDetails>>()? {
                if let Some(code) = element.symbol.as_ref().and_then(Value::as_str) {
                    details.entry(code.to_owned()).or_insert(element);
                }
            }
            for (symbol, market) in batch {
                match details.get(symbol.code()) {
                    Some(details) => symbols.push(details.read(*symbol, market)?),
                    // A list can change between the two queries (TOSS-SYMBOL-12).
                    None => missing = missing.saturating_add(1),
                }
            }
        }
        if missing > 0 {
            tracing::warn!(
                missing,
                "some listed symbols had no details and were left out of the list"
            );
        }
        Ok(symbols)
    }
}

/// The error for a field that cannot be read. It names the market and the field and holds
/// nothing of the element (TOSS-SYMBOL-13).
fn unreadable(market: &str, field: &'static str) -> Error {
    Error::new(
        ErrorKind::Decode,
        format!("symbol list of {market}: cannot read {field}"),
    )
}

/// Reads a date written as `YYYY-MM-DD`. Other ISO 8601 forms are not what the broker
/// documents and are refused.
fn listing_date(text: &str) -> Option<Date> {
    let bytes = text.as_bytes();
    let dashed = bytes.len() == 10 && bytes.get(4) == Some(&b'-') && bytes.get(7) == Some(&b'-');
    dashed.then(|| text.parse().ok()).flatten()
}

/// One element of a market's list. Only the code is read from it (TOSS-SYMBOL-5).
#[derive(Deserialize)]
struct WireListed {
    #[serde(default)]
    symbol: Option<Value>,
}

/// The details of one symbol, read leniently so that a wrong value is reported by field and
/// an element nobody asked for cannot fail the call.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireDetails {
    #[serde(default)]
    symbol: Option<Value>,
    #[serde(default)]
    name: Option<Value>,
    #[serde(default)]
    isin_code: Option<Value>,
    #[serde(default)]
    market: Option<Value>,
    #[serde(default)]
    security_type: Option<Value>,
    #[serde(default)]
    list_date: Option<Value>,
    #[serde(default)]
    shares_outstanding: Option<Value>,
    #[serde(default)]
    korean_market_detail: Option<Value>,
}

impl WireDetails {
    /// `market` is the list the symbol came from; errors name it.
    fn read(&self, symbol: Symbol, market: &str) -> Result<ListedSymbol> {
        fn text<'a>(
            value: &'a Option<Value>,
            market: &str,
            field: &'static str,
        ) -> Result<&'a str> {
            value
                .as_ref()
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .ok_or_else(|| unreadable(market, field))
        }

        let name = text(&self.name, market, "name")?.to_owned();
        let listing = match text(&self.market, market, "market")? {
            "KOSPI" => Listing::Kospi,
            "KOSDAQ" => Listing::Kosdaq,
            _ => return Err(unreadable(market, "market")),
        };
        let kind = match text(&self.security_type, market, "securityType")? {
            "STOCK" => SecurityKind::Stock,
            "ETF" | "FOREIGN_ETF" => SecurityKind::Etf,
            "ETN" => SecurityKind::Etn,
            "REIT" => SecurityKind::Reit,
            "INFRASTRUCTURE_FUND" => SecurityKind::InfrastructureFund,
            "FOREIGN_STOCK" => SecurityKind::ForeignStock,
            "DEPOSITARY_RECEIPT" => SecurityKind::DepositaryReceipt,
            "STOCK_WARRANTS" => SecurityKind::Warrant,
            // The broker says its enumerations may grow.
            _ => SecurityKind::Other,
        };
        let nxt = self
            .korean_market_detail
            .as_ref()
            .and_then(|detail| detail.get("nxtSupported"))
            .and_then(Value::as_bool)
            .ok_or_else(|| unreadable(market, "koreanMarketDetail.nxtSupported"))?;
        let isin = text(&self.isin_code, market, "isinCode")?.to_owned();
        let shares = text(&self.shares_outstanding, market, "sharesOutstanding")
            .ok()
            .and_then(decimal)
            .filter(Decimal::is_integer)
            .and_then(|number| Quantity::new(number).ok())
            .ok_or_else(|| unreadable(market, "sharesOutstanding"))?;
        let listed_on = match &self.list_date {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_str()
                    .and_then(listing_date)
                    .ok_or_else(|| unreadable(market, "listDate"))?,
            ),
        };

        let listed = ListedSymbol::new(symbol, name, listing, kind, nxt)
            .with_isin(isin)
            .with_shares(shares);
        Ok(match listed_on {
            Some(date) => listed.with_listed_on(date),
            None => listed,
        })
    }
}

#[cfg(test)]
mod tests;
