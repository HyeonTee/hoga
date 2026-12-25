# Kiwoom orders: place, amend, cancel and today's orders

- Status: Draft
- Related ADRs: ADR-0002, ADR-0003, ADR-0004, ADR-0006, ADR-0007, ADR-0010, ADR-0011, ADR-0015
- Related specs: [core-types](core-types.md), [core-mode](core-mode.md), [kiwoom-http](kiwoom-http.md), [kiwoom-account](kiwoom-account.md), [kiwoom-buying-power](kiwoom-buying-power.md)
- Broker facts: "Venues and orders" in [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-ORDER-1~6, 10~19, 20~24, 30~34, 40~43, 50~59, 60~66 |
| Not implemented | Amending and cancelling part of the quantity, amending the quantity, order types other than limit and market (stop limit, conditional limit, best limit, IOC, FOK, mid-price, after-hours), credit orders, querying orders of past days, the fee and the tax of a fill |

The numbering follows [kis-order](kis-order.md): a requirement with the same number covers the same subject at both brokers.

## Scope

Covers:

- Cash buy and sell orders for domestic stocks at Kiwoom Securities (limit, market), from the account the key belongs to
- Amending an accepted order (the price of the whole remaining quantity) and cancelling it (the whole remaining quantity)
- Querying the orders placed today
- Reconciling an order with an unknown outcome against the order history to find candidates (ADR-0007)

Does not cover:

- Choosing an account. An app key of Kiwoom Securities belongs to one account ([kiwoom-account](kiwoom-account.md)), so no method here takes one.
- Amending or cancelling only part of the quantity, and the other order types Kiwoom Securities offers. None of them has been measured.
- Realtime order updates.

Following ADR-0002, the order types live in `hoga-kiwoom` for now. `Order`, `OrderBuilder`, `Side`, `OrderType` and `OrderKind` are the ones of `hoga-kis`. `OrderRef` and `OrderRecord` differ where the brokers differ: an order of Kiwoom Securities is referred to by its number and its symbol, without an account or a branch, and the order history has no filled amount and no cancelled or rejected quantity.

## Public API

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side { Buy, Sell }   // defined in hoga-core (core-market), re-exported

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OrderType { Limit(Price), Market }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order { /* symbol, side, quantity, order type, routing */ }

impl Order {
    pub fn buy(symbol: Symbol, quantity: Quantity) -> OrderBuilder;
    pub fn sell(symbol: Symbol, quantity: Quantity) -> OrderBuilder;
    pub fn on(self, venue: Venue) -> Self;
    pub fn smart(self) -> Self;
    pub fn symbol(&self) -> Symbol;
    pub fn side(&self) -> Side;
    pub fn quantity(&self) -> Quantity;
    pub fn order_type(&self) -> OrderType;
    pub fn routing(&self) -> Routing;
}

#[must_use]
pub struct OrderBuilder { /* symbol, side, quantity */ }

impl OrderBuilder {
    pub fn limit(self, price: Price) -> Result<Order>;
    pub fn market(self) -> Result<Order>;
}

/// A reference to an accepted order. Used to amend and cancel.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OrderRef { /* symbol, order number, routing */ }

impl OrderRef {
    pub fn new(symbol: Symbol, number: &str, routing: Routing) -> Result<Self>;
    pub fn symbol(&self) -> Symbol;
    pub fn number(&self) -> &str;
    pub fn routing(&self) -> Routing;
}

impl<M: OrdersAllowed> Kiwoom<M> {
    pub async fn place(&self, order: &Order) -> Result<OrderRef>;
    pub async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef>;
    pub async fn cancel(&self, order: &OrderRef) -> Result<()>;
}

impl<M: Mode> Kiwoom<M> {
    pub async fn orders(&self) -> Result<Vec<OrderRecord>>;
    pub async fn find_orders(&self, order: &Order, since: Timestamp) -> Result<Vec<OrderRecord>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OrderKind { New, Amend, Cancel }

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrderRecord {
    pub order: OrderRef,
    pub kind: OrderKind,
    pub original: Option<String>,          // number of the order that was amended or cancelled
    pub ordered_at: Timestamp,
    pub symbol: Symbol,
    pub name: String,
    pub side: Side,
    pub quantity: Quantity,
    pub price: Option<Price>,              // none for market orders and cancellations
    pub filled_quantity: Quantity,
    pub fill_price: Option<Price>,         // none if there is no fill
    pub remaining_quantity: Quantity,
}
```

## Requirements

### Order values

- **KIWOOM-ORDER-1**: An order is built only by starting with `Order::buy` or `Order::sell` and finishing with `limit` or `market`. `OrderBuilder` is not an order, so code that passes one to `place` without choosing an order type does not compile. A limit order always has a price and a market order cannot have one (`OrderType`).
- **KIWOOM-ORDER-2**: The quantity must be an integer of at least 1. If it is 0 or has a fractional part, `limit` and `market` return an `InvalidRequest` error.
- **KIWOOM-ORDER-3**: The price of a limit order must be greater than 0. Otherwise `limit` returns an `InvalidRequest` error. Tick size and the upper and lower price limits are not checked; the broker decides.
- **KIWOOM-ORDER-4**: The default routing of an order is KRX (ADR-0004). `on` and `smart` change it.
- **KIWOOM-ORDER-5**: `Order` is `Clone`, `Debug`, `PartialEq` and `Eq`. Its values are read through accessor methods. Fields cannot be changed directly, so an order that has not passed validation does not exist.
- **KIWOOM-ORDER-6**: `Side` has only `Buy` and `Sell` and will not grow. `OrderType` may grow (`#[non_exhaustive]`).

### Placing orders

- **KIWOOM-ORDER-10**: `place`, `amend` and `cancel` exist only on clients of a mode with order permission (`Paper`, `LiveTrading`). Code that calls them on `Kiwoom<LiveReadOnly>` does not compile (ADR-0006).
- **KIWOOM-ORDER-11**: The symbol must be on the Korean market, and the routing must be one this version knows. Otherwise an `Unsupported` error is returned without sending a request. This error reports that the order was not accepted (`order_definitely_not_placed`).
- **KIWOOM-ORDER-12**: The request is `POST /api/dostk/ordr`. The API ID is `kt10000` for a buy and `kt10001` for a sell, in every mode. The body is a JSON object and every value is a string.

  | Name | Value |
  |---|---|
  | `dmst_stex_tp` | `KRX` for KRX, `NXT` for NXT, `SOR` for smart order routing |
  | `stk_cd` | Symbol code |
  | `ord_qty` | Quantity |
  | `ord_uv` | Price of a limit order. Empty for market |
  | `trde_tp` | `0` for limit, `3` for market |
  | `cond_uv` | Empty |

- **KIWOOM-ORDER-24**: `ord_qty`, `ord_uv` and `mdfy_uv` are written in decimal notation without trailing zeros after the decimal point, and without the decimal point when nothing follows it. A value keeps the scale it was written with (CORE-TYPE-26). This applies to placing and to amending.
- **KIWOOM-ORDER-13**: Placing, amending and cancelling are mutations. They are sent once and are never resent under any circumstances (ADR-0007, TRANSPORT-HTTP-43~49). The retry policy does not apply.
- **KIWOOM-ORDER-14**: When the broker accepts the order, `ord_no` (the order number) is read from the response and an `OrderRef` is returned. The symbol and the routing are the ones that were sent. Accepted does not mean filled. A market order gets the same response, and fills are checked with `orders`.
- **KIWOOM-ORDER-15**: If the order number cannot be read from the acceptance response (missing, not a string, or not 1 to 20 digits), the result is an `OrderOutcomeUnknown` error, because the order was accepted but the number that refers to it is unknown (TRANSPORT-HTTP-47).
- **KIWOOM-ORDER-16**: If the broker rejects a mutation and its code is not in the common classification of kiwoom-http, the result is `OrderRejected`. The broker's code and message are carried in `Error::broker` as is. A rejected order was not accepted (`order_definitely_not_placed` is true). A code that is in the common classification (rate limit, authentication and so on) follows that classification, and in that case too the order was not accepted.
- **KIWOOM-ORDER-17**: hoga does not check in advance whether the symbol trades on that venue or whether the mode supports that venue (ADR-0004).
- **KIWOOM-ORDER-18**: The futures of the three methods are `Send`. If one is dropped before sending, the request does not go out. If it is dropped after sending has started, the response is still received and the result is logged (TRANSPORT-HTTP-48, 49).
- **KIWOOM-ORDER-19**: When a mutation that was dropped after being sent is accepted, its order number is written to `tracing` at the `warn` level (ADR-0007). hoga does not log the order number of a request that was not dropped. That is decided by whoever receives it.

### Order references

- **KIWOOM-ORDER-20**: `OrderRef` holds everything needed to amend and cancel: the symbol, the order number and the routing. So `amend` and `cancel` do not take a symbol or a venue separately, and a reference cannot be sent mixed with another order's values (ADR-0004).
- **KIWOOM-ORDER-21**: `OrderRef::new` restores a value from stored parts. The order number must be 1 to 20 ASCII digits and the symbol must be on the Korean market. Otherwise the result is an `InvalidRequest` error, and its message does not contain the values received.
- **KIWOOM-ORDER-22**: The number is stored exactly as the broker wrote it: 7 characters, left-padded with zeros. Two `OrderRef`s are equal when all three values are equal.
- **KIWOOM-ORDER-23**: `OrderRef` is `Clone`, `Debug`, `Eq` and `Hash`. It holds no account number, so its `Debug` output shows everything.

### Amending

- **KIWOOM-ORDER-30**: `amend` changes the price of the whole remaining quantity of an order. The price must be greater than 0; otherwise the result is an `InvalidRequest` error without sending a request.
- **KIWOOM-ORDER-31**: Amending is `POST /api/dostk/ordr` with the API ID `kt10002`, and cancelling is the same path with `kt10003`. The bodies are as follows.

  | Name | Amend | Cancel |
  |---|---|---|
  | `dmst_stex_tp` | Routing of the `OrderRef` | Same |
  | `orig_ord_no` | Order number | Same |
  | `stk_cd` | Symbol code | Same |
  | `mdfy_qty` | `0` (the whole remaining quantity) | Not sent |
  | `mdfy_uv` | New price | Not sent |
  | `mdfy_cond_uv` | Empty | Not sent |
  | `cncl_qty` | Not sent | `0` (the whole remaining quantity) |

- **KIWOOM-ORDER-32**: When an amendment is accepted, the broker issues a new order number (`ord_no`). `amend` returns a new `OrderRef` holding that number, with the symbol and the routing of the original order. Later amendments and cancellations use the new value. `base_orig_ord_no` of the response is not read.
- **KIWOOM-ORDER-33**: Amending or cancelling again with the `OrderRef` of an original order that has been amended is left to the broker. hoga does not remember which values are stale.
- **KIWOOM-ORDER-34**: Responses and errors are handled as for placing an order (KIWOOM-ORDER-13~16, 18, 19).

### Cancelling

- **KIWOOM-ORDER-40**: `cancel` cancels the whole remaining quantity of an order. The request body is as in the table of KIWOOM-ORDER-31.
- **KIWOOM-ORDER-41**: When the cancellation is accepted, the result is `Ok(())`. The broker issues a number for a cancellation too, but nothing can be done with that number, so it is not returned. The record of the cancellation can be seen in `orders`.
- **KIWOOM-ORDER-42**: Cancelling an order that is already fully filled or cancelled is left to the broker; its rejection becomes `OrderRejected`.
- **KIWOOM-ORDER-43**: Responses and errors are handled as for placing an order (KIWOOM-ORDER-13, 16, 18, 19). If the acceptance response cannot be read, the cancellation was still accepted, so the result is `Ok(())`, not `OrderOutcomeUnknown`.

### Today's orders

- **KIWOOM-ORDER-50**: `orders` exists on clients of every mode (ADR-0003). It returns all orders placed today in Korean time (KST, UTC+9), most recent first. Orders the broker refused are not among them: a refused order gets no number.
- **KIWOOM-ORDER-51**: The request is `POST /api/dostk/acnt` with the API ID `kt00007`. The body is as follows.

  | Name | Value | Meaning |
  |---|---|---|
  | `ord_dt` | Today (`YYYYMMDD`) | |
  | `qry_tp` | `2` | Reverse order |
  | `stk_bond_tp` | `1` | Stocks |
  | `sell_tp` | `0` | Both sells and buys |
  | `stk_cd`, `fr_ord_no` | Empty | Every symbol, from the first order |
  | `dmst_stex_tp` | `%` | Every venue |

- **KIWOOM-ORDER-52**: The request is a query; each page goes through the rate limiter and is retried according to the policy. While a response offers a next page (KIWOOM-HTTP-36), it is requested with the same body (KIWOOM-HTTP-39). If there is still a next page after 100 requests, or a response offers as its next page the key the request was sent with, the result is a `Decode` error.
- **KIWOOM-ORDER-53**: Orders are read from the `acnt_ord_cntr_prps_dtl` array of every page, joined in the order received. If the array is missing, `null` or empty, there are no orders. An element that is not an object is a `Decode` error.

  | `OrderRecord` field | Response field |
  |---|---|
  | `order` | `ord_no`, `stk_cd` and `dmst_stex_tp` |
  | `original` | `ori_ord`. None if empty or all zeros |
  | `ordered_at` | `ord_tm` (`HH:mm:ss`) on the date that was asked for, read as Korean time (KST) |
  | `symbol`, `name` | `stk_cd` (KIWOOM-PORTFOLIO-23), `stk_nm` (leading and trailing whitespace trimmed) |
  | `side` | `io_tp_nm`: a sell if it contains `매도`, a buy if it contains `매수` |
  | `quantity` | `ord_qty` |
  | `price` | `ord_uv`. None if 0, and None for a market order (KIWOOM-ORDER-66) |
  | `filled_quantity` | `cntr_qty` |
  | `fill_price` | `cntr_uv`. None if 0 |
  | `remaining_quantity` | `ord_remnq` |

- **KIWOOM-ORDER-54**: `kind` is read from `mdfy_cncl`: `일반` is `New`, `정정` is `Amend` and `취소` is `Cancel`.
- **KIWOOM-ORDER-55**: The routing of `order` is read from `dmst_stex_tp`. It is `KRX`, `NXT` or `SOR`. A returned `OrderRecord::order` can be passed to `amend` and `cancel` as is.
- **KIWOOM-ORDER-56**: If a field that is read is missing or its value cannot be parsed (including a side that is neither or both, an unknown `mdfy_cncl`, an unknown venue, and a value that is not a time), the whole result is a `Decode` error. The error names the field and does not carry the value. Fields that are not read and unknown fields are ignored.
- **KIWOOM-ORDER-57**: Numbers do not pass through floating point.
- **KIWOOM-ORDER-58**: `OrderRecord` and `OrderKind` are `Clone`, `Debug`, `PartialEq` and `Eq`, and are `#[non_exhaustive]`.
- **KIWOOM-ORDER-59**: The future returned by `orders` is `Send` and may be dropped partway. The contents of the orders do not appear in `tracing` or in errors.

### Reconciling an order with an unknown outcome

- **KIWOOM-ORDER-60**: The `OrderOutcomeUnknown` error of placing, amending and cancelling carries the time at which sending the request started (`Error::order_sent_at`, TRANSPORT-HTTP-58). The same holds when the number could not be read from the acceptance response (KIWOOM-ORDER-15). The error does not carry the contents of the order.
- **KIWOOM-ORDER-61**: `find_orders` returns only the rows of the `orders` result for which all of the following hold: it is a new order (`OrderKind::New`), the symbol, side and quantity are the same, and the price is the same (that price for a limit order, no price for a market order). The order is the same as in `orders`.
- **KIWOOM-ORDER-66**: A row whose `trde_tp` is `시장가` (market) has no price, whatever `ord_uv` holds. For any other value, and when `trde_tp` is missing, the price is `ord_uv`, with 0 meaning no price. `trde_tp` is not a required field (KIWOOM-ORDER-56 does not apply to it).
- **KIWOOM-ORDER-62**: Rows whose order time is more than 60 seconds earlier than `since` are left out. The 60 seconds are a margin that covers the difference between this program's clock and the broker's clock. The broker's order time has a resolution of one second.
- **KIWOOM-ORDER-63**: The routing is not compared.
- **KIWOOM-ORDER-64**: The result is a list of candidates. There may be none, one or several, and hoga does not pick one of them as the answer (ADR-0007). `find_orders` is a query and exists in every mode, and its requests and errors are the same as those of `orders`.
- **KIWOOM-ORDER-65**: When the outcome of an amendment or a cancellation is unknown, look in `orders` for the row whose `original` is that order's number. No separate method is provided for this.

## Errors

| Situation | Classification | Was the order accepted? |
|---|---|---|
| Quantity or price breaks the rules | `InvalidRequest` (when building the `Order`) | No |
| Symbol not on the Korean market, unknown routing | `Unsupported` (no request sent) | No |
| Broker rejects it (a code not in the common classification) | `OrderRejected` | No |
| Code in the common classification, such as rate limit or authentication failure | That classification | No |
| Connection could not be established | `Transport` | No |
| Sent but no definite response received, number could not be read from the acceptance response | `OrderOutcomeUnknown` | Unknown |

The paper server refused an order with `return_code` `20` and a message of the shape `[2000](RC4025:…)`. That shape carries no code hoga reads, so `Error::broker` has the code `20` and the whole message; the reason is in the message.

## Edge cases

- **Accepted and filled**: Success of `place` means accepted. Even a market order does not report a fill. Fills are checked with `orders`.
- **An amended order**: The amendment replaces the order. Its row in `orders` then shows a remaining quantity of 0, and the remaining quantity is on the row of the amendment.
- **A cancellation**: It appears in `orders` as a row whose `kind` is `Cancel`, without a price. Its `original` is the order that was named in the request.
- **Stale `OrderRef`**: `amend` does not consume the value because the original order's value is still needed when the amendment is rejected or its outcome is unknown.
- **A token replaced by another process**: A key has one valid token. When another process that shares the key refreshes it, an order on its way with the old token is refused and is not resent (TRANSPORT-HTTP-72); the error says the order was not placed.
- **`orders` around midnight**: "Today" is the Korean date at the time the request is built, and the order times are read on that date.
- **Timing of reconciliation**: An order with an unknown outcome may appear in the history only a little later. On the paper server a query 2 seconds after the order contained it.
- **Limits of reconciliation**: If several orders with the same terms were placed within 60 seconds, there are several candidates. After midnight, yesterday's orders are not in `orders`.

## Verification

Verified with a fake server on loopback. The fixtures are responses received from the paper server on 2026-12-23, with made-up order numbers.

What must not compile (KIWOOM-ORDER-1, 10) is verified with `compile_fail` examples in the public documentation.

Requirements verified by code review: KIWOOM-ORDER-11, 17, 33, 42, 57, 65. KIWOOM-ORDER-11 cannot be reached yet: every symbol and routing that can be built today is one this version knows. The others are left to the broker's decision or deliberately have no method, so hoga has no behaviour to test.

## Open questions

- The live server. Every measurement was on the paper server, including the shape of a refusal.
- Whether `SOR` and `NXT` orders are accepted, and what `dmst_stex_tp` an order sent through smart order routing carries in the history.
- What a partially filled order looks like in `orders`, and whether `cntr_uv` is then the average price. Only 1-share orders have been filled.
- How the broker answers an amendment or a cancellation of an order that is filled, cancelled or already amended.
- Whether the order history ever needs a second page. Five rows were the most seen.
- Whether a refusal should carry the inner code (`RC4025`, `800033`) as the broker code once the live shape is known.
