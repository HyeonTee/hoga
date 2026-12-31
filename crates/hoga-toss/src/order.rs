//! Placing, amending and cancelling orders (`docs/spec/toss-order.md`).
//!
//! Every order request is a mutation: it goes out once and is never resent (ADR-0007).
//!
//! A test named `toss_order_N` refers to requirement `TOSS-ORDER-N` of the spec.

use hoga_core::broker::ErrorExt;
use hoga_core::rust_decimal::Decimal;
use hoga_core::{
    Error, ErrorKind, LiveMode, Order, OrderRef, OrderType, OrdersAllowed, Price, Result, Routing,
    Side, Symbol,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::account::TossAccount;
use crate::http::{ApiGroup, Mutation, Path, Raw, Request};
use crate::wire::korean_code;

mod history;

const PLACE_PATH: &str = "/api/v1/orders";
const ORDER_PATH: &str = "/api/v1/orders/{orderId}";
const AMEND_PATH: &str = "/api/v1/orders/{orderId}/modify";
const CANCEL_PATH: &str = "/api/v1/orders/{orderId}/cancel";
const ORDER_ID: &str = "orderId";

/// The most bytes of an order ID (TOSS-ORDER-7).
const MAX_ORDER_ID_BYTES: usize = 256;

/// Toss Securities routes every order itself (TOSS-ORDER-8).
pub(crate) const ROUTING: Routing = Routing::Smart;

impl<M: LiveMode + OrdersAllowed> TossAccount<M> {
    /// Places an order for the day on the account.
    ///
    /// Toss Securities routes every order itself between KRX and NXT, so an order names no
    /// routing or [`Routing::Smart`]. The account must be set to consolidated routing in the
    /// Toss Securities app. The request is sent once and never again (ADR-0007).
    ///
    /// hoga does not check the tick size, the price limits or the trading hours, and does
    /// not confirm an order of 100 million won or more on the user's behalf: such an order
    /// is refused by the broker.
    ///
    /// ```no_run
    /// use hoga_toss::{AccountSeq, ErrorKind, LiveTrading, Order, Price, Quantity, Symbol, Toss};
    ///
    /// # async fn example(toss: &Toss<LiveTrading>) -> hoga_toss::Result<()> {
    /// let account = toss.account(AccountSeq::new(1)?);
    /// let order = Order::buy(Symbol::kr("005930")?, Quantity::from(1_u32))
    ///     .limit(Price::from(70_000_u32))?;
    ///
    /// match account.place(&order).await {
    ///     Ok(placed) => println!("accepted for {}", placed.symbol()),
    ///     Err(error) if error.kind() == ErrorKind::OrderOutcomeUnknown => {
    ///         // Not known whether it was accepted. Look for it; do not send it again.
    ///         let since = error.order_sent_at().unwrap_or_else(hoga_toss::jiff::Timestamp::now);
    ///         let candidates = account.find_orders(&order, since).await?;
    ///         println!("{} candidates", candidates.len());
    ///     }
    ///     Err(error) => return Err(error),
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// An account of a client without order permission cannot call this (TOSS-ORDER-1,
    /// TOSS-CLIENT-6).
    ///
    /// ```compile_fail
    /// use hoga_toss::{LiveReadOnly, Order, TossAccount};
    ///
    /// async fn example(account: &TossAccount<LiveReadOnly>, order: &Order) {
    ///     let _ = account.place(order).await;
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market, the order names
    ///   a venue, or this version does not know the order type. No request is sent.
    /// - [`ErrorKind::InvalidRequest`]: the limit price is not a whole number of won (no
    ///   request is sent), or the broker found the request invalid.
    /// - [`ErrorKind::OrderRejected`]: the broker refused the order. The reason is in
    ///   [`Error::broker`].
    /// - [`ErrorKind::MarketClosed`]: orders are not taken at this hour.
    /// - [`ErrorKind::OrderOutcomeUnknown`]: the order was sent, but whether it was accepted
    ///   is unknown. [`Error::order_sent_at`] holds when sending began.
    /// - Any other reason the request failed. [`Error::order_definitely_not_placed`] says
    ///   whether the order is known not to have been placed.
    pub async fn place(&self, order: &Order) -> Result<OrderRef> {
        let request = place_request(order).map_err(ErrorExt::order_not_placed)?;
        let raw = self.mutate(request).await?;
        accepted(&raw, order.symbol())
    }

    /// Changes the price of what is left of an order. Returns the reference of the order
    /// that replaces it; the old reference no longer names an open order.
    ///
    /// Toss Securities requires the quantity in an amend, so hoga first reads the order and
    /// sends what is left of it. If that read fails, nothing is amended. The order can be
    /// filled between the read and the amend; the broker then decides, and hoga follows its
    /// answer. The amend itself is sent once and never again (ADR-0007).
    ///
    /// ```no_run
    /// use hoga_toss::{LiveTrading, OrderRef, Price, TossAccount};
    ///
    /// # async fn example(account: &TossAccount<LiveTrading>, placed: &OrderRef) -> hoga_toss::Result<()> {
    /// let replaced = account.amend(placed, Price::from(70_100_u32)).await?;
    /// account.cancel(&replaced).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`]: the price is 0 or not a whole number of won. No
    ///   request is sent.
    /// - [`ErrorKind::Unsupported`]: the symbol of the reference is not on the Korean market.
    ///   No request is sent.
    /// - [`ErrorKind::OrderRejected`]: nothing is left of the order (the amend is not sent),
    ///   or the broker refused the amend.
    /// - [`ErrorKind::NotFound`]: the account has no such order.
    /// - [`ErrorKind::OrderOutcomeUnknown`]: the amend was sent, but whether it was accepted
    ///   is unknown.
    /// - Any other reason a request failed. An error of the read before the amend has
    ///   [`Error::order_definitely_not_placed`] set.
    pub async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef> {
        let price = whole_won(price).map_err(ErrorExt::order_not_placed)?;
        let read = order_request(order).map_err(ErrorExt::order_not_placed)?;
        // Nothing has been sent that could change the order, so a failure here is certain
        // not to have amended it (TOSS-ORDER-32).
        let left = self
            .query(read)
            .await
            .and_then(|raw| history::quantity_left(&raw))
            .map_err(ErrorExt::order_not_placed)?;
        let body = AmendBody {
            order_type: LIMIT,
            quantity: left,
            price,
        };
        let request = Path::with_value(AMEND_PATH, ORDER_ID, order.number())
            .and_then(|path| Request::post(path, ApiGroup::Order, &body))
            .map_err(ErrorExt::order_not_placed)?;
        let raw = self.mutate(request).await?;
        accepted(&raw, order.symbol())
    }

    /// Cancels what is left of an order.
    ///
    /// The request is sent once and never again (ADR-0007).
    ///
    /// ```no_run
    /// use hoga_toss::{LiveTrading, OrderRef, TossAccount};
    ///
    /// # async fn example(account: &TossAccount<LiveTrading>, placed: &OrderRef) -> hoga_toss::Result<()> {
    /// account.cancel(placed).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`]: the symbol of the reference is not on the Korean market.
    ///   No request is sent.
    /// - [`ErrorKind::OrderRejected`]: the broker refused the cancel, for example because the
    ///   order is already filled or cancelled.
    /// - [`ErrorKind::NotFound`]: the account has no such order.
    /// - [`ErrorKind::OrderOutcomeUnknown`]: the cancel was sent, but whether it was accepted
    ///   is unknown.
    /// - Any other reason the request failed.
    pub async fn cancel(&self, order: &OrderRef) -> Result<()> {
        let request = korean_code(&order.symbol())
            .and_then(|_| Path::with_value(CANCEL_PATH, ORDER_ID, order.number()))
            .and_then(|path| Request::post(path, ApiGroup::Order, &Empty {}))
            .map_err(ErrorExt::order_not_placed)?;
        // The ID in the answer is that of the cancel request; nothing can be done with it
        // (TOSS-ORDER-42).
        self.mutate(request).await?;
        Ok(())
    }
}

const BUY: &str = "BUY";
const SELL: &str = "SELL";
const LIMIT: &str = "LIMIT";
const MARKET: &str = "MARKET";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlaceBody<'a> {
    symbol: &'a str,
    side: &'static str,
    order_type: &'static str,
    quantity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    price: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AmendBody {
    order_type: &'static str,
    quantity: String,
    price: String,
}

#[derive(Serialize)]
struct Empty {}

fn place_request(order: &Order) -> Result<Request<Mutation>> {
    let symbol = order.symbol();
    let code = korean_code(&symbol)?;
    match order.routing() {
        None | Some(Routing::Smart) => {}
        // Venues and routings can grow, so this arm also covers those hoga adds later.
        Some(_) => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "Toss Securities routes every order itself; an order cannot name a venue",
            ));
        }
    }
    let (order_type, price) = match order.order_type() {
        OrderType::Limit(price) => (LIMIT, Some(whole_won(price)?)),
        OrderType::Market => (MARKET, None),
        // Order types can grow. An unknown one is not sent.
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "this version of hoga-toss does not know this order type",
            ));
        }
    };
    let body = PlaceBody {
        symbol: code,
        side: match order.side() {
            Side::Buy => BUY,
            Side::Sell => SELL,
        },
        order_type,
        quantity: plain(order.quantity().as_decimal()),
        price,
    };
    Request::post(Path::fixed(PLACE_PATH), ApiGroup::Order, &body)
}

/// The query that reads one order.
fn order_request(order: &OrderRef) -> Result<Request<crate::http::Query>> {
    korean_code(&order.symbol())?;
    let path = Path::with_value(ORDER_PATH, ORDER_ID, order.number())?;
    Ok(Request::get(path, ApiGroup::OrderHistory, Vec::new()))
}

/// A limit price as Toss Securities takes it for a Korean symbol: a whole number of won
/// above zero, as digits (TOSS-ORDER-21, 30).
fn whole_won(price: Price) -> Result<String> {
    let value = price.as_decimal();
    if value.is_zero() || !value.is_integer() {
        return Err(Error::new(
            ErrorKind::InvalidRequest,
            "the price of a limit order must be a whole number of won greater than 0",
        ));
    }
    Ok(plain(value))
}

/// Digits without trailing zeros.
pub(crate) fn plain(value: Decimal) -> String {
    value.normalize().to_string()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Accepted {
    #[serde(default)]
    order_id: Option<Value>,
}

/// The reference of the order an answer names (TOSS-ORDER-22, 35).
fn accepted(raw: &Raw, symbol: Symbol) -> Result<OrderRef> {
    let order = raw
        .result::<Accepted>()
        .ok()
        .and_then(|accepted| accepted.order_id)
        .as_ref()
        .and_then(Value::as_str)
        .filter(|id| id.len() <= MAX_ORDER_ID_BYTES)
        .and_then(|id| OrderRef::new(symbol, id, ROUTING).ok());
    match order {
        Some(order) => Ok(order),
        // The request was accepted. Do not mark it as not placed (ADR-0007, TOSS-ORDER-23).
        None => {
            let error = Error::new(
                ErrorKind::OrderOutcomeUnknown,
                "the request was accepted, but the order ID could not be read from the \
                 response; check today's orders",
            );
            Err(match raw.sent_at() {
                Some(at) => error.with_order_sent_at(at),
                None => error,
            })
        }
    }
}

#[cfg(test)]
mod tests;
