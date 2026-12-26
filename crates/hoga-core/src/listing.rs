//! A symbol as a broker's list of listed symbols reports it, in the same shape whatever the
//! broker (the `core-symbols` spec).
//!
//! A broker crate builds a [`ListedSymbol`] with `new`, which takes what every broker
//! supplies, and adds what only some brokers supply with the `with_*` methods. A field that is
//! `None` means the broker's list does not give that value.

use jiff::civil::Date;

use crate::{Price, Quantity, Symbol};

#[cfg(test)]
mod tests;

/// A symbol listed on a Korean market, as a broker's list reports it.
///
/// ```
/// use hoga_core::{ListedSymbol, Listing, SecurityKind, Symbol};
///
/// let samsung = ListedSymbol::new(
///     Symbol::kr("005930")?,
///     "삼성전자".to_owned(),
///     Listing::Kospi,
///     SecurityKind::Stock,
///     true,
/// )
/// .with_isin("KR7005930003".to_owned());
///
/// assert_eq!(samsung.isin.as_deref(), Some("KR7005930003"));
/// assert_eq!(samsung.state, None);
/// # Ok::<(), hoga_core::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct ListedSymbol {
    /// The symbol. Pass it to the queries and to orders.
    pub symbol: Symbol,
    /// The Korean name (`삼성전자`).
    pub name: String,
    /// The market the symbol is listed on.
    pub listing: Listing,
    /// What kind of security it is. How finely the kinds are told apart depends on the broker.
    pub kind: SecurityKind,
    /// Whether the symbol can be traded on NXT as well as on KRX.
    pub nxt: bool,
    /// The 12-character standard code, an ISIN (`KR7005930003`). `None` when the broker's list
    /// does not carry it.
    pub isin: Option<String>,
    /// The day the symbol was listed. `None` when the broker's list does not carry it.
    pub listed_on: Option<Date>,
    /// The number of listed shares. `None` when the broker's list does not carry it.
    pub shares: Option<Quantity>,
    /// The base price: the price the day's change and price limits are computed from, usually
    /// the previous close. `None` when the broker's list does not carry it, or has no price
    /// for the symbol.
    pub base_price: Option<Price>,
    /// Whether the symbol is halted or under a designation of the exchange. `None` when the
    /// broker's list does not say; it does not mean that the symbol trades freely.
    pub state: Option<SymbolState>,
}

impl ListedSymbol {
    /// Creates a listed symbol from what every broker supplies. The arguments are in the order
    /// of the fields.
    #[must_use]
    pub const fn new(
        symbol: Symbol,
        name: String,
        listing: Listing,
        kind: SecurityKind,
        nxt: bool,
    ) -> Self {
        Self {
            symbol,
            name,
            listing,
            kind,
            nxt,
            isin: None,
            listed_on: None,
            shares: None,
            base_price: None,
            state: None,
        }
    }

    /// Sets the standard code.
    #[must_use]
    pub fn with_isin(mut self, isin: String) -> Self {
        self.isin = Some(isin);
        self
    }

    /// Sets the day the symbol was listed.
    #[must_use]
    pub const fn with_listed_on(mut self, listed_on: Date) -> Self {
        self.listed_on = Some(listed_on);
        self
    }

    /// Sets the number of listed shares.
    #[must_use]
    pub const fn with_shares(mut self, shares: Quantity) -> Self {
        self.shares = Some(shares);
        self
    }

    /// Sets the base price.
    #[must_use]
    pub const fn with_base_price(mut self, base_price: Price) -> Self {
        self.base_price = Some(base_price);
        self
    }

    /// Sets the state.
    #[must_use]
    pub const fn with_state(mut self, state: SymbolState) -> Self {
        self.state = Some(state);
        self
    }
}

/// Whether a symbol is halted or under a designation of the exchange.
///
/// The three values are reported together or not at all, so they are one value of
/// [`ListedSymbol::state`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[non_exhaustive]
pub struct SymbolState {
    /// Whether trading in the symbol is halted (거래정지).
    pub halted: bool,
    /// Whether the exchange has designated the symbol an administrative issue (관리종목), the
    /// step before delisting.
    pub administrative_issue: bool,
    /// The restriction the exchange has put on trading the symbol, if any.
    pub warning: Option<TradingWarning>,
}

impl SymbolState {
    /// Creates a state. The arguments are in the order of the fields.
    #[must_use]
    pub const fn new(
        halted: bool,
        administrative_issue: bool,
        warning: Option<TradingWarning>,
    ) -> Self {
        Self {
            halted,
            administrative_issue,
            warning,
        }
    }
}

/// The market a symbol is listed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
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

/// The kind of a listed security.
///
/// The kinds are every kind some broker tells apart. A broker whose list is coarser reports
/// the nearest kind it can: one that does not mark shares of foreign companies reports them as
/// [`SecurityKind::Stock`]. The broker crate's documentation of the query says which kinds it
/// reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SecurityKind {
    /// A share of a company.
    Stock,
    /// An exchange-traded fund.
    Etf,
    /// An exchange-traded note.
    Etn,
    /// A real estate investment trust.
    Reit,
    /// An infrastructure fund.
    InfrastructureFund,
    /// A mutual fund company.
    MutualFund,
    /// A beneficiary certificate.
    BeneficiaryCertificate,
    /// A warrant.
    Warrant,
    /// A depositary receipt.
    DepositaryReceipt,
    /// A share of a foreign company.
    ForeignStock,
    /// A kind hoga does not know.
    Other,
}

/// A restriction the exchange has put on trading a symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TradingWarning {
    /// An ETF that needs care, such as a leveraged one.
    EtfCaution,
    /// Liquidation trading (정리매매): the last days of trading before delisting.
    Liquidation,
    /// A short-term overheated issue (단기과열).
    Overheated,
    /// Investment risk (투자위험), the highest market alert.
    InvestmentRisk,
    /// Investment warning (투자경고), the market alert below investment risk.
    InvestmentWarning,
    /// A value hoga does not know.
    Other,
}
