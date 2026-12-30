# Common order types

- Status: Implemented
- Related ADRs: ADR-0002, ADR-0004, ADR-0005, ADR-0007, ADR-0011, ADR-0015, ADR-0022
- Related specs: [core-types](core-types.md), [core-market](core-market.md), [core-portfolio](core-portfolio.md)

## Scope

Covers the order types that have the same shape whatever the broker: the order to send (`Order`, `OrderBuilder`, `OrderType`), the reference to an accepted order (`OrderRef`), a row of the order history (`OrderRecord`, `OrderKind`) and a realtime order update (`OrderUpdate`, `OrderEvent`). They are defined in `hoga-core`, and every broker crate re-exports them.

How each broker sends an order and fills the values it returns is covered by that broker's order and realtime specs. `Side` is covered by [core-market](core-market.md) and `Routing` by [core-types](core-types.md).

The types follow the rules for a common type in [core-market](core-market.md). `Order` and `OrderRef` are the exception to "`new` plus `with_*`" in one way: they validate, so their fields are private and read through accessors.

## Public API

```rust
#[non_exhaustive]
#[derive(Clone, Copy, Hash, Serialize)]
pub enum OrderType { Limit(Price), Market }

pub struct Order { /* symbol, side, quantity, order type, routing */ }

impl Order {
    pub const fn buy(symbol: Symbol, quantity: Quantity) -> OrderBuilder;
    pub const fn sell(symbol: Symbol, quantity: Quantity) -> OrderBuilder;
    pub const fn on(self, venue: Venue) -> Self;
    pub const fn smart(self) -> Self;
    pub const fn symbol(&self) -> Symbol;
    pub const fn side(&self) -> Side;
    pub const fn quantity(&self) -> Quantity;
    pub const fn order_type(&self) -> OrderType;
    pub const fn routing(&self) -> Option<Routing>;   // None: the broker's default routing
}

#[must_use]
pub struct OrderBuilder { /* symbol, side, quantity */ }

impl OrderBuilder {
    pub fn limit(self, price: Price) -> Result<Order>;
    pub fn market(self) -> Result<Order>;
}

#[derive(Clone, PartialEq, Eq, Hash, Serialize)]
pub struct OrderRef { /* symbol, number, routing, branch */ }

impl OrderRef {
    pub fn new(symbol: Symbol, number: &str, routing: Routing) -> Result<Self>;
    pub fn with_branch(self, branch: &str) -> Result<Self>;
    pub const fn symbol(&self) -> Symbol;
    pub fn number(&self) -> &str;
    pub const fn routing(&self) -> Routing;
    pub fn branch(&self) -> Option<&str>;
}

#[non_exhaustive]
#[derive(Clone, Copy, Hash, Serialize)]
pub enum OrderKind { New, Amend, Cancel }

#[non_exhaustive]
#[derive(Serialize)]
pub struct OrderRecord {
    pub order: OrderRef,
    pub kind: OrderKind,
    pub original: Option<String>,          // number of the order that was amended or cancelled
    pub ordered_at: Timestamp,
    pub symbol: Symbol,
    pub name: Option<String>,
    pub side: Side,
    pub quantity: Quantity,
    pub price: Option<Price>,              // none for a market order and for a cancel
    pub filled_quantity: Quantity,
    pub average_fill_price: Option<Price>, // none if there is no fill
    pub remaining_quantity: Quantity,
    pub filled_amount: Option<Amount>,
    pub canceled_quantity: Option<Quantity>,
    pub rejected_quantity: Option<Quantity>,
}

impl OrderRecord {
    pub const fn new(order, kind, original, ordered_at, symbol, side, quantity, price,
                     filled_quantity, average_fill_price, remaining_quantity) -> Self;
    pub fn with_name(self, name: String) -> Self;
    pub const fn with_filled_amount(self, filled_amount: Amount) -> Self;
    pub const fn with_canceled_quantity(self, canceled_quantity: Quantity) -> Self;
    pub const fn with_rejected_quantity(self, rejected_quantity: Quantity) -> Self;
}

#[non_exhaustive]                          // not Serialize: it can hold the account number
pub struct OrderUpdate {
    pub order_number: String,
    pub original: Option<String>,
    pub kind: OrderKind,
    pub symbol: Symbol,
    pub side: Side,
    pub order_quantity: Quantity,
    pub time: Option<Timestamp>,
    pub event: OrderEvent,
    pub account: Option<AccountId>,
    pub branch: Option<String>,
    pub open_quantity: Option<Quantity>,
    pub filled_quantity: Option<Quantity>,   // filled so far, over the whole order
}

impl OrderUpdate {
    pub const fn new(order_number, original, kind, symbol, side, order_quantity, event) -> Self;
    pub const fn with_time(self, time: Timestamp) -> Self;
    pub fn with_account(self, account: AccountId) -> Self;
    pub fn with_branch(self, branch: String) -> Self;
    pub const fn with_open_quantity(self, open_quantity: Quantity) -> Self;
    pub const fn with_filled_quantity(self, filled_quantity: Quantity) -> Self;
}

#[non_exhaustive]
#[derive(Serialize)]
pub enum OrderEvent {
    Accepted { quantity: Quantity, price: Option<Price> },
    Confirmed { quantity: Quantity, price: Option<Price> },
    Filled { quantity: Quantity, price: Price },
    Rejected,
}
```

`original`, `price` and `average_fill_price` are an `Option` because the value can be absent for the order itself (a new order targets no other order; a market order has no price), not because a broker lacks the field. Every broker supplies them, so they are arguments of `new`.

## Requirements

### Orders to send

- **CORE-ORDER-1**: An order is built only by starting with `Order::buy` or `Order::sell` and finishing with `limit` or `market`. `OrderBuilder` is not an order, so code that passes one where an `Order` is wanted does not compile. A limit order always has a price and a market order cannot have one (`OrderType`).
- **CORE-ORDER-2**: The quantity must be a whole number of at least 1. If it is 0 or has a fractional part, `limit` and `market` return an `InvalidRequest` error.
- **CORE-ORDER-3**: The price of a limit order must be greater than 0. Otherwise `limit` returns an `InvalidRequest` error. Tick size and the upper and lower price limits are not checked; they are left to the broker.
- **CORE-ORDER-4**: An order names no routing unless `on` or `smart` sets one: `Order::routing` returns `None` until then. An order that names none goes by the broker's default routing (ADR-0022).
- **CORE-ORDER-5**: `Order`, `OrderType` and `OrderKind` are `Clone`, `Debug`, `PartialEq` and `Eq`. `OrderType` and `OrderKind` are `#[non_exhaustive]` and serialize by the snake_case name of the variant (`{"limit": "70000"}`, `"market"`, `"amend"`). The values of an `Order` are read through accessors, so an order that has not passed validation does not exist.

### Order references

- **CORE-ORDER-6**: `OrderRef` holds what names an accepted order: the symbol, the order number and the routing, and a branch number where the broker identifies an order by branch and number. The branch is absent after `new` and set by `with_branch`. A reference holds no account number.
- **CORE-ORDER-7**: The order number must be 1 to 256 visible ASCII characters (`!` to `~`), which covers the digits KIS and Kiwoom issue and the opaque token of Toss Securities (ADR-0022). The branch number must be 1 to 20 ASCII digits. Otherwise `new` or `with_branch` returns an `InvalidRequest` error whose message does not contain the value received. A broker crate checks that a number has its own form before it sends a reference.
- **CORE-ORDER-8**: The numbers are stored exactly as given, leading zeros included. `OrderRef` is `Clone`, `Eq` and `Hash`, and two are equal when all four values are equal.
- **CORE-ORDER-9**: An `OrderRef` serializes as a map of `symbol`, `number`, `routing` and `branch`, with `null` for an absent branch (CORE-TYPE-8, 53).

### Order history

- **CORE-ORDER-10**: `OrderRecord::new` puts each argument in the field of the same position, and a record serializes as a map of its field names in declaration order. The time serializes as RFC 3339 text in UTC (ADR-0015).
- **CORE-ORDER-11**: `name`, `filled_amount`, `canceled_quantity` and `rejected_quantity` are `None` after `new` and are set by the `with_*` method of the same name.

### Order updates

- **CORE-ORDER-12**: `OrderUpdate::new` puts each argument in the field of the same position. `OrderUpdate` is `Clone`, `Debug`, `PartialEq` and `Eq`.
- **CORE-ORDER-13**: `time`, `account`, `branch`, `open_quantity` and `filled_quantity` are `None` after `new` and are set by the `with_*` method of the same name. The `Debug` output shows only the last four digits of the account (CORE-TYPE-42).
- **CORE-ORDER-14**: `OrderEvent` serializes a variant with data as a map with one key, the snake_case name of the variant, and `Rejected` as that name alone.
- **CORE-ORDER-15**: `OrderUpdate` does not implement `Serialize`, because it can hold an account number (ADR-0011). Code that serializes one does not compile.

## Edge cases

- **An order type this version does not know**: `OrderType` can gain a variant. A broker crate that meets one it does not know returns an `Unsupported` error without sending a request.
- **A reference without a branch at a broker that needs one**: the broker crate returns an `InvalidRequest` error without sending a request ([kis-order](kis-order.md), KIS-ORDER-25).
- **A reference used at another account or broker**: a reference does not say where it came from. The broker rejects a number it does not know.
- **Events a broker does not send**: KIS sends no `Confirmed`. Kiwoom sends `Accepted` and `Confirmed` again for an order that an amend or a cancel has taken ([kiwoom-realtime](kiwoom-realtime.md), KIWOOM-RT-69).

## Verification

Each requirement is checked by a test named `core_order_N_…` in `crates/hoga-core/src/order/tests.rs`. What must not compile (CORE-ORDER-1, 15) is checked with `compile_fail` examples in the public documentation.
