//! Placing, amending and cancelling orders (`docs/spec/kiwoom-order.md`).

use hoga_core::broker::ErrorExt;
use hoga_core::jiff::Timestamp;
use hoga_core::rust_decimal::Decimal;
use hoga_core::{
    Error, ErrorKind, Market, OrdersAllowed, Price, Quantity, Result, Routing, Symbol, Venue,
};
use serde::{Deserialize, Serialize};

use crate::client::Kiwoom;
use crate::http::{Mutation, Request};

mod history;

pub use history::{OrderKind, OrderRecord};

const PATH: &str = "/api/dostk/ordr";
const BUY_API_ID: &str = "kt10000";
const SELL_API_ID: &str = "kt10001";
const AMEND_API_ID: &str = "kt10002";
const CANCEL_API_ID: &str = "kt10003";

/// The side of an order.
///
/// Buy and sell are the only sides, and no more will be added (KIWOOM-ORDER-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Buy.
    Buy,
    /// Sell.
    Sell,
}

/// The type of an order.
///
/// A limit order always has a price and a market order cannot have one (KIWOOM-ORDER-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OrderType {
    /// Limit. Fills only at this price or a better one.
    Limit(Price),
    /// Market. Sets no price and goes in at whatever price it fills at now.
    Market,
}

/// An order to send.
///
/// Start with [`Order::buy`] or [`Order::sell`] and finish with [`OrderBuilder::limit`] or
/// [`OrderBuilder::market`]. Validation happens at construction, so the quantity and price of any
/// value of this type follow the rules.
///
/// ```
/// use hoga_kiwoom::{Order, OrderType, Price, Quantity, Routing, Side, Symbol, Venue};
///
/// # fn main() -> hoga_kiwoom::Result<()> {
/// let samsung = Symbol::kr("005930")?;
/// let order = Order::buy(samsung, Quantity::from(10_u32)).limit(Price::from(70_000_u32))?;
///
/// assert_eq!(order.side(), Side::Buy);
/// assert_eq!(order.order_type(), OrderType::Limit(Price::from(70_000_u32)));
/// // Unless another venue is chosen, the order goes to KRX.
/// assert_eq!(order.routing(), Routing::Venue(Venue::Krx));
///
/// let anywhere = Order::sell(samsung, Quantity::from(10_u32)).market()?.smart();
/// assert_eq!(anywhere.routing(), Routing::Smart);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    symbol: Symbol,
    side: Side,
    quantity: Quantity,
    order_type: OrderType,
    routing: Routing,
}

impl Order {
    /// Starts building a buy order.
    pub const fn buy(symbol: Symbol, quantity: Quantity) -> OrderBuilder {
        OrderBuilder {
            symbol,
            side: Side::Buy,
            quantity,
        }
    }

    /// Starts building a sell order.
    pub const fn sell(symbol: Symbol, quantity: Quantity) -> OrderBuilder {
        OrderBuilder {
            symbol,
            side: Side::Sell,
            quantity,
        }
    }

    /// Sends the order to a specific venue. The default is KRX (ADR-0004).
    #[must_use]
    pub const fn on(mut self, venue: Venue) -> Self {
        self.routing = Routing::Venue(venue);
        self
    }

    /// Leaves the order to the broker's smart order routing (SOR). The broker decides which venue
    /// it fills on.
    #[must_use]
    pub const fn smart(mut self) -> Self {
        self.routing = Routing::Smart;
        self
    }

    /// The symbol.
    #[must_use]
    pub const fn symbol(&self) -> Symbol {
        self.symbol
    }

    /// Whether this is a buy or a sell.
    #[must_use]
    pub const fn side(&self) -> Side {
        self.side
    }

    /// The quantity. A whole number, at least 1.
    #[must_use]
    pub const fn quantity(&self) -> Quantity {
        self.quantity
    }

    /// The order type.
    #[must_use]
    pub const fn order_type(&self) -> OrderType {
        self.order_type
    }

    /// Where the order is sent.
    #[must_use]
    pub const fn routing(&self) -> Routing {
        self.routing
    }
}

/// An order whose type has not been chosen yet.
///
/// This is not an order. Code that sends it without choosing an order type does not compile
/// (KIWOOM-ORDER-1).
///
/// ```compile_fail
/// use hoga_kiwoom::{Kiwoom, Order, Paper, Quantity, Symbol};
///
/// async fn example(kiwoom: &Kiwoom<Paper>, symbol: Symbol) {
///     let unfinished = Order::buy(symbol, Quantity::from(1_u32));
///     let _ = kiwoom.place(&unfinished).await;
/// }
/// ```
#[derive(Debug, Clone)]
#[must_use = "this is not an order until it is finished with `limit` or `market`"]
pub struct OrderBuilder {
    symbol: Symbol,
    side: Side,
    quantity: Quantity,
}

impl OrderBuilder {
    /// Finishes as a limit order.
    ///
    /// The tick size and the upper and lower price limits are not checked. The broker rejects an
    /// order that violates them.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidRequest`] if the quantity is not a whole number of at least 1, or the
    /// price is 0.
    pub fn limit(self, price: Price) -> Result<Order> {
        positive(price)?;
        self.finish(OrderType::Limit(price))
    }

    /// Finishes as a market order.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidRequest`] if the quantity is not a whole number of at least 1.
    pub fn market(self) -> Result<Order> {
        self.finish(OrderType::Market)
    }

    fn finish(self, order_type: OrderType) -> Result<Order> {
        let quantity = self.quantity.as_decimal();
        if quantity.is_zero() || !quantity.fract().is_zero() {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "the order quantity must be a whole number of at least 1",
            ));
        }
        Ok(Order {
            symbol: self.symbol,
            side: self.side,
            quantity: self.quantity,
            order_type,
            routing: Routing::default(),
        })
    }
}

/// A reference to an accepted order.
///
/// It holds everything an amend or a cancel needs: the symbol, the order number and the
/// routing. [`Kiwoom::place`] and [`Kiwoom::amend`] return it, and the results of
/// [`Kiwoom::orders`] contain it. To use it after the program restarts, store the parts and
/// rebuild it with [`OrderRef::new`].
///
/// ```
/// use hoga_kiwoom::{OrderRef, Routing, Symbol};
///
/// # fn main() -> hoga_kiwoom::Result<()> {
/// let order = OrderRef::new(Symbol::kr("005930")?, "0012345", Routing::default())?;
///
/// assert_eq!(order.number(), "0012345");
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OrderRef {
    symbol: Symbol,
    number: Box<str>,
    routing: Routing,
}

impl OrderRef {
    /// Rebuilds a reference from its stored parts.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidRequest`] if the symbol is not on the Korean market or the number is
    /// not 1 to 20 digits. The message does not include the values received.
    pub fn new(symbol: Symbol, number: &str, routing: Routing) -> Result<Self> {
        // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
        match symbol.market() {
            Market::Kr => {}
            _ => {
                return Err(Error::new(
                    ErrorKind::InvalidRequest,
                    "an order of Kiwoom Securities is for a symbol on the Korean market",
                ));
            }
        }
        if !is_number(number) {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "the order number must be 1 to 20 digits",
            ));
        }
        Ok(Self {
            symbol,
            number: number.into(),
            routing,
        })
    }

    /// The symbol of the order. Kiwoom Securities asks for it again on an amend or a cancel.
    #[must_use]
    pub const fn symbol(&self) -> Symbol {
        self.symbol
    }

    /// The order number, exactly as the broker wrote it, padded with leading zeros.
    #[must_use]
    pub fn number(&self) -> &str {
        &self.number
    }

    /// Where the order was accepted. Amends and cancels are sent there.
    #[must_use]
    pub const fn routing(&self) -> Routing {
        self.routing
    }
}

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
        let request = place_request(order).map_err(ErrorExt::order_not_placed)?;
        let accepted = self.mutate::<Accepted>(request).await?;
        accepted
            .value
            .order_ref(order.symbol, order.routing, accepted.sent_at)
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
    ///   [`original`](OrderRecord::original) is this order's number.
    /// - Otherwise the same as [`Kiwoom::place`].
    pub async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef> {
        let request = positive(price)
            .and_then(|()| amend_request(order, price))
            .map_err(ErrorExt::order_not_placed)?;
        let accepted = self.mutate::<Accepted>(request).await?;
        accepted
            .value
            .order_ref(order.symbol, order.routing, accepted.sent_at)
    }

    /// Cancels the whole remaining quantity of an order.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::OrderRejected`]: the broker rejected the cancel.
    /// - [`ErrorKind::OrderOutcomeUnknown`]: the cancel was sent, but whether it was accepted is
    ///   unknown. If it was, [`Kiwoom::orders`] has a cancel row whose
    ///   [`original`](OrderRecord::original) is this order's number.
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

fn place_request(order: &Order) -> Result<Request<Mutation>> {
    // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
    match order.symbol.market() {
        Market::Kr => {}
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "orders can be placed only for symbols on the Korean market",
            ));
        }
    }
    let (trde_tp, ord_uv) = match order.order_type {
        OrderType::Limit(price) => (LIMIT, plain(price.as_decimal())),
        OrderType::Market => (MARKET, String::new()),
    };
    let body = PlaceBody {
        dmst_stex_tp: venue_code(order.routing)?,
        stk_cd: order.symbol.code(),
        ord_qty: plain(order.quantity.as_decimal()),
        ord_uv,
        trde_tp,
        cond_uv: "",
    };
    let api_id = match order.side {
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
    let body = AmendBody {
        dmst_stex_tp: venue_code(order.routing)?,
        orig_ord_no: &order.number,
        stk_cd: order.symbol.code(),
        mdfy_qty: ALL,
        mdfy_uv: plain(price.as_decimal()),
        mdfy_cond_uv: "",
    };
    Request::post(PATH, AMEND_API_ID, &body)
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
    let body = CancelBody {
        dmst_stex_tp: venue_code(order.routing)?,
        orig_ord_no: &order.number,
        stk_cd: order.symbol.code(),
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
            .filter(|text| is_number(text));
        match number {
            Some(number) => Ok(OrderRef {
                symbol,
                number: number.into(),
                routing,
            }),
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
