//! Balance and positions query (`docs/spec/kis-portfolio.md`).

use std::str::FromStr;

use hoga_core::{
    AccountId, Amount, Error, ErrorKind, Mode, Percent, Price, Quantity, Result, Symbol,
};
use serde::Deserialize;

use crate::client::Kis;
use crate::environment::Site;
use crate::http::{Query, Request};
use crate::wire::{Object, Text};

const PATH: &str = "/uapi/domestic-stock/v1/trading/inquire-balance";

/// The most pages fetched (KIS-PORTFOLIO-6).
const MAX_PAGES: usize = 100;

/// The balance and positions of one account.
///
/// When the positions fit in one page (20 on the paper server, 50 on the live server), the values
/// come from a single response and so from the same moment. Past that, each page is a separate
/// request, so fills that happen in between can be mixed in.
///
/// A portfolio holds the account number, so it cannot be serialized (KIS-SERDE-4, ADR-0011).
/// Its [`Balance`] and each [`Position`] can.
///
/// ```compile_fail
/// fn serializable<T: serde::Serialize>() {}
///
/// serializable::<hoga_kis::Portfolio>();
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Portfolio {
    /// The account that was queried. Only its last four digits show when printed.
    pub account: AccountId,
    /// Cash and valuation.
    pub balance: Balance,
    /// The positions, in the order the broker gave them. A symbol sold out during the day can be
    /// included with a quantity of 0.
    pub positions: Vec<Position>,
}

/// The cash and valuation of an account.
///
/// The values are exactly what Korea Investment & Securities (KIS) sent. hoga does not check how
/// the fields relate to one another.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Balance {
    /// Deposit.
    pub deposit: Amount,
    /// Total purchase amount of the positions.
    pub purchase_amount: Amount,
    /// Total valuation of the positions.
    pub valuation: Amount,
    /// Total unrealized profit and loss of the positions. Negative for a loss.
    pub profit_loss: Amount,
    /// Total valuation of the account: cash and positions valued together.
    pub total_valuation: Amount,
    /// Net assets.
    pub net_assets: Amount,
}

/// One position.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Position {
    /// The symbol.
    pub symbol: Symbol,
    /// The symbol's name.
    pub name: String,
    /// The quantity held.
    pub quantity: Quantity,
    /// The quantity that can be ordered (sold) now.
    pub orderable_quantity: Quantity,
    /// The average purchase price.
    pub average_price: Price,
    /// The purchase amount.
    pub purchase_amount: Amount,
    /// The last price.
    pub price: Price,
    /// The valuation.
    pub valuation: Amount,
    /// The unrealized profit and loss. Negative for a loss.
    pub profit_loss: Amount,
    /// The unrealized profit and loss rate. `3.91` means 3.91%.
    pub profit_loss_rate: Percent,
}

impl<M: Mode> Kis<M> {
    /// Queries the balance and positions of an account.
    ///
    /// The account number is 10 digits: the 8-digit account number (`CANO`) followed by the
    /// 2-digit product code. The product code of a general account is `01`.
    ///
    /// ```no_run
    /// use hoga_kis::{AccountId, Kis};
    ///
    /// # async fn example() -> hoga_kis::Result<()> {
    /// let kis = Kis::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    ///
    /// let account = AccountId::new("12345678-01")?;
    /// let portfolio = kis.portfolio(&account).await?;
    /// println!("{account} deposit {}", portfolio.balance.deposit);
    /// for position in &portfolio.positions {
    ///     println!("{} {} ({}%)", position.name, position.quantity, position.profit_loss_rate);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`]: the account number is not 10 digits (no request is sent),
    ///   or KIS does not accept the account number.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape.
    /// - Any other reason the request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn portfolio(&self, account: &AccountId) -> Result<Portfolio> {
        let (number, product) = split(account)?;
        let tr_id = tr_id(Site::of::<M::Environment>());

        let mut balance = None;
        let mut positions = Vec::new();
        let mut next: Option<Continuation> = None;
        for _ in 0..MAX_PAGES {
            let request = request(tr_id, number, product, next.clone());
            let raw = self.query(request).await?;
            let page = raw.decode::<Wire<'_>>()?;
            page.collect(&mut balance, &mut positions)?;
            if !raw.has_next_page() {
                let balance = balance.ok_or_else(|| {
                    Error::new(
                        ErrorKind::Decode,
                        "balance response: field `output2` is missing",
                    )
                })?;
                return Ok(Portfolio {
                    account: account.clone(),
                    balance,
                    positions,
                });
            }
            let position = page.continuation()?;
            // Asking again from the same position would return the same page (KIS-PORTFOLIO-9).
            if next.as_ref() == Some(&position) {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "balance response: the next page is at the same position as this one",
                ));
            }
            next = Some(position);
        }
        Err(Error::new(
            ErrorKind::Decode,
            format!("balance response: not finished after {MAX_PAGES} pages"),
        ))
    }
}

/// Splits an account number into the 8-digit account number (`CANO`) and the 2-digit product
/// code (KIS-PORTFOLIO-2).
pub(crate) fn split(account: &AccountId) -> Result<(&str, &str)> {
    let digits = account.expose();
    match (digits.len(), digits.split_at_checked(8)) {
        (10, Some(parts)) => Ok(parts),
        _ => Err(Error::new(
            ErrorKind::InvalidRequest,
            "a KIS account number must be 10 digits: an 8-digit account number followed by a \
             2-digit product code (the product code of a general account is 01)",
        )),
    }
}

const fn tr_id(site: Site) -> &'static str {
    match site {
        Site::Paper => "VTTC8434R",
        Site::Live => "TTTC8434R",
    }
}

/// The position of the next page. The values the response gave are sent back unchanged.
#[derive(Clone, PartialEq, Eq)]
struct Continuation {
    fk100: String,
    nk100: String,
}

fn request(
    tr_id: &'static str,
    number: &str,
    product: &str,
    next: Option<Continuation>,
) -> Request<Query> {
    let (request, fk100, nk100) = match next {
        Some(next) => (
            Request::get(PATH, tr_id).next_page(),
            next.fk100,
            next.nk100,
        ),
        None => (Request::get(PATH, tr_id), String::new(), String::new()),
    };
    request
        .param("CANO", number)
        .param("ACNT_PRDT_CD", product)
        .param("AFHR_FLPR_YN", "N")
        .param("OFL_YN", "")
        .param("INQR_DVSN", "02")
        .param("UNPR_DVSN", "01")
        .param("FUND_STTL_ICLD_YN", "N")
        .param("FNCG_AMT_AUTO_RDPT_YN", "N")
        .param("PRCS_DVSN", "00")
        .param("CTX_AREA_FK100", fk100)
        .param("CTX_AREA_NK100", nk100)
}

/// The response body. The HTTP layer has already looked at the fields that decide the outcome
/// (`rt_cd` and the like).
///
/// Deserializing does not fail here even when the shape is wrong, so that the error can name the
/// field at fault. Strings borrow from the body.
#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(borrow)]
    output1: Option<Vec<Object<Holding<'a>>>>,
    #[serde(borrow)]
    output2: Option<Vec<Object<Summary<'a>>>>,
    #[serde(borrow)]
    ctx_area_fk100: Option<Text<'a>>,
    #[serde(borrow)]
    ctx_area_nk100: Option<Text<'a>>,
}

#[derive(Deserialize)]
struct Holding<'a> {
    #[serde(borrow)]
    pdno: Option<Text<'a>>,
    #[serde(borrow)]
    prdt_name: Option<Text<'a>>,
    #[serde(borrow)]
    hldg_qty: Option<Text<'a>>,
    #[serde(borrow)]
    ord_psbl_qty: Option<Text<'a>>,
    #[serde(borrow)]
    pchs_avg_pric: Option<Text<'a>>,
    #[serde(borrow)]
    pchs_amt: Option<Text<'a>>,
    #[serde(borrow)]
    prpr: Option<Text<'a>>,
    #[serde(borrow)]
    evlu_amt: Option<Text<'a>>,
    #[serde(borrow)]
    evlu_pfls_amt: Option<Text<'a>>,
    #[serde(borrow)]
    evlu_pfls_rt: Option<Text<'a>>,
}

#[derive(Deserialize)]
struct Summary<'a> {
    #[serde(borrow)]
    dnca_tot_amt: Option<Text<'a>>,
    #[serde(borrow)]
    pchs_amt_smtl_amt: Option<Text<'a>>,
    #[serde(borrow)]
    evlu_amt_smtl_amt: Option<Text<'a>>,
    #[serde(borrow)]
    evlu_pfls_smtl_amt: Option<Text<'a>>,
    #[serde(borrow)]
    tot_evlu_amt: Option<Text<'a>>,
    #[serde(borrow)]
    nass_amt: Option<Text<'a>>,
}

impl Wire<'_> {
    /// Appends this page's positions, and reads the balance from this page if it has not been
    /// obtained yet.
    fn collect(&self, balance: &mut Option<Balance>, positions: &mut Vec<Position>) -> Result<()> {
        if let Some(holdings) = &self.output1 {
            positions.reserve(holdings.len());
            for holding in holdings {
                let Object::Present(holding) = holding else {
                    return Err(Error::new(
                        ErrorKind::Decode,
                        "balance response: `output1` has an element that is not an object",
                    ));
                };
                positions.push(holding.to_position()?);
            }
        }
        if balance.is_none()
            && let Some(first) = self.output2.as_ref().and_then(|items| items.first())
        {
            let Object::Present(summary) = first else {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "balance response: `output2` has an element that is not an object",
                ));
            };
            *balance = Some(summary.to_balance()?);
        }
        Ok(())
    }

    /// The position of the next page (KIS-PORTFOLIO-5).
    fn continuation(&self) -> Result<Continuation> {
        let value = |name: &'static str, text: &Option<Text<'_>>| {
            text.as_ref()
                .and_then(Text::as_str)
                .map(str::to_owned)
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::Decode,
                        format!(
                            "balance response: it says there is a next page, but field `{name}` \
                             is missing"
                        ),
                    )
                })
        };
        Ok(Continuation {
            fk100: value("ctx_area_fk100", &self.ctx_area_fk100)?,
            nk100: value("ctx_area_nk100", &self.ctx_area_nk100)?,
        })
    }
}

impl Holding<'_> {
    fn to_position(&self) -> Result<Position> {
        let symbol = text("pdno", &self.pdno)
            .and_then(|code| Symbol::kr(code).map_err(|_| unreadable("pdno")))?;
        Ok(Position {
            symbol,
            name: text("prdt_name", &self.prdt_name)?.trim().to_owned(),
            quantity: field("hldg_qty", &self.hldg_qty)?,
            orderable_quantity: field("ord_psbl_qty", &self.ord_psbl_qty)?,
            average_price: field("pchs_avg_pric", &self.pchs_avg_pric)?,
            purchase_amount: field("pchs_amt", &self.pchs_amt)?,
            price: field("prpr", &self.prpr)?,
            valuation: field("evlu_amt", &self.evlu_amt)?,
            profit_loss: field("evlu_pfls_amt", &self.evlu_pfls_amt)?,
            profit_loss_rate: field("evlu_pfls_rt", &self.evlu_pfls_rt)?,
        })
    }
}

impl Summary<'_> {
    fn to_balance(&self) -> Result<Balance> {
        Ok(Balance {
            deposit: field("dnca_tot_amt", &self.dnca_tot_amt)?,
            purchase_amount: field("pchs_amt_smtl_amt", &self.pchs_amt_smtl_amt)?,
            valuation: field("evlu_amt_smtl_amt", &self.evlu_amt_smtl_amt)?,
            profit_loss: field("evlu_pfls_smtl_amt", &self.evlu_pfls_smtl_amt)?,
            total_valuation: field("tot_evlu_amt", &self.tot_evlu_amt)?,
            net_assets: field("nass_amt", &self.nass_amt)?,
        })
    }
}

/// One string field. The error carries only the field's name (KIS-PORTFOLIO-12).
fn text<'a>(name: &'static str, value: &'a Option<Text<'_>>) -> Result<&'a str> {
    value
        .as_ref()
        .and_then(Text::as_str)
        .ok_or_else(|| unreadable(name))
}

/// Parses one field into a decimal type.
fn field<T: FromStr>(name: &'static str, value: &Option<Text<'_>>) -> Result<T> {
    text(name, value)?.parse().map_err(|_| unreadable(name))
}

fn unreadable(name: &'static str) -> Error {
    Error::new(
        ErrorKind::Decode,
        format!("balance response: field `{name}` is missing or unreadable"),
    )
}

#[cfg(test)]
mod tests;
