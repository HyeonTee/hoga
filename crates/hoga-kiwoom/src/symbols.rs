//! The list of listed symbols (`docs/spec/kiwoom-symbols.md`).
//!
//! Kiwoom Securities answers with every symbol of a market in one response. Its field names
//! are camel case here, unlike those of every other API ("Symbol list" in
//! `docs/brokers/kiwoom.md`).

use hoga_core::jiff::civil::Date;
use hoga_core::{Error, ErrorKind, Mode, Price, Quantity, Result, Symbol};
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
const MARKETS: [Listing; 3] = [Listing::Kospi, Listing::Kosdaq, Listing::Konex];

/// The labels Kiwoom Securities uses for the two states read (KIWOOM-SYMBOL-14).
const HALTED: &str = "거래정지";
const ADMINISTRATIVE_ISSUE: &str = "관리종목";

/// A symbol listed on a Korean market, as Kiwoom Securities reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ListedSymbol {
    /// The symbol. Pass it to the queries and to orders.
    pub symbol: Symbol,
    /// The Korean name (`삼성전자`).
    pub name: String,
    /// The market the symbol is listed on.
    pub listing: Listing,
    /// What kind of security it is.
    pub kind: SecurityKind,
    /// Whether the symbol can be traded on NXT as well as on KRX.
    pub nxt: bool,
    /// The day the symbol was listed.
    pub listed_on: Date,
    /// The number of listed shares.
    pub shares: Quantity,
    /// The base price: the price the day's change and price limits are computed from, usually
    /// the previous close. `None` when Kiwoom Securities has no price for the symbol.
    ///
    /// The list changes to a new trading day at a time that is not known, so early in the day
    /// this can still be the base price of the session before.
    pub base_price: Option<Price>,
    /// Whether trading in the symbol is halted (거래정지).
    pub halted: bool,
    /// Whether the exchange has designated the symbol an administrative issue (관리종목), the
    /// step before delisting.
    pub administrative_issue: bool,
    /// The restriction the exchange has put on trading the symbol, if any.
    pub warning: Option<TradingWarning>,
}

/// The market a symbol is listed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Listing {
    /// KOSPI, the main board. ETFs and ETNs are listed here too.
    Kospi,
    /// KOSDAQ.
    Kosdaq,
    /// KONEX, the board for small young companies.
    Konex,
}

impl Listing {
    /// The value of `mrkt_tp` that asks for this market.
    const fn code(self) -> &'static str {
        match self {
            Self::Kospi => "0",
            Self::Kosdaq => "10",
            Self::Konex => "50",
        }
    }

    /// What an error about this market's response is labelled with.
    const fn fields(self) -> Fields {
        match self {
            Self::Kospi => Fields("KOSPI symbol list"),
            Self::Kosdaq => Fields("KOSDAQ symbol list"),
            Self::Konex => Fields("KONEX symbol list"),
        }
    }
}

/// The kind of a listed security.
///
/// Kiwoom Securities gives a market code per symbol. Shares of foreign companies and of SPACs
/// carry the same code as other shares, so they are [`SecurityKind::Stock`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SecurityKind {
    /// A share of a company (`0`, `10`, `50`).
    Stock,
    /// An exchange-traded fund (`8`).
    Etf,
    /// An exchange-traded note (`60`, `70`, `90`).
    Etn,
    /// A real estate investment trust (`6`).
    Reit,
    /// An infrastructure fund (`2`).
    InfrastructureFund,
    /// A mutual fund company (`4`).
    MutualFund,
    /// A market code hoga does not know.
    Other,
}

impl SecurityKind {
    fn of(market_code: &str) -> Self {
        match market_code {
            "0" | "10" | "50" => Self::Stock,
            "8" => Self::Etf,
            "60" | "70" | "90" => Self::Etn,
            "6" => Self::Reit,
            "2" => Self::InfrastructureFund,
            "4" => Self::MutualFund,
            _ => Self::Other,
        }
    }
}

/// A restriction the exchange has put on trading a symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TradingWarning {
    /// An ETF that needs care, such as a leveraged one (`1`).
    EtfCaution,
    /// Liquidation trading (정리매매): the last days of trading before delisting (`2`).
    Liquidation,
    /// A short-term overheated issue (단기과열) (`3`).
    Overheated,
    /// Investment risk (투자위험), the highest market alert (`4`).
    InvestmentRisk,
    /// Investment warning (투자경고), the market alert below investment risk (`5`).
    InvestmentWarning,
    /// A value hoga does not know.
    Other,
}

impl TradingWarning {
    fn of(code: &str) -> Option<Self> {
        match code {
            "0" => None,
            "1" => Some(Self::EtfCaution),
            "2" => Some(Self::Liquidation),
            "3" => Some(Self::Overheated),
            "4" => Some(Self::InvestmentRisk),
            "5" => Some(Self::InvestmentWarning),
            _ => Some(Self::Other),
        }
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
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, SecurityKind};
    ///
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let symbols = kiwoom.symbols().await?;
    /// let tradable = symbols
    ///     .iter()
    ///     .filter(|listed| listed.kind == SecurityKind::Stock && !listed.halted);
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
        for listing in MARKETS {
            self.market(listing, &mut symbols).await?;
        }
        Ok(symbols)
    }

    /// Appends the symbols of one market.
    async fn market(&self, listing: Listing, symbols: &mut Vec<ListedSymbol>) -> Result<()> {
        let body = Body {
            mrkt_tp: listing.code(),
        };
        let mut next: Option<NextKey> = None;
        for _ in 0..MAX_REQUESTS {
            let mut request = Request::query(PATH, API_ID, &body)?;
            if let Some(key) = next.take() {
                request = request.next_page(key);
            }
            let raw = self.query(request).await?;
            let wire: Wire<'_> = raw.decode()?;
            wire.collect(listing, symbols)?;
            match raw.next_page() {
                Some(key) => next = Some(key.clone()),
                None => return Ok(()),
            }
        }
        Err(Error::new(
            ErrorKind::Decode,
            format!(
                "{}: not finished after {MAX_REQUESTS} requests",
                listing.fields().0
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
    fn collect(&self, listing: Listing, symbols: &mut Vec<ListedSymbol>) -> Result<()> {
        let rows = self.list.as_deref().unwrap_or_default();
        symbols.reserve(rows.len());
        for row in rows {
            match row {
                Object::Present(row) => symbols.push(row.to_listed(listing)?),
                Object::NotObject => {
                    return Err(Error::new(
                        ErrorKind::Decode,
                        format!("{}: a row is not an object", listing.fields().0),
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
    fn to_listed(&self, listing: Listing) -> Result<ListedSymbol> {
        let fields = listing.fields();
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

        Ok(ListedSymbol {
            symbol,
            name: name.to_owned(),
            listing,
            kind: SecurityKind::of(required("marketCode", &self.market_code)?),
            nxt,
            listed_on,
            shares: fields.plain("listCount", &self.list_count)?,
            base_price: (!base_price.as_decimal().is_zero()).then_some(base_price),
            halted: is(HALTED),
            administrative_issue: is(ADMINISTRATIVE_ISSUE),
            warning: TradingWarning::of(required("orderWarning", &self.order_warning)?),
        })
    }
}

#[cfg(test)]
mod tests;
