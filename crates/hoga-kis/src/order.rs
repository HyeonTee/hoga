//! Placing, amending and cancelling orders (`docs/spec/kis-order.md`).

use hoga_core::broker::ErrorExt;
use hoga_core::jiff::Timestamp;
use hoga_core::rust_decimal::Decimal;
use hoga_core::{
    AccountId, Error, ErrorKind, Market, OrdersAllowed, Price, Quantity, Result, Routing, Symbol,
    Venue,
};
use serde::{Deserialize, Serialize};

use crate::client::Kis;
use crate::environment::Site;
use crate::http::{Mutation, Request};
use crate::portfolio::split;

mod history;

pub use history::{OrderKind, OrderRecord};

const PLACE_PATH: &str = "/uapi/domestic-stock/v1/trading/order-cash";
const REVISE_PATH: &str = "/uapi/domestic-stock/v1/trading/order-rvsecncl";

/// The side of an order.
///
/// Buy and sell are the only sides, and no more will be added (KIS-ORDER-6).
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
/// A limit order always has a price and a market order cannot have one (KIS-ORDER-1).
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
/// use hoga_kis::{Order, OrderType, Price, Quantity, Routing, Side, Symbol, Venue};
///
/// # fn main() -> hoga_kis::Result<()> {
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
/// (KIS-ORDER-1).
///
/// ```compile_fail
/// use hoga_kis::{AccountId, Kis, Order, Paper, Quantity, Symbol};
///
/// async fn example(kis: &Kis<Paper>, account: &AccountId, symbol: Symbol) {
///     let unfinished = Order::buy(symbol, Quantity::from(1_u32));
///     let _ = kis.place(account, &unfinished).await;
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
/// It holds everything an amend or a cancel needs: the account, the branch number, the order
/// number and the routing. [`Kis::place`] and [`Kis::amend`] return it, and the results of
/// [`Kis::orders`] contain it. To use it after the program restarts, store the parts and rebuild
/// it with [`OrderRef::new`].
///
/// ```
/// use hoga_kis::{AccountId, OrderRef, Routing};
///
/// # fn main() -> hoga_kis::Result<()> {
/// let account = AccountId::new("12345678-01")?;
/// let order = OrderRef::new(account, "00950", "0000012345", Routing::default())?;
///
/// assert_eq!(order.number(), "0000012345");
/// // Only the last four digits of the account number are printed.
/// assert!(format!("{order:?}").contains("****7801"));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OrderRef {
    account: AccountId,
    branch: Box<str>,
    number: Box<str>,
    routing: Routing,
}

impl OrderRef {
    /// Rebuilds a reference from its stored parts.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidRequest`] if the account number is not 10 digits, or either number is
    /// not 1 to 20 digits. The message does not include the values received.
    pub fn new(account: AccountId, branch: &str, number: &str, routing: Routing) -> Result<Self> {
        split(&account)?;
        if !is_number(branch) || !is_number(number) {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "the branch number and the order number must each be 1 to 20 digits",
            ));
        }
        Ok(Self {
            account,
            branch: branch.into(),
            number: number.into(),
            routing,
        })
    }

    /// The account the order was placed from.
    #[must_use]
    pub const fn account(&self) -> &AccountId {
        &self.account
    }

    /// The branch number. Together with the order number it identifies the order.
    #[must_use]
    pub fn branch(&self) -> &str {
        &self.branch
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

impl<M: OrdersAllowed> Kis<M> {
    /// Places an order.
    ///
    /// Success means the order was accepted, not filled. That holds for market orders too. Check
    /// fills with [`Kis::orders`].
    ///
    /// The order is sent once and is never resent, whatever happens. On an error, ask
    /// [`Error::order_definitely_not_placed`] whether it is certain that the order was not
    /// accepted. If it returns false, the order may have been accepted, so check with
    /// [`Kis::find_orders`] before placing it again.
    ///
    /// ```no_run
    /// use hoga_kis::{AccountId, ErrorKind, Kis, Order, Price, Quantity, Symbol};
    ///
    /// # async fn example() -> hoga_kis::Result<()> {
    /// let kis = Kis::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    /// let account = AccountId::new("12345678-01")?;
    /// let samsung = Symbol::kr("005930")?;
    ///
    /// let order = Order::buy(samsung, Quantity::from(1_u32)).limit(Price::from(70_000_u32))?;
    /// match kis.place(&account, &order).await {
    ///     Ok(placed) => println!("accepted: {}", placed.number()),
    ///     Err(error) if error.order_definitely_not_placed() => println!("not accepted: {error}"),
    ///     Err(error) => {
    ///         // The order may have been accepted. Look for it in the order history before
    ///         // placing it again.
    ///         let since = error.order_sent_at().unwrap_or_else(hoga_kis::jiff::Timestamp::now);
    ///         let candidates = kis.find_orders(&account, &order, since).await?;
    ///         println!("unknown outcome; {} orders with the same terms", candidates.len());
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// A client without order permission cannot call this (KIS-ORDER-10).
    ///
    /// ```compile_fail
    /// use hoga_kis::{AccountId, Kis, LiveReadOnly, Order};
    ///
    /// async fn example(kis: &Kis<LiveReadOnly>, account: &AccountId, order: &Order) {
    ///     let _ = kis.place(account, order).await;
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`]: the account number is not 10 digits. No request is sent.
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market, or this version does
    ///   not know the routing. No request is sent.
    /// - [`ErrorKind::OrderRejected`]: the broker rejected the order. The reason is in
    ///   [`Error::broker`].
    /// - [`ErrorKind::OrderOutcomeUnknown`]: the order was sent, but whether it was accepted is
    ///   unknown.
    /// - Any other reason the request failed. Rate limit and authentication failures are not
    ///   resent either.
    pub async fn place(&self, account: &AccountId, order: &Order) -> Result<OrderRef> {
        let request = place_request(Site::of::<M::Environment>(), account, order)
            .map_err(ErrorExt::order_not_placed)?;
        let accepted = self.mutate::<Accepted>(request).await?;
        accepted
            .value
            .order_ref(account, order.routing, accepted.sent_at)
    }

    /// Changes the price of the whole remaining quantity of an order.
    ///
    /// The broker gives an amend a new order number. The returned value refers to that order;
    /// use it for the next amend or cancel. The value passed in can no longer be used once the
    /// amend is accepted.
    ///
    /// ```no_run
    /// use hoga_kis::{Kis, OrderRef, Paper, Price};
    ///
    /// # async fn example(kis: &Kis<Paper>, placed: OrderRef) -> hoga_kis::Result<()> {
    /// let amended = kis.amend(&placed, Price::from(70_100_u32)).await?;
    /// kis.cancel(&amended).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`]: the price is 0. No request is sent.
    /// - [`ErrorKind::OrderRejected`]: the broker rejected the amend. This happens when there is
    ///   no remaining quantity (fully filled, cancelled, or already amended) or the price equals
    ///   that of the original order.
    /// - [`ErrorKind::OrderOutcomeUnknown`]: the amend was sent, but whether it was accepted is
    ///   unknown. If it was, [`Kis::orders`] has an amend row whose
    ///   [`original`](OrderRecord::original) is this order's number.
    /// - Otherwise the same as [`Kis::place`].
    pub async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef> {
        let request = positive(price)
            .and_then(|()| {
                let site = Site::of::<M::Environment>();
                revise_request(site, order, Revision::Amend(price))
            })
            .map_err(ErrorExt::order_not_placed)?;
        let accepted = self.mutate::<Accepted>(request).await?;
        accepted
            .value
            .order_ref(&order.account, order.routing, accepted.sent_at)
    }

    /// Cancels the whole remaining quantity of an order.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::OrderRejected`]: the broker rejected the cancel. This happens when there is
    ///   no remaining quantity (fully filled, already cancelled, or amended and so renumbered).
    /// - [`ErrorKind::OrderOutcomeUnknown`]: the cancel was sent, but whether it was accepted is
    ///   unknown. If it was, [`Kis::orders`] has a cancel row whose
    ///   [`original`](OrderRecord::original) is this order's number.
    /// - Otherwise the same as [`Kis::place`].
    pub async fn cancel(&self, order: &OrderRef) -> Result<()> {
        let request = revise_request(Site::of::<M::Environment>(), order, Revision::Cancel)
            .map_err(ErrorExt::order_not_placed)?;
        // Nothing can be done with the number a cancel receives. Knowing that it was accepted
        // is enough (KIS-ORDER-41, 43).
        self.mutate::<Ignored>(request).await?;
        Ok(())
    }
}

/// Checks that the price is greater than 0 (KIS-ORDER-3, 30).
fn positive(price: Price) -> Result<()> {
    if price.as_decimal().is_zero() {
        return Err(Error::new(
            ErrorKind::InvalidRequest,
            "the price of a limit order must be greater than 0",
        ));
    }
    Ok(())
}

fn is_number(text: &str) -> bool {
    (1..=20).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

const fn place_tr_id(site: Site, side: Side) -> &'static str {
    match (site, side) {
        (Site::Paper, Side::Buy) => "VTTC0012U",
        (Site::Paper, Side::Sell) => "VTTC0011U",
        (Site::Live, Side::Buy) => "TTTC0012U",
        (Site::Live, Side::Sell) => "TTTC0011U",
    }
}

const fn revise_tr_id(site: Site) -> &'static str {
    match site {
        Site::Paper => "VTTC0013U",
        Site::Live => "TTTC0013U",
    }
}

/// Converts a routing into the venue code of Korea Investment & Securities (KIS).
fn venue_code(routing: Routing) -> Result<&'static str> {
    match routing {
        Routing::Venue(Venue::Krx) => Ok(KRX),
        Routing::Venue(Venue::Nxt) => Ok(NXT),
        Routing::Smart => Ok(SOR),
        // Venues and routings can grow. An unknown value is not sent.
        _ => Err(Error::new(
            ErrorKind::Unsupported,
            "this version of hoga-kis does not know this routing",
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

/// The body of an order request (KIS-ORDER-12). Every value is sent as a string.
#[derive(Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
struct PlaceBody<'a> {
    cano: &'a str,
    acnt_prdt_cd: &'a str,
    pdno: &'a str,
    ord_dvsn: &'static str,
    ord_qty: String,
    ord_unpr: String,
    excg_id_dvsn_cd: &'static str,
    sll_type: &'static str,
    cndt_pric: &'static str,
}

fn place_request(site: Site, account: &AccountId, order: &Order) -> Result<Request<Mutation>> {
    let (cano, acnt_prdt_cd) = split(account)?;
    match order.symbol.market() {
        Market::Kr => {}
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "orders can be placed only for symbols on the Korean market",
            ));
        }
    }
    let (ord_dvsn, ord_unpr) = match order.order_type {
        OrderType::Limit(price) => (LIMIT, plain(price.as_decimal())),
        OrderType::Market => (MARKET, ZERO.to_owned()),
    };
    let body = PlaceBody {
        cano,
        acnt_prdt_cd,
        pdno: order.symbol.code(),
        ord_dvsn,
        ord_qty: plain(order.quantity.as_decimal()),
        ord_unpr,
        excg_id_dvsn_cd: venue_code(order.routing)?,
        sll_type: "",
        cndt_pric: "",
    };
    Request::post(PLACE_PATH, place_tr_id(site, order.side), &body)
}

/// Writes a number without trailing zeros after the decimal point (KIS-ORDER-24).
///
/// A value keeps the scale it was written with, so a price read from the balance query as
/// `178500.0000` would otherwise be sent with the four zeros.
pub(crate) fn plain(value: Decimal) -> String {
    value.normalize().to_string()
}

const LIMIT: &str = "00";
const MARKET: &str = "01";
const ZERO: &str = "0";

/// What to do to an accepted order.
#[derive(Clone, Copy)]
enum Revision {
    /// Change the price of the whole remaining quantity.
    Amend(Price),
    /// Cancel the whole remaining quantity.
    Cancel,
}

/// The body of an amend or cancel request (KIS-ORDER-31).
#[derive(Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
struct ReviseBody<'a> {
    cano: &'a str,
    acnt_prdt_cd: &'a str,
    krx_fwdg_ord_orgno: &'a str,
    orgn_odno: &'a str,
    ord_dvsn: &'static str,
    rvse_cncl_dvsn_cd: &'static str,
    ord_qty: &'static str,
    ord_unpr: String,
    qty_all_ord_yn: &'static str,
    excg_id_dvsn_cd: &'static str,
}

fn revise_request(site: Site, order: &OrderRef, revision: Revision) -> Result<Request<Mutation>> {
    let (cano, acnt_prdt_cd) = split(&order.account)?;
    let (rvse_cncl_dvsn_cd, ord_unpr) = match revision {
        Revision::Amend(price) => ("01", plain(price.as_decimal())),
        Revision::Cancel => ("02", ZERO.to_owned()),
    };
    let body = ReviseBody {
        cano,
        acnt_prdt_cd,
        krx_fwdg_ord_orgno: &order.branch,
        orgn_odno: &order.number,
        ord_dvsn: LIMIT,
        rvse_cncl_dvsn_cd,
        // A quantity of 0 with `Y` means the whole remaining quantity.
        ord_qty: ZERO,
        ord_unpr,
        qty_all_ord_yn: "Y",
        excg_id_dvsn_cd: venue_code(order.routing)?,
    };
    Request::post(REVISE_PATH, revise_tr_id(site), &body)
}

/// The response to an accepted request. Deserializing does not fail even when the shape is
/// wrong; a missing number is reported when it is read.
#[derive(Deserialize)]
struct Accepted {
    output: Option<serde_json::Value>,
}

impl Accepted {
    /// The reference to the accepted order (KIS-ORDER-14, 15).
    fn order_ref(
        &self,
        account: &AccountId,
        routing: Routing,
        sent_at: Option<Timestamp>,
    ) -> Result<OrderRef> {
        let number = |name: &str| {
            self.output
                .as_ref()
                .and_then(|output| output.get(name))
                .and_then(serde_json::Value::as_str)
                .filter(|text| is_number(text))
        };
        match (number("KRX_FWDG_ORD_ORGNO"), number("ODNO")) {
            (Some(branch), Some(number)) => Ok(OrderRef {
                account: account.clone(),
                branch: branch.into(),
                number: number.into(),
                routing,
            }),
            // The order was accepted. Do not mark it as not placed (ADR-0007).
            _ => {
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
