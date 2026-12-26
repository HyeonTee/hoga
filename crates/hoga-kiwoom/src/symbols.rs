//! The list of listed symbols (`docs/spec/kiwoom-symbols.md`).
//!
//! Kiwoom Securities answers with every symbol of a market in one response. Its field names
//! are camel case here, unlike those of every other API ("Symbol list" in
//! `docs/brokers/kiwoom.md`).

use hoga_core::{
    Error, ErrorKind, ListedSymbol, Listing, Mode, Price, Result, SecurityKind, Symbol,
    SymbolState, TradingWarning,
};
use serde::{Deserialize, Serialize};

use crate::client::Kiwoom;
use crate::http::{NextKey, Request};
use crate::kst;
use crate::wire::{Fields, Object, Text, text};

const PATH: &str = "/api/dostk/stkinfo";
const API_ID: &str = "ka10099";

/// The most requests one market may take (KIWOOM-SYMBOL-12). Every measured answer was one
/// page.
const MAX_REQUESTS: usize = 20;

/// The markets asked for, in the order their rows are returned (KIWOOM-SYMBOL-2).
const MARKETS: [MarketList; 3] = [
    MarketList {
        listing: Listing::Kospi,
        code: "0",
        fields: Fields("KOSPI symbol list"),
    },
    MarketList {
        listing: Listing::Kosdaq,
        code: "10",
        fields: Fields("KOSDAQ symbol list"),
    },
    MarketList {
        listing: Listing::Konex,
        code: "50",
        fields: Fields("KONEX symbol list"),
    },
];

/// The labels Kiwoom Securities uses for the two states read (KIWOOM-SYMBOL-14).
const HALTED: &str = "거래정지";
const ADMINISTRATIVE_ISSUE: &str = "관리종목";

/// A market asked for: what it is, the value of `mrkt_tp` that asks for it, and what an error
/// about its response is labelled with.
#[derive(Clone, Copy)]
struct MarketList {
    listing: Listing,
    code: &'static str,
    fields: Fields,
}

/// The kind a market code stands for (KIWOOM-SYMBOL-8). Shares of foreign companies and of
/// SPACs carry the same code as other shares.
fn kind_of(market_code: &str) -> SecurityKind {
    match market_code {
        "0" | "10" | "50" => SecurityKind::Stock,
        "8" => SecurityKind::Etf,
        "60" | "70" | "90" => SecurityKind::Etn,
        "6" => SecurityKind::Reit,
        "2" => SecurityKind::InfrastructureFund,
        "4" => SecurityKind::MutualFund,
        _ => SecurityKind::Other,
    }
}

/// The warning an `orderWarning` code stands for (KIWOOM-SYMBOL-15).
fn warning_of(code: &str) -> Option<TradingWarning> {
    match code {
        "0" => None,
        "1" => Some(TradingWarning::EtfCaution),
        "2" => Some(TradingWarning::Liquidation),
        "3" => Some(TradingWarning::Overheated),
        "4" => Some(TradingWarning::InvestmentRisk),
        "5" => Some(TradingWarning::InvestmentWarning),
        _ => Some(TradingWarning::Other),
    }
}

impl<M: Mode> Kiwoom<M> {
    /// Returns every symbol listed on KOSPI, KOSDAQ and KONEX.
    ///
    /// The call sends three requests, one per market, and the answers add up to about 1.5 MB.
    /// Fetch the list once a day and keep it, rather than calling this before every lookup.
    ///
    /// The rows come in the order KOSPI, then KOSDAQ, then KONEX. The ETFs, ETNs, REITs and
    /// funds listed on KOSPI are among the KOSPI rows; [`ListedSymbol::kind`] tells them apart.
    ///
    /// Every row has the listing day, the share count and the state
    /// ([`ListedSymbol::state`] is always `Some`), and the base price unless Kiwoom Securities
    /// has no price for the symbol. The list changes to a new trading day at a time that is
    /// not known, so early in the day the base price can still be that of the session before.
    /// The list carries no standard code, so [`ListedSymbol::isin`] is `None`. Shares of
    /// foreign companies and of SPACs carry the same market code as other shares, so they are
    /// [`SecurityKind::Stock`].
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, SecurityKind};
    ///
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let symbols = kiwoom.symbols().await?;
    /// let tradable = symbols
    ///     .iter()
    ///     .filter(|listed| listed.kind == SecurityKind::Stock)
    ///     .filter(|listed| listed.state.is_some_and(|state| !state.halted));
    /// for listed in tradable.take(5) {
    ///     println!("{} {}", listed.symbol, listed.name);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Decode`]: a response does not have the expected shape, or a row cannot
    ///   be read. The whole call fails; no partial list is returned.
    /// - Any other reason a request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn symbols(&self) -> Result<Vec<ListedSymbol>> {
        let mut symbols = Vec::new();
        for market in MARKETS {
            self.market(market, &mut symbols).await?;
        }
        Ok(symbols)
    }

    /// Appends the symbols of one market.
    async fn market(&self, market: MarketList, symbols: &mut Vec<ListedSymbol>) -> Result<()> {
        let body = Body {
            mrkt_tp: market.code,
        };
        let mut next: Option<NextKey> = None;
        for _ in 0..MAX_REQUESTS {
            let mut request = Request::query(PATH, API_ID, &body)?;
            if let Some(key) = next.take() {
                request = request.next_page(key);
            }
            let raw = self.query(request).await?;
            let wire: Wire<'_> = raw.decode()?;
            wire.collect(market, symbols)?;
            match raw.next_page() {
                Some(key) => next = Some(key.clone()),
                None => return Ok(()),
            }
        }
        Err(Error::new(
            ErrorKind::Decode,
            format!(
                "{}: not finished after {MAX_REQUESTS} requests",
                market.fields.0
            ),
        ))
    }
}

#[derive(Serialize)]
struct Body {
    mrkt_tp: &'static str,
}

/// The body of a response. The HTTP layer has already looked at the field that decides the
/// outcome (`return_code`).
///
/// Deserializing does not fail here even when a field has the wrong shape, so that the error
/// can name the field at fault. Strings borrow from the body.
#[derive(Deserialize)]
struct Wire<'a> {
    /// Missing or `null` when the market has no rows.
    #[serde(borrow)]
    list: Option<Vec<Object<Row<'a>>>>,
}

impl Wire<'_> {
    fn collect(&self, market: MarketList, symbols: &mut Vec<ListedSymbol>) -> Result<()> {
        let rows = self.list.as_deref().unwrap_or_default();
        symbols.reserve(rows.len());
        for row in rows {
            match row {
                Object::Present(row) => symbols.push(row.to_listed(market)?),
                Object::NotObject => {
                    return Err(Error::new(
                        ErrorKind::Decode,
                        format!("{}: a row is not an object", market.fields.0),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// The fields read from a row (KIWOOM-SYMBOL-7). The others are ignored.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row<'a> {
    #[serde(borrow)]
    code: Option<Text<'a>>,
    #[serde(borrow)]
    name: Option<Text<'a>>,
    #[serde(borrow)]
    list_count: Option<Text<'a>>,
    #[serde(borrow)]
    audit_info: Option<Text<'a>>,
    #[serde(borrow)]
    reg_day: Option<Text<'a>>,
    #[serde(borrow)]
    last_price: Option<Text<'a>>,
    #[serde(borrow)]
    state: Option<Text<'a>>,
    #[serde(borrow)]
    market_code: Option<Text<'a>>,
    #[serde(borrow)]
    order_warning: Option<Text<'a>>,
    #[serde(borrow)]
    nxt_enable: Option<Text<'a>>,
}

impl Row<'_> {
    fn to_listed(&self, market: MarketList) -> Result<ListedSymbol> {
        let fields = market.fields;
        let required = |name: &str, value| text(value).ok_or_else(|| fields.unreadable(name));

        let symbol =
            Symbol::kr(required("code", &self.code)?).map_err(|_| fields.unreadable("code"))?;
        let name = required("name", &self.name)?.trim();
        if name.is_empty() {
            return Err(fields.unreadable("name"));
        }
        let nxt = match required("nxtEnable", &self.nxt_enable)? {
            "Y" => true,
            "N" => false,
            _ => return Err(fields.unreadable("nxtEnable")),
        };
        let listed_on = kst::date(required("regDay", &self.reg_day)?)
            .ok_or_else(|| fields.unreadable("regDay"))?;
        let base_price: Price = fields.plain("lastPrice", &self.last_price)?;
        let audit = required("auditInfo", &self.audit_info)?;
        let state = required("state", &self.state)?;
        // Each field shows one state of a symbol that is in both, and not the same one.
        let is = |label| audit == label || state.split('|').any(|part| part == label);

        let state = SymbolState::new(
            is(HALTED),
            is(ADMINISTRATIVE_ISSUE),
            warning_of(required("orderWarning", &self.order_warning)?),
        );
        let listed = ListedSymbol::new(
            symbol,
            name.to_owned(),
            market.listing,
            kind_of(required("marketCode", &self.market_code)?),
            nxt,
        )
        .with_listed_on(listed_on)
        .with_shares(fields.plain("listCount", &self.list_count)?)
        .with_state(state);
        // A price of 0 means Kiwoom Securities has none for the symbol (KIWOOM-SYMBOL-13).
        Ok(if base_price.as_decimal().is_zero() {
            listed
        } else {
            listed.with_base_price(base_price)
        })
    }
}

#[cfg(test)]
mod tests;
