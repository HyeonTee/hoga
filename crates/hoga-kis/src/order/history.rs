//! Today's orders (KIS-ORDER-50 to 59 in `docs/spec/kis-order.md`).

use std::str::FromStr;

use hoga_core::jiff::Timestamp;
use hoga_core::{AccountId, Amount, Error, ErrorKind, Mode, Price, Quantity, Result, Symbol};
use serde::Deserialize;

use super::{Order, OrderRef, OrderType, Side, is_number, routing_of};
use crate::client::Kis;
use crate::environment::Site;
use crate::http::{Query, Request};
use crate::kst::{self, KST};
use crate::portfolio::split;
use crate::wire::{Object, Text};

const PATH: &str = "/uapi/domestic-stock/v1/trading/inquire-daily-ccld";

/// The most pages fetched (KIS-ORDER-52).
const MAX_PAGES: usize = 100;

/// How much earlier than the send time an order may be and still count as a candidate during
/// reconciliation (KIS-ORDER-62). It covers the difference between this program's clock and the
/// broker's.
const CLOCK_MARGIN_SECONDS: i64 = 60;

/// What one row of the order history is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum OrderKind {
    /// A newly placed order.
    New,
    /// An amend of another order. An amend gets a new order number.
    Amend,
    /// A cancel of another order.
    Cancel,
}

/// One row of the order history.
///
/// Each amend and each cancel is a row of its own. Its [`original`](Self::original) is the number
/// of the order it targeted. The row of an order that was amended or cancelled shows a reduced
/// remaining quantity.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrderRecord {
    /// The reference to this order. If there is a remaining quantity, it can be passed as is to
    /// [`Kis::amend`] and [`Kis::cancel`].
    pub order: OrderRef,
    /// Whether this is a new order, an amend or a cancel.
    pub kind: OrderKind,
    /// The number of the order that the amend or cancel targeted. `None` for a new order.
    pub original: Option<String>,
    /// When the order was placed.
    pub ordered_at: Timestamp,
    /// The symbol.
    pub symbol: Symbol,
    /// The symbol's name.
    pub name: String,
    /// Whether this is a buy or a sell.
    pub side: Side,
    /// The order quantity.
    pub quantity: Quantity,
    /// The order price. `None` for a market order and for a cancel.
    pub price: Option<Price>,
    /// The filled quantity.
    pub filled_quantity: Quantity,
    /// The average fill price. `None` when there is no fill.
    pub average_fill_price: Option<Price>,
    /// The filled amount.
    pub filled_amount: Amount,
    /// The remaining (unfilled) quantity.
    pub remaining_quantity: Quantity,
    /// The quantity whose cancellation is confirmed.
    pub canceled_quantity: Quantity,
    /// The rejected quantity.
    pub rejected_quantity: Quantity,
}

impl<M: Mode> Kis<M> {
    /// Queries the orders placed today.
    ///
    /// "Today" is the date in Korean time (KST). The result includes filled and unfilled orders,
    /// amends and cancels, newest first. A client without order permission can call this too.
    ///
    /// ```no_run
    /// use hoga_kis::{AccountId, Kis, Quantity};
    ///
    /// # async fn example() -> hoga_kis::Result<()> {
    /// let kis = Kis::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    /// let account = AccountId::new("12345678-01")?;
    ///
    /// let nothing = Quantity::from(0_u32);
    /// for record in kis.orders(&account).await? {
    ///     if record.remaining_quantity > nothing {
    ///         println!("{}: {} unfilled", record.name, record.remaining_quantity);
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`]: the account number is not 10 digits (no request is sent),
    ///   or Korea Investment & Securities (KIS) does not accept the account number.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape.
    /// - Any other reason the request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn orders(&self, account: &AccountId) -> Result<Vec<OrderRecord>> {
        let (number, product) = split(account)?;
        let tr_id = tr_id(Site::of::<M::Environment>());
        let today = date_of(Timestamp::now());

        let mut records = Vec::new();
        let mut next: Option<Continuation> = None;
        for _ in 0..MAX_PAGES {
            let request = request(tr_id, number, product, &today, next.clone());
            let raw = self.query(request).await?;
            let page = raw.decode::<Wire<'_>>()?;
            page.collect(account, &mut records)?;
            if !raw.has_next_page() {
                return Ok(records);
            }
            let position = page.continuation()?;
            // Asking again from the same position would return the same page (KIS-PORTFOLIO-9).
            if next.as_ref() == Some(&position) {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "order history response: the next page is at the same position as this one",
                ));
            }
            next = Some(position);
        }
        Err(Error::new(
            ErrorKind::Decode,
            format!("order history response: not finished after {MAX_PAGES} pages"),
        ))
    }

    /// Finds the orders placed today that have the same terms as the given order.
    ///
    /// Use it to check whether an order with an unknown outcome
    /// ([`ErrorKind::OrderOutcomeUnknown`]) was accepted. Pass [`Error::order_sent_at`] as
    /// `since`. It returns the new orders accepted from around `since` on whose symbol, side,
    /// quantity, order type and price are the same.
    ///
    /// What it returns are candidates. An order carries no identifier attached by the sender, so
    /// if several orders with the same terms were placed, hoga cannot tell which one is that
    /// order.
    ///
    /// - Empty: the order was not accepted, or has not shown up in the history yet. Check again a
    ///   little later.
    /// - One: it is most likely that order.
    /// - Several: the caller has to tell them apart.
    ///
    /// ```no_run
    /// use hoga_kis::{AccountId, ErrorKind, Kis, Order, Paper};
    ///
    /// # async fn example(kis: &Kis<Paper>, account: &AccountId, order: &Order) -> hoga_kis::Result<()> {
    /// match kis.place(account, order).await {
    ///     Err(error) if error.kind() == ErrorKind::OrderOutcomeUnknown => {
    ///         let since = error.order_sent_at().unwrap_or_else(hoga_kis::jiff::Timestamp::now);
    ///         for candidate in kis.find_orders(account, order, since).await? {
    ///             println!("looks accepted: {}", candidate.order.number());
    ///         }
    ///     }
    ///     other => drop(other?),
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The same as [`Kis::orders`].
    pub async fn find_orders(
        &self,
        account: &AccountId,
        order: &Order,
        since: Timestamp,
    ) -> Result<Vec<OrderRecord>> {
        let mut records = self.orders(account).await?;
        records.retain(|record| record.could_be(order, since));
        Ok(records)
    }
}

impl OrderRecord {
    /// Whether this row could be the given order, sent around `since` (KIS-ORDER-61, 62).
    fn could_be(&self, order: &Order, since: Timestamp) -> bool {
        let price = match order.order_type {
            OrderType::Limit(price) => Some(price),
            OrderType::Market => None,
        };
        self.kind == OrderKind::New
            && self.symbol == order.symbol
            && self.side == order.side
            && self.quantity == order.quantity
            && self.price == price
            && self.ordered_at.as_second() >= since.as_second().saturating_sub(CLOCK_MARGIN_SECONDS)
    }
}

const fn tr_id(site: Site) -> &'static str {
    match site {
        Site::Paper => "VTTC0081R",
        Site::Live => "TTTC0081R",
    }
}

/// Writes the Korean date at the given time as `YYYYMMDD` (KIS-ORDER-50).
fn date_of(now: Timestamp) -> String {
    let date = KST.to_datetime(now).date();
    format!("{:04}{:02}{:02}", date.year(), date.month(), date.day())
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
    today: &str,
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
        .param("INQR_STRT_DT", today)
        .param("INQR_END_DT", today)
        .param("SLL_BUY_DVSN_CD", "00")
        .param("PDNO", "")
        .param("CCLD_DVSN", "00")
        .param("INQR_DVSN", "00")
        .param("INQR_DVSN_3", "00")
        .param("ORD_GNO_BRNO", "")
        .param("ODNO", "")
        .param("INQR_DVSN_1", "")
        .param("CTX_AREA_FK100", fk100)
        .param("CTX_AREA_NK100", nk100)
}

/// The response body. Deserializing does not fail here even when the shape is wrong, so that the
/// error can name the field at fault. Strings borrow from the body.
#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(borrow)]
    output1: Option<Vec<Object<Row<'a>>>>,
    #[serde(borrow)]
    ctx_area_fk100: Option<Text<'a>>,
    #[serde(borrow)]
    ctx_area_nk100: Option<Text<'a>>,
}

#[derive(Deserialize)]
struct Row<'a> {
    #[serde(borrow)]
    ord_dt: Option<Text<'a>>,
    #[serde(borrow)]
    ord_tmd: Option<Text<'a>>,
    #[serde(borrow)]
    ord_gno_brno: Option<Text<'a>>,
    #[serde(borrow)]
    odno: Option<Text<'a>>,
    #[serde(borrow)]
    orgn_odno: Option<Text<'a>>,
    #[serde(borrow)]
    excg_id_dvsn_cd: Option<Text<'a>>,
    #[serde(borrow)]
    cncl_yn: Option<Text<'a>>,
    #[serde(borrow)]
    pdno: Option<Text<'a>>,
    #[serde(borrow)]
    prdt_name: Option<Text<'a>>,
    #[serde(borrow)]
    sll_buy_dvsn_cd: Option<Text<'a>>,
    #[serde(borrow)]
    ord_qty: Option<Text<'a>>,
    #[serde(borrow)]
    ord_unpr: Option<Text<'a>>,
    #[serde(borrow)]
    ord_dvsn_cd: Option<Text<'a>>,
    #[serde(borrow)]
    tot_ccld_qty: Option<Text<'a>>,
    #[serde(borrow)]
    avg_prvs: Option<Text<'a>>,
    #[serde(borrow)]
    tot_ccld_amt: Option<Text<'a>>,
    #[serde(borrow)]
    rmn_qty: Option<Text<'a>>,
    #[serde(borrow)]
    cncl_cfrm_qty: Option<Text<'a>>,
    #[serde(borrow)]
    rjct_qty: Option<Text<'a>>,
}

impl Wire<'_> {
    fn collect(&self, account: &AccountId, records: &mut Vec<OrderRecord>) -> Result<()> {
        let Some(rows) = &self.output1 else {
            return Ok(());
        };
        records.reserve(rows.len());
        for row in rows {
            let Object::Present(row) = row else {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "order history response: `output1` has an element that is not an object",
                ));
            };
            records.push(row.to_record(account)?);
        }
        Ok(())
    }

    /// The position of the next page (KIS-ORDER-52).
    fn continuation(&self) -> Result<Continuation> {
        let value = |name: &'static str, text: &Option<Text<'_>>| {
            text.as_ref()
                .and_then(Text::as_str)
                .map(str::to_owned)
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::Decode,
                        format!(
                            "order history response: it says there is a next page, but field \
                             `{name}` is missing"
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

impl Row<'_> {
    fn to_record(&self, account: &AccountId) -> Result<OrderRecord> {
        let number = |name: &'static str, value: &Option<Text<'_>>| {
            text(name, value).and_then(|text| {
                if is_number(text) {
                    Ok(Box::<str>::from(text))
                } else {
                    Err(unreadable(name))
                }
            })
        };
        let order = OrderRef {
            account: account.clone(),
            branch: number("ord_gno_brno", &self.ord_gno_brno)?,
            number: number("odno", &self.odno)?,
            routing: routing_of(text("excg_id_dvsn_cd", &self.excg_id_dvsn_cd)?)
                .ok_or_else(|| unreadable("excg_id_dvsn_cd"))?,
        };
        // With no original order, the field arrives filled with zeros only.
        let original = Some(text("orgn_odno", &self.orgn_odno)?.trim())
            .filter(|number| number.bytes().any(|byte| byte != b'0'));
        let kind = match (text("cncl_yn", &self.cncl_yn)?, original) {
            ("Y", _) => OrderKind::Cancel,
            (_, Some(_)) => OrderKind::Amend,
            (_, None) => OrderKind::New,
        };
        // A market order has no price whatever `ord_unpr` holds (KIS-ORDER-66). The code is not
        // required: without it, the price alone decides.
        let market = self.ord_dvsn_cd.as_ref().and_then(Text::as_str) == Some(MARKET);
        let side = match text("sll_buy_dvsn_cd", &self.sll_buy_dvsn_cd)? {
            "01" => Side::Sell,
            "02" => Side::Buy,
            _ => return Err(unreadable("sll_buy_dvsn_cd")),
        };
        let symbol = text("pdno", &self.pdno)
            .and_then(|code| Symbol::kr(code).map_err(|_| unreadable("pdno")))?;
        Ok(OrderRecord {
            order,
            kind,
            original: original.map(str::to_owned),
            ordered_at: ordered_at(
                text("ord_dt", &self.ord_dt)?,
                text("ord_tmd", &self.ord_tmd)?,
            )?,
            symbol,
            name: text("prdt_name", &self.prdt_name)?.trim().to_owned(),
            side,
            quantity: field("ord_qty", &self.ord_qty)?,
            price: nonzero(field("ord_unpr", &self.ord_unpr)?).filter(|_| !market),
            filled_quantity: field("tot_ccld_qty", &self.tot_ccld_qty)?,
            average_fill_price: nonzero(field("avg_prvs", &self.avg_prvs)?),
            filled_amount: field("tot_ccld_amt", &self.tot_ccld_amt)?,
            remaining_quantity: field("rmn_qty", &self.rmn_qty)?,
            canceled_quantity: field("cncl_cfrm_qty", &self.cncl_cfrm_qty)?,
            rejected_quantity: field("rjct_qty", &self.rjct_qty)?,
        })
    }
}

/// The `ord_dvsn_cd` of a market order.
const MARKET: &str = "01";

/// Treats a price of 0 as absent. The price of a market order or a cancel is 0, and so is the
/// fill price before any fill.
fn nonzero(price: Price) -> Option<Price> {
    (!price.as_decimal().is_zero()).then_some(price)
}

/// Reads `YYYYMMDD` and `HHMMSS` as Korean time (KST).
fn ordered_at(date: &str, time: &str) -> Result<Timestamp> {
    if !kst::digits(date, 8) {
        return Err(unreadable("ord_dt"));
    }
    if !kst::digits(time, 6) {
        return Err(unreadable("ord_tmd"));
    }
    // When the digit counts are right but the value is not on the calendar, do not try to tell
    // which of the two is wrong.
    kst::date(date)
        .and_then(|date| kst::timestamp(date, time))
        .ok_or_else(|| unreadable("ord_dt, ord_tmd"))
}

/// One string field. The error carries only the field's name (KIS-ORDER-56).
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
        format!("order history response: field `{name}` is missing or unreadable"),
    )
}

#[cfg(test)]
mod tests;
