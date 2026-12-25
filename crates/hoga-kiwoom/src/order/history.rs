//! Today's orders (KIWOOM-ORDER-50 to 66 in `docs/spec/kiwoom-order.md`).

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::Date;
use hoga_core::{Error, ErrorKind, Mode, Price, Quantity, Result, Side, Symbol};
use serde::{Deserialize, Serialize};

use super::{Order, OrderRef, OrderType, is_number, routing_of};
use crate::client::Kiwoom;
use crate::http::{NextKey, Request};
use crate::kst;
use crate::wire::{Fields, Object, Text, prefixed_symbol, text};

const PATH: &str = "/api/dostk/acnt";
const API_ID: &str = "kt00007";
const FIELDS: Fields = Fields("order history");

/// The most requests one call may take (KIWOOM-ORDER-52).
const MAX_REQUESTS: usize = 100;

/// How much earlier than the send time an order may be and still count as a candidate during
/// reconciliation (KIWOOM-ORDER-62). It covers the difference between this program's clock and
/// the broker's.
const CLOCK_MARGIN_SECONDS: i64 = 60;

/// What one row of the order history is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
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
/// Each amend and each cancel is a row of its own. Its [`original`](Self::original) is the
/// number of the order it targeted. An amend replaces the order: the row of the order that was
/// amended then shows a remaining quantity of 0, and the row of the amend carries what remains.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrderRecord {
    /// The reference to this order. If there is a remaining quantity, it can be passed as is to
    /// [`Kiwoom::amend`] and [`Kiwoom::cancel`].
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
    /// The price the order was filled at. `None` when there is no fill.
    pub fill_price: Option<Price>,
    /// The remaining (unfilled) quantity.
    pub remaining_quantity: Quantity,
}

impl<M: Mode> Kiwoom<M> {
    /// Queries the orders placed today from the account the key belongs to.
    ///
    /// "Today" is the date in Korean time (KST). The result includes filled and unfilled
    /// orders, amends and cancels, newest first. An order the broker refused is not in it. A
    /// client without order permission can call this too.
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, Quantity};
    ///
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let nothing = Quantity::from(0_u32);
    /// for record in kiwoom.orders().await? {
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
    /// - [`ErrorKind::Decode`]: a response does not have the expected shape, or the history
    ///   does not end.
    /// - Any other reason a request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn orders(&self) -> Result<Vec<OrderRecord>> {
        let today = kst::today(Timestamp::now());
        let body = Body {
            ord_dt: kst::compact(today).ok_or_else(|| {
                Error::new(
                    ErrorKind::InvalidRequest,
                    "today's date cannot be written with a four-digit year",
                )
            })?,
            qry_tp: "2",
            stk_bond_tp: "1",
            sell_tp: "0",
            stk_cd: "",
            fr_ord_no: "",
            dmst_stex_tp: "%",
        };

        let mut records = Vec::new();
        let mut next: Option<NextKey> = None;
        for _ in 0..MAX_REQUESTS {
            let mut request = Request::query(PATH, API_ID, &body)?;
            if let Some(key) = &next {
                request = request.next_page(key.clone());
            }
            let raw = self.query(request).await?;
            raw.decode::<Wire<'_>>()?.collect(today, &mut records)?;
            match raw.next_page() {
                None => return Ok(records),
                // Asking again from the same position would return the same page.
                Some(key) if next.as_ref() == Some(key) => {
                    return Err(Error::new(
                        ErrorKind::Decode,
                        "order history: the next page is the page that was just asked for",
                    ));
                }
                Some(key) => next = Some(key.clone()),
            }
        }
        Err(Error::new(
            ErrorKind::Decode,
            format!("order history: not finished after {MAX_REQUESTS} requests"),
        ))
    }

    /// Finds the orders placed today that have the same terms as the given order.
    ///
    /// Use it to check whether an order with an unknown outcome
    /// ([`ErrorKind::OrderOutcomeUnknown`]) was accepted. Pass [`Error::order_sent_at`] as
    /// `since`. It returns the new orders accepted from around `since` on whose symbol, side,
    /// quantity, order type and price are the same.
    ///
    /// What it returns are candidates. An order carries no identifier attached by the sender,
    /// so if several orders with the same terms were placed, hoga cannot tell which one is that
    /// order.
    ///
    /// - Empty: the order was not accepted, or has not shown up in the history yet. Check again
    ///   a little later.
    /// - One: it is most likely that order.
    /// - Several: the caller has to tell them apart.
    ///
    /// ```no_run
    /// use hoga_kiwoom::{ErrorKind, Kiwoom, Order, Paper};
    ///
    /// # async fn example(kiwoom: &Kiwoom<Paper>, order: &Order) -> hoga_kiwoom::Result<()> {
    /// match kiwoom.place(order).await {
    ///     Err(error) if error.kind() == ErrorKind::OrderOutcomeUnknown => {
    ///         let since = error
    ///             .order_sent_at()
    ///             .unwrap_or_else(hoga_kiwoom::jiff::Timestamp::now);
    ///         for candidate in kiwoom.find_orders(order, since).await? {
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
    /// The same as [`Kiwoom::orders`].
    pub async fn find_orders(&self, order: &Order, since: Timestamp) -> Result<Vec<OrderRecord>> {
        let mut records = self.orders().await?;
        records.retain(|record| record.could_be(order, since));
        Ok(records)
    }
}

impl OrderRecord {
    /// Whether this row could be the given order, sent around `since` (KIWOOM-ORDER-61, 62).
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

/// The body of the request (KIWOOM-ORDER-51).
#[derive(Serialize)]
struct Body {
    ord_dt: String,
    qry_tp: &'static str,
    stk_bond_tp: &'static str,
    sell_tp: &'static str,
    stk_cd: &'static str,
    fr_ord_no: &'static str,
    dmst_stex_tp: &'static str,
}

/// The body of a response. The HTTP layer has already looked at the field that decides the
/// outcome (`return_code`).
///
/// Deserializing does not fail here even when a field has the wrong shape, so that the error
/// can name the field at fault. Strings borrow from the body.
#[derive(Deserialize)]
struct Wire<'a> {
    /// Empty when there are no orders.
    #[serde(borrow)]
    acnt_ord_cntr_prps_dtl: Option<Vec<Object<Row<'a>>>>,
}

impl Wire<'_> {
    fn collect(&self, today: Date, records: &mut Vec<OrderRecord>) -> Result<()> {
        let rows = self.acnt_ord_cntr_prps_dtl.as_deref().unwrap_or_default();
        records.reserve(rows.len());
        for row in rows {
            match row {
                Object::Present(row) => records.push(row.to_record(today)?),
                Object::NotObject => {
                    return Err(Error::new(
                        ErrorKind::Decode,
                        "order history response: an order is not an object",
                    ));
                }
            }
        }
        Ok(())
    }
}

/// The fields read from an order (KIWOOM-ORDER-53). The others are ignored.
#[derive(Deserialize)]
struct Row<'a> {
    #[serde(borrow)]
    ord_no: Option<Text<'a>>,
    #[serde(borrow)]
    stk_cd: Option<Text<'a>>,
    #[serde(borrow)]
    trde_tp: Option<Text<'a>>,
    #[serde(borrow)]
    ord_qty: Option<Text<'a>>,
    #[serde(borrow)]
    ord_uv: Option<Text<'a>>,
    #[serde(borrow)]
    ord_tm: Option<Text<'a>>,
    #[serde(borrow)]
    ori_ord: Option<Text<'a>>,
    #[serde(borrow)]
    stk_nm: Option<Text<'a>>,
    #[serde(borrow)]
    io_tp_nm: Option<Text<'a>>,
    #[serde(borrow)]
    cntr_qty: Option<Text<'a>>,
    #[serde(borrow)]
    cntr_uv: Option<Text<'a>>,
    #[serde(borrow)]
    ord_remnq: Option<Text<'a>>,
    #[serde(borrow)]
    mdfy_cncl: Option<Text<'a>>,
    #[serde(borrow)]
    dmst_stex_tp: Option<Text<'a>>,
}

/// The `trde_tp` of a market order.
const MARKET: &str = "시장가";

impl Row<'_> {
    fn to_record(&self, today: Date) -> Result<OrderRecord> {
        let required = |name: &str, value| text(value).ok_or_else(|| FIELDS.unreadable(name));
        let symbol = prefixed_symbol(required("stk_cd", &self.stk_cd)?)
            .ok_or_else(|| FIELDS.unreadable("stk_cd"))?;
        let order = OrderRef {
            symbol,
            number: Some(required("ord_no", &self.ord_no)?)
                .filter(|number| is_number(number))
                .ok_or_else(|| FIELDS.unreadable("ord_no"))?
                .into(),
            routing: routing_of(required("dmst_stex_tp", &self.dmst_stex_tp)?)
                .ok_or_else(|| FIELDS.unreadable("dmst_stex_tp"))?,
        };
        // With no original order, the field arrives filled with zeros only.
        let original = Some(required("ori_ord", &self.ori_ord)?.trim())
            .filter(|number| number.bytes().any(|byte| byte != b'0'));
        let kind = match required("mdfy_cncl", &self.mdfy_cncl)? {
            "일반" => OrderKind::New,
            "정정" => OrderKind::Amend,
            "취소" => OrderKind::Cancel,
            _ => return Err(FIELDS.unreadable("mdfy_cncl")),
        };
        // The side is text such as `현금매수`, with what kind of order it is in front.
        let io = required("io_tp_nm", &self.io_tp_nm)?;
        let side = match (io.contains("매수"), io.contains("매도")) {
            (true, false) => Side::Buy,
            (false, true) => Side::Sell,
            (true, true) | (false, false) => return Err(FIELDS.unreadable("io_tp_nm")),
        };
        // A market order has no price whatever `ord_uv` holds (KIWOOM-ORDER-66). The field is
        // not required: without it, the price alone decides.
        let market = text(&self.trde_tp) == Some(MARKET);
        let ordered_at = kst::on(today, required("ord_tm", &self.ord_tm)?)
            .ok_or_else(|| FIELDS.unreadable("ord_tm"))?;
        Ok(OrderRecord {
            order,
            kind,
            original: original.map(str::to_owned),
            ordered_at,
            symbol,
            name: required("stk_nm", &self.stk_nm)?.trim().to_owned(),
            side,
            quantity: FIELDS.plain("ord_qty", &self.ord_qty)?,
            price: nonzero(FIELDS.plain("ord_uv", &self.ord_uv)?).filter(|_| !market),
            filled_quantity: FIELDS.plain("cntr_qty", &self.cntr_qty)?,
            fill_price: nonzero(FIELDS.plain("cntr_uv", &self.cntr_uv)?),
            remaining_quantity: FIELDS.plain("ord_remnq", &self.ord_remnq)?,
        })
    }
}

/// Treats a price of 0 as absent. The price of a market order or a cancel is 0, and so is the
/// fill price before any fill.
fn nonzero(price: Price) -> Option<Price> {
    (!price.as_decimal().is_zero()).then_some(price)
}

#[cfg(test)]
mod tests;
