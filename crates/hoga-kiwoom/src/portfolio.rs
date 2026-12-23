//! Balance and positions query (`docs/spec/kiwoom-portfolio.md`).
//!
//! No single API of Kiwoom Securities holds everything. The positions and the totals come
//! from `kt00018`, and the deposit from `kt00004` ("Buying power and balance" in
//! `docs/brokers/kiwoom.md`).

use hoga_core::{Amount, Error, ErrorKind, Mode, Percent, Price, Quantity, Result, Symbol};
use serde::{Deserialize, Serialize};

use crate::client::Kiwoom;
use crate::http::{NextKey, Request};
use crate::wire::{Fields, Object, Text, text};

const PATH: &str = "/api/dostk/acnt";
/// The positions and the totals.
const HOLDINGS_API_ID: &str = "kt00018";
/// The deposit.
const DEPOSIT_API_ID: &str = "kt00004";
const HOLDINGS: Fields = Fields("balance");
const DEPOSIT: Fields = Fields("account valuation");

/// The most `kt00018` requests one call may take (KIWOOM-PORTFOLIO-6).
const MAX_REQUESTS: usize = 100;

/// The balance and positions of the account the key belongs to.
///
/// The values come from two requests, so a fill that happens in between can make the deposits
/// of the [`Balance`] disagree with the rest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Portfolio {
    /// Cash and valuation.
    pub balance: Balance,
    /// The positions, in the order the broker gave them.
    pub positions: Vec<Position>,
}

/// The cash and valuation of an account.
///
/// The values are exactly what Kiwoom Securities sent. hoga does not check how the fields
/// relate to one another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Balance {
    /// Deposit. A purchase does not lower it until it is settled, two business days later.
    pub deposit: Amount,
    /// The deposit as it will be once today's trades are settled (D+2 추정예수금).
    pub settled_deposit: Amount,
    /// Total purchase amount of the positions.
    pub purchase_amount: Amount,
    /// Total valuation of the positions: quantity times price, with nothing taken off.
    pub valuation: Amount,
    /// Total unrealized profit and loss of the positions, after the fees and the tax that
    /// selling them would cost. Negative for a loss.
    pub profit_loss: Amount,
    /// What the account is estimated to be worth: cash and positions together, after the fees
    /// and the tax that selling the positions would cost (추정예탁자산).
    pub estimated_assets: Amount,
}

/// One position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
    /// The valuation: quantity times price, with nothing taken off.
    pub valuation: Amount,
    /// The unrealized profit and loss, after the fees and the tax that selling would cost.
    /// Negative for a loss.
    pub profit_loss: Amount,
    /// The unrealized profit and loss rate. `3.91` means 3.91%.
    pub profit_loss_rate: Percent,
}

impl<M: Mode> Kiwoom<M> {
    /// Queries the balance and positions of the account the key belongs to.
    ///
    /// ```no_run
    /// use hoga_kiwoom::Kiwoom;
    ///
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let portfolio = kiwoom.portfolio().await?;
    /// println!("deposit {}", portfolio.balance.deposit);
    /// for position in &portfolio.positions {
    ///     println!("{} x{}", position.symbol, position.quantity);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Decode`]: a response does not have the expected shape, or the positions
    ///   do not end.
    /// - Any other reason a request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn portfolio(&self) -> Result<Portfolio> {
        let (totals, positions) = self.holdings().await?;
        let request = Request::query(
            PATH,
            DEPOSIT_API_ID,
            &Body {
                qry_tp: "0",
                dmst_stex_tp: "KRX",
            },
        )?;
        let raw = self.query(request).await?;
        let deposit: DepositWire<'_> = raw.decode()?;
        Ok(Portfolio {
            balance: Balance {
                deposit: DEPOSIT.signed("entr", &deposit.entr)?,
                settled_deposit: DEPOSIT.signed("d2_entra", &deposit.d2_entra)?,
                purchase_amount: totals.purchase_amount,
                valuation: totals.valuation,
                profit_loss: totals.profit_loss,
                estimated_assets: totals.estimated_assets,
            },
            positions,
        })
    }

    /// The totals of the first page and the positions of every page of `kt00018`.
    async fn holdings(&self) -> Result<(Totals, Vec<Position>)> {
        let body = Body {
            qry_tp: "1",
            dmst_stex_tp: "KRX",
        };
        let mut totals = None;
        let mut positions = Vec::new();
        let mut next: Option<NextKey> = None;
        for _ in 0..MAX_REQUESTS {
            let mut request = Request::query(PATH, HOLDINGS_API_ID, &body)?;
            if let Some(key) = &next {
                request = request.next_page(key.clone());
            }
            let raw = self.query(request).await?;
            let wire: HoldingsWire<'_> = raw.decode()?;
            let page = wire.totals()?;
            let totals = totals.get_or_insert(page);
            wire.collect(&mut positions)?;
            match raw.next_page() {
                None => return Ok((totals.clone(), positions)),
                Some(key) if next.as_ref() == Some(key) => {
                    return Err(Error::new(
                        ErrorKind::Decode,
                        "balance: the next page is the page that was just asked for",
                    ));
                }
                Some(key) => next = Some(key.clone()),
            }
        }
        Err(Error::new(
            ErrorKind::Decode,
            format!("balance: not finished after {MAX_REQUESTS} requests"),
        ))
    }
}

#[derive(Serialize)]
struct Body {
    qry_tp: &'static str,
    dmst_stex_tp: &'static str,
}

/// The part of a [`Balance`] that `kt00018` holds.
#[derive(Clone)]
struct Totals {
    purchase_amount: Amount,
    valuation: Amount,
    profit_loss: Amount,
    estimated_assets: Amount,
}

/// The body of a `kt00018` response. The HTTP layer has already looked at the field that
/// decides the outcome (`return_code`).
///
/// Deserializing does not fail here even when a field has the wrong shape, so that the error
/// can name the field at fault. Strings borrow from the body.
#[derive(Deserialize)]
struct HoldingsWire<'a> {
    #[serde(borrow)]
    tot_pur_amt: Option<Text<'a>>,
    #[serde(borrow)]
    tot_evlt_amt: Option<Text<'a>>,
    #[serde(borrow)]
    tot_evlt_pl: Option<Text<'a>>,
    #[serde(borrow)]
    prsm_dpst_aset_amt: Option<Text<'a>>,
    /// Empty when nothing is held.
    #[serde(borrow)]
    acnt_evlt_remn_indv_tot: Option<Vec<Object<Row<'a>>>>,
}

impl HoldingsWire<'_> {
    fn totals(&self) -> Result<Totals> {
        Ok(Totals {
            purchase_amount: HOLDINGS.plain("tot_pur_amt", &self.tot_pur_amt)?,
            valuation: HOLDINGS.plain("tot_evlt_amt", &self.tot_evlt_amt)?,
            profit_loss: HOLDINGS.signed("tot_evlt_pl", &self.tot_evlt_pl)?,
            estimated_assets: HOLDINGS.signed("prsm_dpst_aset_amt", &self.prsm_dpst_aset_amt)?,
        })
    }

    fn collect(&self, positions: &mut Vec<Position>) -> Result<()> {
        let rows = self.acnt_evlt_remn_indv_tot.as_deref().unwrap_or_default();
        positions.reserve(rows.len());
        for row in rows {
            match row {
                Object::Present(row) => positions.push(row.to_position()?),
                Object::NotObject => {
                    return Err(Error::new(
                        ErrorKind::Decode,
                        "balance response: a position is not an object",
                    ));
                }
            }
        }
        Ok(())
    }
}

/// The fields read from a position (KIWOOM-PORTFOLIO-11). The others are ignored.
#[derive(Deserialize)]
struct Row<'a> {
    #[serde(borrow)]
    stk_cd: Option<Text<'a>>,
    #[serde(borrow)]
    stk_nm: Option<Text<'a>>,
    #[serde(borrow)]
    rmnd_qty: Option<Text<'a>>,
    #[serde(borrow)]
    trde_able_qty: Option<Text<'a>>,
    #[serde(borrow)]
    pur_pric: Option<Text<'a>>,
    #[serde(borrow)]
    pur_amt: Option<Text<'a>>,
    #[serde(borrow)]
    cur_prc: Option<Text<'a>>,
    #[serde(borrow)]
    evlt_amt: Option<Text<'a>>,
    #[serde(borrow)]
    evltv_prft: Option<Text<'a>>,
    #[serde(borrow)]
    prft_rt: Option<Text<'a>>,
}

impl Row<'_> {
    fn to_position(&self) -> Result<Position> {
        Ok(Position {
            symbol: self.symbol()?,
            name: text(&self.stk_nm)
                .ok_or_else(|| HOLDINGS.unreadable("stk_nm"))?
                .trim()
                .to_owned(),
            quantity: HOLDINGS.plain("rmnd_qty", &self.rmnd_qty)?,
            orderable_quantity: HOLDINGS.plain("trde_able_qty", &self.trde_able_qty)?,
            average_price: HOLDINGS.plain("pur_pric", &self.pur_pric)?,
            purchase_amount: HOLDINGS.plain("pur_amt", &self.pur_amt)?,
            price: HOLDINGS.plain("cur_prc", &self.cur_prc)?,
            valuation: HOLDINGS.plain("evlt_amt", &self.evlt_amt)?,
            profit_loss: HOLDINGS.signed("evltv_prft", &self.evltv_prft)?,
            profit_loss_rate: HOLDINGS.signed("prft_rt", &self.prft_rt)?,
        })
    }

    /// The code comes behind a one-letter prefix such as `A` (KIWOOM-PORTFOLIO-23).
    fn symbol(&self) -> Result<Symbol> {
        let unreadable = || HOLDINGS.unreadable("stk_cd");
        let value = text(&self.stk_cd).ok_or_else(unreadable)?;
        let code = value
            .strip_prefix(|prefix: char| prefix.is_ascii_uppercase())
            .filter(|code| code.len() == 6)
            .ok_or_else(unreadable)?;
        Symbol::kr(code).map_err(|_| unreadable())
    }
}

/// The fields read from a `kt00004` response.
#[derive(Deserialize)]
struct DepositWire<'a> {
    #[serde(borrow)]
    entr: Option<Text<'a>>,
    #[serde(borrow)]
    d2_entra: Option<Text<'a>>,
}

#[cfg(test)]
mod tests;
