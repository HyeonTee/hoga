//! Today's orders and the search for an order whose outcome is unknown
//! (`docs/spec/toss-order.md`, TOSS-ORDER-50 to 64).

use std::collections::HashSet;

use hoga_core::jiff::Timestamp;
use hoga_core::{
    Error, ErrorKind, LiveMode, Order, OrderKind, OrderRecord, OrderRef, OrderType, Quantity,
    Result, Side, Symbol,
};
use serde::Deserialize;
use serde_json::Value;

use super::{PLACE_PATH, ROUTING, plain};
use crate::account::TossAccount;
use crate::http::{ApiGroup, Path, Raw, Request};
use crate::kst;
use crate::wire::Fields;

const FIELDS: Fields = Fields("order");

/// The most closed orders one request returns, which is what hoga asks for (TOSS-ORDER-51).
const PAGE: &str = "100";
/// The most pages of closed orders one call reads (TOSS-ORDER-51).
const MAX_PAGES: usize = 100;

/// How far before `since` an order may have been stamped and still be a candidate
/// (TOSS-ORDER-60). It covers the difference between this program's clock and the broker's.
const CLOCK_MARGIN_SECONDS: i64 = 60;

impl<M: LiveMode> TossAccount<M> {
    /// The orders placed on the account today, oldest first.
    ///
    /// The list is the account's: orders placed through the Toss Securities app are in it
    /// too. An order that was amended appears twice, as the order that was replaced and as
    /// the one that replaced it; Toss Securities does not say which order replaced which, so
    /// [`OrderRecord::original`] is `None`. The name of the symbol, the cancelled quantity
    /// and the rejected quantity are `None` as well.
    ///
    /// ```no_run
    /// use hoga_toss::{AccountSeq, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let account = toss.account(AccountSeq::new(1)?);
    /// for record in account.orders().await? {
    ///     println!(
    ///         "{} {:?} {} filled {}",
    ///         record.symbol, record.side, record.quantity, record.filled_quantity
    ///     );
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Decode`]: a response does not have the expected shape, or the pages do
    ///   not end. The error names the field and holds no value.
    /// - Any other reason a request failed. If any request of the call fails, the call fails;
    ///   no partial list is returned.
    pub async fn orders(&self) -> Result<Vec<OrderRecord>> {
        // Read once, so that both queries ask for the same day (TOSS-ORDER-50).
        let today = kst::date_of(Timestamp::now()).to_string();
        let filter = |status: &'static str| {
            vec![
                ("status", status.to_owned()),
                ("from", today.clone()),
                ("to", today.clone()),
            ]
        };

        let request = Request::get(
            Path::fixed(PLACE_PATH),
            ApiGroup::OrderHistory,
            filter("OPEN"),
        );
        let raw = self.query(request).await?;
        let mut open = Vec::new();
        raw.result::<WirePage>()?.collect(&mut open)?;

        let mut closed = Vec::new();
        let mut cursor: Option<String> = None;
        let mut ended = false;
        for _ in 0..MAX_PAGES {
            let mut parameters = filter("CLOSED");
            parameters.push(("limit", PAGE.to_owned()));
            if let Some(cursor) = cursor.take() {
                parameters.push(("cursor", cursor));
            }
            let request = Request::get(Path::fixed(PLACE_PATH), ApiGroup::OrderHistory, parameters);
            let raw = self.query(request).await?;
            let page = raw.result::<WirePage>()?;
            page.collect(&mut closed)?;
            match page.next()? {
                Some(next) => cursor = Some(next),
                None => {
                    ended = true;
                    break;
                }
            }
        }
        if !ended {
            return Err(Error::new(
                ErrorKind::Decode,
                "order response: the pages of closed orders did not end within 100 requests",
            ));
        }

        // An order in both answers closed between the two queries: the later answer is the
        // one to believe (TOSS-ORDER-52).
        let closed_ids: HashSet<&str> = closed.iter().map(|record| record.order.number()).collect();
        open.retain(|record| !closed_ids.contains(record.order.number()));
        let mut records = open;
        records.append(&mut closed);
        // Stable, so orders of the same time keep the order of the answers (TOSS-ORDER-53).
        records.sort_by_key(|record| record.ordered_at);
        Ok(records)
    }

    /// Finds the orders placed today that have the same terms as the given order.
    ///
    /// Use it after [`ErrorKind::OrderOutcomeUnknown`], with the order that was sent and
    /// [`Error::order_sent_at`]. A candidate is a new order with the same symbol, side,
    /// quantity and price, ordered no earlier than 60 seconds before `since`. There may be
    /// none, one or several: Toss Securities has no way to tell two orders with the same
    /// terms apart. An empty result right after the error does not prove that the order was
    /// not placed; ask again after a moment.
    ///
    /// ```no_run
    /// use hoga_toss::jiff::Timestamp;
    /// use hoga_toss::{LiveReadOnly, Order, TossAccount};
    ///
    /// # async fn example(account: &TossAccount<LiveReadOnly>, order: &Order, sent_at: Timestamp) -> hoga_toss::Result<()> {
    /// let candidates = account.find_orders(order, sent_at).await?;
    /// match candidates.as_slice() {
    ///     [] => println!("not in the list yet"),
    ///     [one] => println!("looks accepted, {} left", one.remaining_quantity),
    ///     several => println!("{} orders with these terms", several.len()),
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The same as [`orders`](Self::orders).
    pub async fn find_orders(&self, order: &Order, since: Timestamp) -> Result<Vec<OrderRecord>> {
        let mut records = self.orders().await?;
        records.retain(|record| could_be(record, order, since));
        Ok(records)
    }
}

/// Whether a record could be the given order (TOSS-ORDER-60, 61).
fn could_be(record: &OrderRecord, order: &Order, since: Timestamp) -> bool {
    let price = match order.order_type() {
        OrderType::Limit(price) => Some(price),
        OrderType::Market => None,
        // An order of a type this version does not know was never sent, so no record is it.
        _ => return false,
    };
    record.kind == OrderKind::New
        && record.symbol == order.symbol()
        && record.side == order.side()
        && record.quantity == order.quantity()
        && record.price == price
        && record.ordered_at.as_second() >= since.as_second().saturating_sub(CLOCK_MARGIN_SECONDS)
}

/// What is left of the order a response describes, as digits, for an amend
/// (TOSS-ORDER-33).
pub(super) fn quantity_left(raw: &Raw) -> Result<String> {
    let order = raw.result::<WireOrder>()?;
    let (quantity, filled) = order.quantities()?;
    match quantity.checked_sub(filled) {
        Some(left) if !left.as_decimal().is_zero() => Ok(plain(left.as_decimal())),
        Some(_) | None => Err(Error::new(
            ErrorKind::OrderRejected,
            "nothing is left of the order to amend",
        )),
    }
}

/// One answer of the order list.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WirePage {
    orders: Vec<WireOrder>,
    #[serde(default)]
    next_cursor: Option<Value>,
    #[serde(default)]
    has_next: Option<Value>,
}

impl WirePage {
    fn collect(&self, records: &mut Vec<OrderRecord>) -> Result<()> {
        for order in &self.orders {
            if let Some(record) = order.to_record()? {
                records.push(record);
            }
        }
        Ok(())
    }

    /// The cursor of the next page, or `None` on the last page.
    fn next(self) -> Result<Option<String>> {
        match self.has_next {
            Some(Value::Bool(false)) => Ok(None),
            Some(Value::Bool(true)) => match self.next_cursor {
                Some(Value::String(cursor)) if !cursor.is_empty() => Ok(Some(cursor)),
                _ => Err(FIELDS.unreadable("nextCursor")),
            },
            _ => Err(FIELDS.unreadable("hasNext")),
        }
    }
}

/// One order, read leniently so that a wrong value is reported by field.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireOrder {
    #[serde(default)]
    order_id: Option<Value>,
    #[serde(default)]
    symbol: Option<Value>,
    #[serde(default)]
    side: Option<Value>,
    #[serde(default)]
    status: Option<Value>,
    #[serde(default)]
    price: Option<Value>,
    #[serde(default)]
    quantity: Option<Value>,
    #[serde(default)]
    currency: Option<Value>,
    #[serde(default)]
    ordered_at: Option<Value>,
    #[serde(default)]
    execution: Option<Value>,
}

/// A value that may be `null`.
fn nullable(value: Option<&Value>) -> Option<&Value> {
    value.filter(|value| !value.is_null())
}

impl WireOrder {
    fn executed(&self, key: &str) -> Option<&Value> {
        self.execution
            .as_ref()
            .and_then(|execution| execution.get(key))
    }

    /// The quantity ordered and the quantity filled.
    fn quantities(&self) -> Result<(Quantity, Quantity)> {
        Ok((
            FIELDS.shares("quantity", self.quantity.as_ref())?,
            FIELDS.shares("execution.filledQuantity", self.executed("filledQuantity"))?,
        ))
    }

    /// The record, or `None` for an order that is not in won (TOSS-ORDER-52).
    fn to_record(&self) -> Result<Option<OrderRecord>> {
        match self.currency.as_ref().and_then(Value::as_str) {
            Some("KRW") => {}
            Some(_) => return Ok(None),
            None => return Err(FIELDS.unreadable("currency")),
        }
        let symbol = self
            .symbol
            .as_ref()
            .and_then(Value::as_str)
            .and_then(|code| Symbol::kr(code).ok())
            .ok_or_else(|| FIELDS.unreadable("symbol"))?;
        let order = self
            .order_id
            .as_ref()
            .and_then(Value::as_str)
            .and_then(|id| OrderRef::new(symbol, id, ROUTING).ok())
            .ok_or_else(|| FIELDS.unreadable("orderId"))?;
        let side = match self.side.as_ref().and_then(Value::as_str) {
            Some("BUY") => Side::Buy,
            Some("SELL") => Side::Sell,
            _ => return Err(FIELDS.unreadable("side")),
        };
        let status = self
            .status
            .as_ref()
            .and_then(Value::as_str)
            .ok_or_else(|| FIELDS.unreadable("status"))?;
        // A refused amend or cancel is a record of its own (TOSS-ORDER-54). The statuses can
        // grow; one hoga does not know is an order (TOSS-ORDER-55).
        let kind = match status {
            "CANCEL_REJECTED" => OrderKind::Cancel,
            "REPLACE_REJECTED" => OrderKind::Amend,
            _ => OrderKind::New,
        };
        let ordered_at = self
            .ordered_at
            .as_ref()
            .and_then(Value::as_str)
            .and_then(kst::instant)
            .ok_or_else(|| FIELDS.unreadable("orderedAt"))?;
        let (quantity, filled) = self.quantities()?;
        let price = nullable(self.price.as_ref())
            .map(|value| FIELDS.price("price", Some(value)))
            .transpose()?;
        let average = nullable(self.executed("averageFilledPrice"))
            .map(|value| FIELDS.price("execution.averageFilledPrice", Some(value)))
            .transpose()?;
        let remaining = match status {
            "PENDING" | "PARTIAL_FILLED" | "PENDING_CANCEL" | "PENDING_REPLACE" => quantity
                .checked_sub(filled)
                .ok_or_else(|| FIELDS.unreadable("execution.filledQuantity"))?,
            _ => Quantity::from(0_u32),
        };
        let record = OrderRecord::new(
            order, kind, None, ordered_at, symbol, side, quantity, price, filled, average,
            remaining,
        );
        Ok(Some(match nullable(self.executed("filledAmount")) {
            Some(value) => {
                record.with_filled_amount(FIELDS.amount("execution.filledAmount", Some(value))?)
            }
            None => record,
        }))
    }
}
