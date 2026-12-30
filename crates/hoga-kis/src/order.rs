//! Placing, amending and cancelling orders (`docs/spec/kis-order.md`).

use hoga_core::broker::ErrorExt;
use hoga_core::jiff::Timestamp;
use hoga_core::rust_decimal::Decimal;
use hoga_core::{
    Error, ErrorKind, Market, Order, OrderRef, OrderType, OrdersAllowed, Price, Result, Routing,
    Side, Symbol, Venue,
};
use serde::{Deserialize, Serialize};

use crate::account::KisAccount;
use crate::environment::Site;
use crate::http::{Mutation, Request};

mod history;

const PLACE_PATH: &str = "/uapi/domestic-stock/v1/trading/order-cash";
const REVISE_PATH: &str = "/uapi/domestic-stock/v1/trading/order-rvsecncl";

impl<M: OrdersAllowed> KisAccount<M> {
    /// Places an order from the account.
    ///
    /// Success means the order was accepted, not filled. That holds for market orders too. Check
    /// fills with [`KisAccount::orders`].
    ///
    /// The order is sent once and is never resent, whatever happens. On an error, ask
    /// [`Error::order_definitely_not_placed`] whether it is certain that the order was not
    /// accepted. If it returns false, the order may have been accepted, so check with
    /// [`KisAccount::find_orders`] before placing it again.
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
    /// let account = kis.account(AccountId::new("12345678-01")?)?;
    /// let samsung = Symbol::kr("005930")?;
    ///
    /// let order = Order::buy(samsung, Quantity::from(1_u32)).limit(Price::from(70_000_u32))?;
    /// match account.place(&order).await {
    ///     Ok(placed) => println!("accepted: {}", placed.number()),
    ///     Err(error) if error.order_definitely_not_placed() => println!("not accepted: {error}"),
    ///     Err(error) => {
    ///         // The order may have been accepted. Look for it in the order history before
    ///         // placing it again.
    ///         let since = error.order_sent_at().unwrap_or_else(hoga_kis::jiff::Timestamp::now);
    ///         let candidates = account.find_orders(&order, since).await?;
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
    /// use hoga_kis::{KisAccount, LiveReadOnly, Order};
    ///
    /// async fn example(account: &KisAccount<LiveReadOnly>, order: &Order) {
    ///     let _ = account.place(order).await;
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market, or the routing is
    ///   outside [`trading_support`](Self::trading_support) (an order for NXT on paper trading).
    ///   No request is sent.
    /// - [`ErrorKind::OrderRejected`]: the broker rejected the order. The reason is in
    ///   [`Error::broker`].
    /// - [`ErrorKind::OrderOutcomeUnknown`]: the order was sent, but whether it was accepted is
    ///   unknown.
    /// - Any other reason the request failed. Rate limit and authentication failures are not
    ///   resent either.
    pub async fn place(&self, order: &Order) -> Result<OrderRef> {
        let routing = order.routing().unwrap_or(DEFAULT_ROUTING);
        if !self.trading_support().routing(routing) {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "KIS does not take orders with this routing in this mode; see `trading_support`",
            )
            .order_not_placed());
        }
        let request = place_request(Site::of::<M::Environment>(), self.parts(), order, routing)
            .map_err(ErrorExt::order_not_placed)?;
        let accepted = self.client().mutate::<Accepted>(request).await?;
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
    /// use hoga_kis::{KisAccount, OrderRef, Paper, Price};
    ///
    /// # async fn example(account: &KisAccount<Paper>, placed: OrderRef) -> hoga_kis::Result<()> {
    /// let amended = account.amend(&placed, Price::from(70_100_u32)).await?;
    /// account.cancel(&amended).await?;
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
    ///   unknown. If it was, [`KisAccount::orders`] has an amend row whose
    ///   [`original`](crate::OrderRecord::original) is this order's number.
    /// - Otherwise the same as [`KisAccount::place`].
    pub async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef> {
        let request = positive(price)
            .and_then(|()| {
                let site = Site::of::<M::Environment>();
                revise_request(site, self.parts(), order, Revision::Amend(price))
            })
            .map_err(ErrorExt::order_not_placed)?;
        let accepted = self.client().mutate::<Accepted>(request).await?;
        accepted
            .value
            .order_ref(order.symbol(), order.routing(), accepted.sent_at)
    }

    /// Cancels the whole remaining quantity of an order.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::OrderRejected`]: the broker rejected the cancel. This happens when there is
    ///   no remaining quantity (fully filled, already cancelled, or amended and so renumbered).
    /// - [`ErrorKind::OrderOutcomeUnknown`]: the cancel was sent, but whether it was accepted is
    ///   unknown. If it was, [`KisAccount::orders`] has a cancel row whose
    ///   [`original`](crate::OrderRecord::original) is this order's number.
    /// - Otherwise the same as [`KisAccount::place`].
    pub async fn cancel(&self, order: &OrderRef) -> Result<()> {
        let request = revise_request(
            Site::of::<M::Environment>(),
            self.parts(),
            order,
            Revision::Cancel,
        )
        .map_err(ErrorExt::order_not_placed)?;
        // Nothing can be done with the number a cancel receives. Knowing that it was accepted
        // is enough (KIS-ORDER-41, 43).
        self.client().mutate::<Ignored>(request).await?;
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
/// Where an order goes when it names no routing: KRX, the default routing of this broker
/// (ADR-0022).
const DEFAULT_ROUTING: Routing = Routing::Venue(Venue::Krx);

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

fn place_request(
    site: Site,
    (cano, acnt_prdt_cd): (&str, &str),
    order: &Order,
    routing: Routing,
) -> Result<Request<Mutation>> {
    let symbol = order.symbol();
    match symbol.market() {
        Market::Kr => {}
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "orders can be placed only for symbols on the Korean market",
            ));
        }
    }
    let (ord_dvsn, ord_unpr) = match order.order_type() {
        OrderType::Limit(price) => (LIMIT, plain(price.as_decimal())),
        OrderType::Market => (MARKET, ZERO.to_owned()),
        // Order types can grow. An unknown one is not sent.
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "this version of hoga-kis does not know this order type",
            ));
        }
    };
    let body = PlaceBody {
        cano,
        acnt_prdt_cd,
        pdno: symbol.code(),
        ord_dvsn,
        ord_qty: plain(order.quantity().as_decimal()),
        ord_unpr,
        excg_id_dvsn_cd: venue_code(routing)?,
        sll_type: "",
        cndt_pric: "",
    };
    Request::post(PLACE_PATH, place_tr_id(site, order.side()), &body)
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

/// Whether the text is an order number as KIS issues it: 1 to 20 digits.
pub(crate) fn is_number(text: &str) -> bool {
    (1..=20).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn revise_request(
    site: Site,
    (cano, acnt_prdt_cd): (&str, &str),
    order: &OrderRef,
    revision: Revision,
) -> Result<Request<Mutation>> {
    // KIS identifies an order by branch and number. A reference from `place`, `amend` or
    // `orders` has the branch; one rebuilt without it cannot be sent (KIS-ORDER-25).
    let branch = order.branch().ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidRequest,
            "an order of KIS is amended or cancelled by its branch number and order number; \
             this reference has no branch number (set it with `OrderRef::with_branch`)",
        )
    })?;
    // `OrderRef` also holds the order IDs of other brokers; KIS issues digits (KIS-ORDER-21).
    if !is_number(order.number()) {
        return Err(Error::new(
            ErrorKind::InvalidRequest,
            "the order number of a KIS order must be 1 to 20 digits",
        ));
    }
    let (rvse_cncl_dvsn_cd, ord_unpr) = match revision {
        Revision::Amend(price) => ("01", plain(price.as_decimal())),
        Revision::Cancel => ("02", ZERO.to_owned()),
    };
    let body = ReviseBody {
        cano,
        acnt_prdt_cd,
        krx_fwdg_ord_orgno: branch,
        orgn_odno: order.number(),
        ord_dvsn: LIMIT,
        rvse_cncl_dvsn_cd,
        // A quantity of 0 with `Y` means the whole remaining quantity.
        ord_qty: ZERO,
        ord_unpr,
        qty_all_ord_yn: "Y",
        excg_id_dvsn_cd: venue_code(order.routing())?,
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
        symbol: Symbol,
        routing: Routing,
        sent_at: Option<Timestamp>,
    ) -> Result<OrderRef> {
        let number = |name: &str| {
            self.output
                .as_ref()
                .and_then(|output| output.get(name))
                .and_then(serde_json::Value::as_str)
        };
        // KIS issues numbers of 1 to 20 digits. `with_branch` checks the branch.
        let order = number("ODNO")
            .filter(|number| is_number(number))
            .zip(number("KRX_FWDG_ORD_ORGNO"))
            .and_then(|(number, branch)| {
                OrderRef::new(symbol, number, routing)
                    .and_then(|order| order.with_branch(branch))
                    .ok()
            });
        match order {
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
