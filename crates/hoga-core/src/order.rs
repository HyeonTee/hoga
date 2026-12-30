//! Orders in the same shape whatever the broker: the order to send, the reference to an
//! accepted order, a row of the order history and a realtime order update (the `core-order`
//! spec).
//!
//! A broker crate builds the values it returns with `new`, which takes what every broker
//! supplies, and adds what only some brokers supply with the `with_*` methods. A field that is
//! `None` means the broker does not give that value, not that the value is zero.

use jiff::Timestamp;
use serde::Serialize;

use crate::{
    AccountId, Amount, Error, ErrorKind, Price, Quantity, Result, Routing, Side, Symbol, Venue,
};

#[cfg(test)]
mod tests;

/// The type of an order.
///
/// A limit order always has a price and a market order cannot have one (CORE-ORDER-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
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
/// use hoga_core::{Order, OrderType, Price, Quantity, Routing, Side, Symbol, Venue};
///
/// # fn main() -> hoga_core::Result<()> {
/// let samsung = Symbol::kr("005930")?;
/// let order = Order::buy(samsung, Quantity::from(10_u32)).limit(Price::from(70_000_u32))?;
///
/// assert_eq!(order.side(), Side::Buy);
/// assert_eq!(order.order_type(), OrderType::Limit(Price::from(70_000_u32)));
/// // Unless a routing is chosen, the order goes by the broker's default routing.
/// assert_eq!(order.routing(), None);
///
/// let on_nxt = order.clone().on(Venue::Nxt);
/// assert_eq!(on_nxt.routing(), Some(Routing::Venue(Venue::Nxt)));
///
/// let anywhere = Order::sell(samsung, Quantity::from(10_u32)).market()?.smart();
/// assert_eq!(anywhere.routing(), Some(Routing::Smart));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    symbol: Symbol,
    side: Side,
    quantity: Quantity,
    order_type: OrderType,
    routing: Option<Routing>,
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

    /// Sends the order to a specific venue. An order that names no routing goes by the
    /// broker's default routing (ADR-0022): KRX at KIS and Kiwoom, consolidated routing at
    /// Toss Securities.
    #[must_use]
    pub const fn on(mut self, venue: Venue) -> Self {
        self.routing = Some(Routing::Venue(venue));
        self
    }

    /// Leaves the order to the broker's smart order routing (SOR). The broker decides which venue
    /// it fills on.
    #[must_use]
    pub const fn smart(mut self) -> Self {
        self.routing = Some(Routing::Smart);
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

    /// Where the order is sent. `None` means the broker's default routing
    /// ([`TradingSupport::default_routing`](crate::TradingSupport::default_routing)).
    #[must_use]
    pub const fn routing(&self) -> Option<Routing> {
        self.routing
    }
}

/// An order whose type has not been chosen yet.
///
/// This is not an order. Code that sends it without choosing an order type does not compile
/// (CORE-ORDER-1).
///
/// ```compile_fail
/// use hoga_core::{Order, Quantity, Symbol};
///
/// fn send(order: &Order) {}
///
/// fn example(symbol: Symbol) {
///     let unfinished = Order::buy(symbol, Quantity::from(1_u32));
///     send(&unfinished);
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
            routing: None,
        })
    }
}

/// A reference to an accepted order.
///
/// It holds what an amend or a cancel needs to name the order: the symbol, the order number
/// and the routing, and the branch number where the broker has one. The order number is
/// whatever the broker issues: digits at some brokers, an opaque token at others. Placing and amending
/// return it, and each row of the order history contains it. To use it after the program
/// restarts, store the parts and rebuild it with [`OrderRef::new`].
///
/// It does not say which account or which broker the order belongs to. Amend or cancel it
/// through the client or account handle it was placed from.
///
/// ```
/// use hoga_core::{OrderRef, Routing, Symbol};
///
/// # fn main() -> hoga_core::Result<()> {
/// let samsung = Symbol::kr("005930")?;
/// let order = OrderRef::new(samsung, "0000012345", Routing::default())?.with_branch("00950")?;
///
/// assert_eq!(order.number(), "0000012345");
/// assert_eq!(order.branch(), Some("00950"));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct OrderRef {
    symbol: Symbol,
    number: Box<str>,
    routing: Routing,
    branch: Option<Box<str>>,
}

impl OrderRef {
    /// Rebuilds a reference from its stored parts.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidRequest`] if the number is empty, is longer than 256 bytes, or has
    /// a character that is not a visible ASCII character. The message does not include the
    /// value received.
    pub fn new(symbol: Symbol, number: &str, routing: Routing) -> Result<Self> {
        if !is_order_number(number) {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "the order number must be 1 to 256 visible ASCII characters",
            ));
        }
        Ok(Self {
            symbol,
            number: number.into(),
            routing,
            branch: None,
        })
    }

    /// Sets the branch number, for a broker that identifies an order by branch and number.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidRequest`] if the branch number is not 1 to 20 digits. The message
    /// does not include the value received.
    pub fn with_branch(mut self, branch: &str) -> Result<Self> {
        if !is_number(branch) {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "the branch number must be 1 to 20 digits",
            ));
        }
        self.branch = Some(branch.into());
        Ok(self)
    }

    /// The symbol of the order.
    #[must_use]
    pub const fn symbol(&self) -> Symbol {
        self.symbol
    }

    /// The order number, exactly as the broker wrote it.
    #[must_use]
    pub fn number(&self) -> &str {
        &self.number
    }

    /// Where the order was sent.
    #[must_use]
    pub const fn routing(&self) -> Routing {
        self.routing
    }

    /// The branch number, exactly as the broker wrote it. `None` when the broker does not
    /// identify orders by branch.
    #[must_use]
    pub fn branch(&self) -> Option<&str> {
        self.branch.as_deref()
    }
}

/// What brokers issue as an order number: digits at KIS and Kiwoom, an opaque token at Toss
/// Securities. Each broker crate checks its own form before it sends a reference.
fn is_order_number(text: &str) -> bool {
    (1..=256).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_graphic())
}

fn is_number(text: &str) -> bool {
    (1..=20).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Checks that the price is greater than 0.
fn positive(price: Price) -> Result<()> {
    if price.as_decimal().is_zero() {
        return Err(Error::new(
            ErrorKind::InvalidRequest,
            "the price of a limit order must be greater than 0",
        ));
    }
    Ok(())
}

/// What one row of the order history, or one order update, is about.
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
/// number of the order it targeted. How the row of the order that was amended or cancelled
/// changes depends on the broker; the broker crate's documentation of the query says how.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct OrderRecord {
    /// The reference to this order. If there is a remaining quantity, it can be passed as is
    /// to an amend or a cancel.
    pub order: OrderRef,
    /// Whether this is a new order, an amend or a cancel.
    pub kind: OrderKind,
    /// The number of the order that the amend or cancel targeted. `None` for a new order.
    pub original: Option<String>,
    /// When the order was placed.
    pub ordered_at: Timestamp,
    /// The symbol.
    pub symbol: Symbol,
    /// The symbol's name. `None` when the broker's order history does not carry it.
    pub name: Option<String>,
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
    /// The remaining (unfilled) quantity.
    pub remaining_quantity: Quantity,
    /// The filled amount. `None` when the broker's order history does not carry it.
    pub filled_amount: Option<Amount>,
    /// The quantity whose cancellation is confirmed. `None` when the broker's order history
    /// does not carry it.
    pub canceled_quantity: Option<Quantity>,
    /// The rejected quantity. `None` when the broker's order history does not carry it.
    pub rejected_quantity: Option<Quantity>,
}

impl OrderRecord {
    /// Creates a record from what every broker supplies. The arguments are in the order of the
    /// fields.
    #[expect(
        clippy::too_many_arguments,
        reason = "one argument per required field; a broker crate calls this in one place"
    )]
    #[must_use]
    pub const fn new(
        order: OrderRef,
        kind: OrderKind,
        original: Option<String>,
        ordered_at: Timestamp,
        symbol: Symbol,
        side: Side,
        quantity: Quantity,
        price: Option<Price>,
        filled_quantity: Quantity,
        average_fill_price: Option<Price>,
        remaining_quantity: Quantity,
    ) -> Self {
        Self {
            order,
            kind,
            original,
            ordered_at,
            symbol,
            name: None,
            side,
            quantity,
            price,
            filled_quantity,
            average_fill_price,
            remaining_quantity,
            filled_amount: None,
            canceled_quantity: None,
            rejected_quantity: None,
        }
    }

    /// Sets the symbol's name.
    #[must_use]
    pub fn with_name(mut self, name: String) -> Self {
        self.name = Some(name);
        self
    }

    /// Sets the filled amount.
    #[must_use]
    pub const fn with_filled_amount(mut self, filled_amount: Amount) -> Self {
        self.filled_amount = Some(filled_amount);
        self
    }

    /// Sets the quantity whose cancellation is confirmed.
    #[must_use]
    pub const fn with_canceled_quantity(mut self, canceled_quantity: Quantity) -> Self {
        self.canceled_quantity = Some(canceled_quantity);
        self
    }

    /// Sets the rejected quantity.
    #[must_use]
    pub const fn with_rejected_quantity(mut self, rejected_quantity: Quantity) -> Self {
        self.rejected_quantity = Some(rejected_quantity);
        self
    }
}

/// A realtime notice about one of the account's own orders.
///
/// The values are what the broker sent, except `time`, whose date hoga adds when the broker
/// sends the time of day only.
///
/// It can hold the account number, so it cannot be serialized (ADR-0011):
///
/// ```compile_fail
/// fn serializable<T: serde::Serialize>() {}
///
/// // CORE-ORDER-15
/// serializable::<hoga_core::OrderUpdate>();
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrderUpdate {
    /// The order number, padded with leading zeros as the broker wrote it. An amend and a
    /// cancel have a number of their own.
    pub order_number: String,
    /// The number of the order that an amend or a cancel targets.
    pub original: Option<String>,
    /// Whether this is about a new order, an amend or a cancel.
    pub kind: OrderKind,
    /// The symbol.
    pub symbol: Symbol,
    /// Buy or sell.
    pub side: Side,
    /// The quantity of the order.
    pub order_quantity: Quantity,
    /// The time the broker gives. What moment it is (the event, or the order itself) depends
    /// on the broker. `None` when the broker's update carries no time.
    pub time: Option<Timestamp>,
    /// What happened.
    pub event: OrderEvent,
    /// The account the order belongs to. Only its last four digits are printed. `None` when
    /// the broker's update does not carry it.
    pub account: Option<AccountId>,
    /// The branch number, which together with the order number identifies the order at a
    /// broker that uses one (see [`OrderRef::branch`]). `None` when the broker's update does
    /// not carry it.
    pub branch: Option<String>,
    /// The quantity still unfilled. 0 means nothing is left of the order: it was filled, or
    /// an amend or a cancel took what remained. `None` when the broker's update does not
    /// carry it.
    pub open_quantity: Option<Quantity>,
    /// The quantity filled so far, over the whole order. `None` when the broker's update does
    /// not carry it.
    pub filled_quantity: Option<Quantity>,
}

impl OrderUpdate {
    /// Creates an update from what every broker supplies. The arguments are in the order of
    /// the fields.
    #[must_use]
    pub const fn new(
        order_number: String,
        original: Option<String>,
        kind: OrderKind,
        symbol: Symbol,
        side: Side,
        order_quantity: Quantity,
        event: OrderEvent,
    ) -> Self {
        Self {
            order_number,
            original,
            kind,
            symbol,
            side,
            order_quantity,
            time: None,
            event,
            account: None,
            branch: None,
            open_quantity: None,
            filled_quantity: None,
        }
    }

    /// Sets the time the broker gives.
    #[must_use]
    pub const fn with_time(mut self, time: Timestamp) -> Self {
        self.time = Some(time);
        self
    }

    /// Sets the account the order belongs to.
    #[must_use]
    pub fn with_account(mut self, account: AccountId) -> Self {
        self.account = Some(account);
        self
    }

    /// Sets the branch number.
    #[must_use]
    pub fn with_branch(mut self, branch: String) -> Self {
        self.branch = Some(branch);
        self
    }

    /// Sets the quantity still unfilled.
    #[must_use]
    pub const fn with_open_quantity(mut self, open_quantity: Quantity) -> Self {
        self.open_quantity = Some(open_quantity);
        self
    }

    /// Sets the quantity filled so far.
    #[must_use]
    pub const fn with_filled_quantity(mut self, filled_quantity: Quantity) -> Self {
        self.filled_quantity = Some(filled_quantity);
        self
    }
}

/// What an [`OrderUpdate`] reports.
///
/// Not every broker sends every event. The broker crate's documentation of the subscription
/// says which ones it sends and in what order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum OrderEvent {
    /// The order, amend or cancel was accepted. This is not a fill, and where the broker also
    /// sends [`Confirmed`](Self::Confirmed), an amend or a cancel has not taken effect yet.
    Accepted {
        /// The quantity of the order.
        quantity: Quantity,
        /// The price of a limit order or of an amend. `None` for a market order and for a
        /// cancel.
        price: Option<Price>,
    },
    /// The amend or cancel took effect.
    Confirmed {
        /// The quantity of the amend or cancel.
        quantity: Quantity,
        /// The new price of an amend. `None` for a cancel.
        price: Option<Price>,
    },
    /// Part or all of the order was filled. One order can be filled in several steps, each
    /// with an update of its own.
    Filled {
        /// The quantity of this fill, not the total so far.
        quantity: Quantity,
        /// The price of this fill.
        price: Price,
    },
    /// The order, amend or cancel was rejected.
    Rejected,
}
