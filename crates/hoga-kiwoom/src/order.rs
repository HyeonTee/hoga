//! Placing, amending and cancelling orders (`docs/spec/kiwoom-order.md`).

use hoga_core::broker::ErrorExt;
use hoga_core::jiff::Timestamp;
use hoga_core::rust_decimal::Decimal;
use hoga_core::{
    Error, ErrorKind, Market, Order, OrderRef, OrderType, OrdersAllowed, Price, Result, Routing,
    Side, Symbol, Venue,
};
use serde::{Deserialize, Serialize};

use crate::client::Kiwoom;
use crate::http::{Mutation, Request};

mod history;

const PATH: &str = "/api/dostk/ordr";
const BUY_API_ID: &str = "kt10000";
const SELL_API_ID: &str = "kt10001";
const AMEND_API_ID: &str = "kt10002";
const CANCEL_API_ID: &str = "kt10003";

impl<M: OrdersAllowed> Kiwoom<M> {
    /// Places an order from the account the key belongs to.
    ///
    /// Success means the order was accepted, not filled. That holds for market orders too. Check
    /// fills with [`Kiwoom::orders`].
    ///
    /// The order is sent once and is never resent, whatever happens. On an error, ask
    /// [`Error::order_definitely_not_placed`] whether it is certain that the order was not
    /// accepted. If it returns false, the order may have been accepted, so check with
    /// [`Kiwoom::find_orders`] before placing it again.
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, Order, Price, Quantity, Symbol};
    ///
    /// # async fn example() -> hoga_kiwoom::Result<()> {
    /// let kiwoom = Kiwoom::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    /// let samsung = Symbol::kr("005930")?;
    ///
    /// let order = Order::buy(samsung, Quantity::from(1_u32)).limit(Price::from(70_000_u32))?;
    /// match kiwoom.place(&order).await {
    ///     Ok(placed) => println!("accepted: {}", placed.number()),
    ///     Err(error) if error.order_definitely_not_placed() => println!("not accepted: {error}"),
    ///     Err(error) => {
    ///         // The order may have been accepted. Look for it in the order history before
    ///         // placing it again.
    ///         let since = error
    ///             .order_sent_at()
    ///             .unwrap_or_else(hoga_kiwoom::jiff::Timestamp::now);
    ///         let candidates = kiwoom.find_orders(&order, since).await?;
    ///         println!("unknown outcome; {} orders with the same terms", candidates.len());
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// A client without order permission cannot call this (KIWOOM-ORDER-10).
    ///
    /// ```compile_fail
    /// use hoga_kiwoom::{Kiwoom, LiveReadOnly, Order};
    ///
    /// async fn example(kiwoom: &Kiwoom<LiveReadOnly>, order: &Order) {
    ///     let _ = kiwoom.place(order).await;
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market, or this version does
    ///   not know the routing. No request is sent.
    /// - [`ErrorKind::OrderRejected`]: the broker rejected the order. The reason is in
    ///   [`Error::broker`].
    /// - [`ErrorKind::OrderOutcomeUnknown`]: the order was sent, but whether it was accepted is
    ///   unknown.
    /// - Any other reason the request failed. Rate limit and authentication failures are not
    ///   resent either.
    pub async fn place(&self, order: &Order) -> Result<OrderRef> {
        let routing = order.routing().unwrap_or(DEFAULT_ROUTING);
        let request = place_request(order, routing).map_err(ErrorExt::order_not_placed)?;
        let accepted = self.mutate::<Accepted>(request).await?;
        accepted
            .value
            .order_ref(order.symbol(), routing, accepted.sent_at)
    }

    /// Changes the price of the whole remaining quantity of an order.
    ///
    /// The broker gives an amend a new order number. The returned value refers to that order;
    /// use it for the next amend or cancel. The value passed in can no longer be used once the
    /// amend is accepted.
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, OrderRef, Paper, Price};
    ///
    /// # async fn example(kiwoom: &Kiwoom<Paper>, placed: OrderRef) -> hoga_kiwoom::Result<()> {
    /// let amended = kiwoom.amend(&placed, Price::from(70_100_u32)).await?;
    /// kiwoom.cancel(&amended).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`]: the price is 0. No request is sent.
    /// - [`ErrorKind::OrderRejected`]: the broker rejected the amend.
    /// - [`ErrorKind::OrderOutcomeUnknown`]: the amend was sent, but whether it was accepted is
    ///   unknown. If it was, [`Kiwoom::orders`] has an amend row whose
    ///   [`original`](crate::OrderRecord::original) is this order's number.
    /// - Otherwise the same as [`Kiwoom::place`].
    pub async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef> {
        let request = positive(price)
            .and_then(|()| amend_request(order, price))
            .map_err(ErrorExt::order_not_placed)?;
        let accepted = self.mutate::<Accepted>(request).await?;
        accepted
            .value
            .order_ref(order.symbol(), order.routing(), accepted.sent_at)
    }

    /// Cancels the whole remaining quantity of an order.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::OrderRejected`]: the broker rejected the cancel.
    /// - [`ErrorKind::OrderOutcomeUnknown`]: the cancel was sent, but whether it was accepted is
    ///   unknown. If it was, [`Kiwoom::orders`] has a cancel row whose
    ///   [`original`](crate::OrderRecord::original) is this order's number.
    /// - Otherwise the same as [`Kiwoom::place`].
    pub async fn cancel(&self, order: &OrderRef) -> Result<()> {
        let request = cancel_request(order).map_err(ErrorExt::order_not_placed)?;
        // Nothing can be done with the number a cancel receives. Knowing that it was accepted
        // is enough (KIWOOM-ORDER-41, 43).
        self.mutate::<Ignored>(request).await?;
        Ok(())
    }
}

/// Checks that the price is greater than 0 (KIWOOM-ORDER-3, 30).
fn positive(price: Price) -> Result<()> {
    if price.as_decimal().is_zero() {
        return Err(Error::new(
            ErrorKind::InvalidRequest,
            "the price of a limit order must be greater than 0",
        ));
    }
    Ok(())
}

pub(crate) fn is_number(text: &str) -> bool {
    (1..=20).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Converts a routing into the venue code of Kiwoom Securities.
fn venue_code(routing: Routing) -> Result<&'static str> {
    match routing {
        Routing::Venue(Venue::Krx) => Ok(KRX),
        Routing::Venue(Venue::Nxt) => Ok(NXT),
        Routing::Smart => Ok(SOR),
        // Venues and routings can grow. An unknown value is not sent.
        _ => Err(Error::new(
            ErrorKind::Unsupported,
            "this version of hoga-kiwoom does not know this routing",
        )),
    }
}

const KRX: &str = "KRX";
const NXT: &str = "NXT";
const SOR: &str = "SOR";

/// Converts a venue code into a routing. Returns `None` for an unknown code.
fn routing_of(code: &str) -> Option<Routing> {
    match code {
        KRX => Some(Routing::Venue(Venue::Krx)),
        NXT => Some(Routing::Venue(Venue::Nxt)),
        SOR => Some(Routing::Smart),
        _ => None,
    }
}

/// The body of an order request (KIWOOM-ORDER-12). Every value is sent as a string.
#[derive(Serialize)]
struct PlaceBody<'a> {
    dmst_stex_tp: &'static str,
    stk_cd: &'a str,
    ord_qty: String,
    ord_uv: String,
    trde_tp: &'static str,
    cond_uv: &'static str,
}

/// Where an order goes when it names no routing: KRX, the default routing of this broker
/// (ADR-0022).
const DEFAULT_ROUTING: Routing = Routing::Venue(Venue::Krx);

fn place_request(order: &Order, routing: Routing) -> Result<Request<Mutation>> {
    let symbol = korean(order.symbol())?;
    let (trde_tp, ord_uv) = match order.order_type() {
        OrderType::Limit(price) => (LIMIT, plain(price.as_decimal())),
        OrderType::Market => (MARKET, String::new()),
        // Order types can grow. An unknown one is not sent.
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "this version of hoga-kiwoom does not know this order type",
            ));
        }
    };
    let body = PlaceBody {
        dmst_stex_tp: venue_code(routing)?,
        stk_cd: symbol.code(),
        ord_qty: plain(order.quantity().as_decimal()),
        ord_uv,
        trde_tp,
        cond_uv: "",
    };
    let api_id = match order.side() {
        Side::Buy => BUY_API_ID,
        Side::Sell => SELL_API_ID,
    };
    Request::post(PATH, api_id, &body)
}

/// Writes a number without trailing zeros after the decimal point (KIWOOM-ORDER-24).
fn plain(value: Decimal) -> String {
    value.normalize().to_string()
}

const LIMIT: &str = "0";
const MARKET: &str = "3";
/// As a quantity to amend or cancel: the whole remaining quantity.
const ALL: &str = "0";

/// The body of an amend request (KIWOOM-ORDER-31).
#[derive(Serialize)]
struct AmendBody<'a> {
    dmst_stex_tp: &'static str,
    orig_ord_no: &'a str,
    stk_cd: &'a str,
    mdfy_qty: &'static str,
    mdfy_uv: String,
    mdfy_cond_uv: &'static str,
}

fn amend_request(order: &OrderRef, price: Price) -> Result<Request<Mutation>> {
    let symbol = korean(order.symbol())?;
    kiwoom_number(order)?;
    let body = AmendBody {
        dmst_stex_tp: venue_code(order.routing())?,
        orig_ord_no: order.number(),
        stk_cd: symbol.code(),
        mdfy_qty: ALL,
        mdfy_uv: plain(price.as_decimal()),
        mdfy_cond_uv: "",
    };
    Request::post(PATH, AMEND_API_ID, &body)
}

/// Checks that the symbol is on the Korean market, the only one Kiwoom's orders cover.
/// `OrderRef` also holds the order IDs of other brokers; Kiwoom issues digits
/// (KIWOOM-ORDER-21).
fn kiwoom_number(order: &OrderRef) -> Result<()> {
    if !is_number(order.number()) {
        return Err(Error::new(
            ErrorKind::InvalidRequest,
            "the order number of a Kiwoom order must be 1 to 20 digits",
        ));
    }
    Ok(())
}

fn korean(symbol: Symbol) -> Result<Symbol> {
    // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
    match symbol.market() {
        Market::Kr => Ok(symbol),
        _ => Err(Error::new(
            ErrorKind::Unsupported,
            "orders can be placed only for symbols on the Korean market",
        )),
    }
}

/// The body of a cancel request (KIWOOM-ORDER-31).
#[derive(Serialize)]
struct CancelBody<'a> {
    dmst_stex_tp: &'static str,
    orig_ord_no: &'a str,
    stk_cd: &'a str,
    cncl_qty: &'static str,
}

fn cancel_request(order: &OrderRef) -> Result<Request<Mutation>> {
    let symbol = korean(order.symbol())?;
    kiwoom_number(order)?;
    let body = CancelBody {
        dmst_stex_tp: venue_code(order.routing())?,
        orig_ord_no: order.number(),
        stk_cd: symbol.code(),
        cncl_qty: ALL,
    };
    Request::post(PATH, CANCEL_API_ID, &body)
}

/// The response to an accepted request. Deserializing does not fail even when the shape is
/// wrong; a missing number is reported when it is read.
#[derive(Deserialize)]
struct Accepted {
    ord_no: Option<serde_json::Value>,
}

impl Accepted {
    /// The reference to the accepted order (KIWOOM-ORDER-14, 15).
    fn order_ref(
        &self,
        symbol: Symbol,
        routing: Routing,
        sent_at: Option<Timestamp>,
    ) -> Result<OrderRef> {
        let number = self
            .ord_no
            .as_ref()
            .and_then(serde_json::Value::as_str)
            // Kiwoom issues numbers of 1 to 20 digits.
            .filter(|number| is_number(number))
            .and_then(|number| OrderRef::new(symbol, number, routing).ok());
        match number {
            Some(order) => Ok(order),
            // The order was accepted. Do not mark it as not placed (ADR-0007).
            None => {
                let error = Error::new(
                    ErrorKind::OrderOutcomeUnknown,
                    "the order was accepted, but the order number could not be read from the \
                     response; check the order history",
                );
                Err(match sent_at {
                    Some(at) => error.with_order_sent_at(at),
                    None => error,
                })
            }
        }
    }
}

/// A response whose content is not read.
#[derive(Deserialize)]
struct Ignored {}

#[cfg(test)]
mod tests;
