# KIS orders: place, amend, cancel and today's orders

- Status: Draft
- Related ADRs: ADR-0002, ADR-0003, ADR-0004, ADR-0006, ADR-0007, ADR-0010, ADR-0011, ADR-0015
- Related specs: [core-types](core-types.md), [core-mode](core-mode.md), [kis-http](kis-http.md), [kis-portfolio](kis-portfolio.md), [kis-account](kis-account.md)
- Broker facts: "Placing orders", "Amending and cancelling" and "Today's orders" in [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-ORDER-1~6, 10~19, 20~24, 30~34, 40~43, 50~59, 60~66 |
| Moved | The check of the account number in KIS-ORDER-11, 21, 52 and 64 → KIS-ACCOUNT-2 in [kis-account](kis-account.md) |
| Not implemented | Amending and cancelling part of the quantity, amending to a different order type, order types other than limit and market, credit orders, reserved orders, querying orders of past days |

## Scope

Covers:

- Cash buy and sell orders for domestic stocks at Korea Investment & Securities (KIS) (limit, market)
- Amending an accepted order (the price of the whole remaining quantity) and cancelling it (the whole remaining quantity)
- Querying the orders placed today
- Reconciling an order with an unknown outcome against the order history to find candidates (ADR-0007)

Does not cover:

- Amending or cancelling only part of the quantity. Amending part of an order leaves the original order and the new order both alive, so there are two orders to track. A method will be added when it is needed.
- Changing the order type by amending (from limit to market). It could not be verified on paper trading.
- Order types such as conditional limit, best price, top priority, IOC and FOK, and credit and reserved orders.
- Realtime order updates.

Following ADR-0002, the order and response types live in `hoga-kis` for now. Once a second broker is implemented, the overlapping parts move up to `hoga-core`. Only `Routing` is a foundation type and so lives in `hoga-core` (CORE-TYPE-50~52).

## Public API

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side { Buy, Sell }   // defined in hoga-core (core-market), re-exported

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OrderType {
    Limit(Price), // limit: always has a price
    Market,       // market: cannot have a price
}

/// An order to send. It was validated when it was built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order { /* symbol, side, quantity, order type, routing */ }

impl Order {
    pub fn buy(symbol: Symbol, quantity: Quantity) -> OrderBuilder;
    pub fn sell(symbol: Symbol, quantity: Quantity) -> OrderBuilder;

    /// Sends the order to a specific venue. The default is KRX.
    pub fn on(self, venue: Venue) -> Self;
    /// Leaves the order to the broker's smart order routing (SOR).
    pub fn smart(self) -> Self;

    pub fn symbol(&self) -> Symbol;
    pub fn side(&self) -> Side;
    pub fn quantity(&self) -> Quantity;
    pub fn order_type(&self) -> OrderType;
    pub fn routing(&self) -> Routing;
}

/// An order whose order type has not been chosen yet. It cannot be sent.
#[must_use]
pub struct OrderBuilder { /* symbol, side, quantity */ }

impl OrderBuilder {
    pub fn limit(self, price: Price) -> Result<Order>;
    pub fn market(self) -> Result<Order>;
}

/// A reference to an accepted order. Used to amend and cancel.
#[derive(Clone, PartialEq, Eq, Hash, Serialize)]
pub struct OrderRef { /* symbol, branch number, order number, routing */ }

impl OrderRef {
    /// Restores a reference from stored parts.
    pub fn new(symbol: Symbol, branch: &str, number: &str, routing: Routing) -> Result<Self>;
    pub fn symbol(&self) -> Symbol;
    pub fn branch(&self) -> &str;
    pub fn number(&self) -> &str;
    pub fn routing(&self) -> Routing;
}

// The account is the one the handle is bound to (kis-account).
impl<M: OrdersAllowed> KisAccount<M> {
    /// Places an order. Returns a reference to the accepted order.
    pub async fn place(&self, order: &Order) -> Result<OrderRef>;
    /// Changes the price of the whole remaining quantity. Returns a reference to the new order.
    pub async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef>;
    /// Cancels the whole remaining quantity.
    pub async fn cancel(&self, order: &OrderRef) -> Result<()>;
}

impl<M: Mode> KisAccount<M> {
    /// The orders placed today. Amendments and cancellations each appear as a row too.
    pub async fn orders(&self) -> Result<Vec<OrderRecord>>;
    /// The orders placed today that match that order's terms: the candidates for an order with
    /// an unknown outcome.
    pub async fn find_orders(&self, order: &Order, since: Timestamp) -> Result<Vec<OrderRecord>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OrderKind { New, Amend, Cancel }

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct OrderRecord {
    pub order: OrderRef,
    pub kind: OrderKind,
    pub original: Option<String>,          // number of the order that was amended or cancelled
    pub ordered_at: Timestamp,             // order time
    pub symbol: Symbol,
    pub name: String,
    pub side: Side,
    pub quantity: Quantity,                // ordered quantity
    pub price: Option<Price>,              // order price; none for market orders and cancellations
    pub filled_quantity: Quantity,         // filled quantity
    pub average_fill_price: Option<Price>, // average fill price; none if there is no fill
    pub filled_amount: Amount,             // filled amount
    pub remaining_quantity: Quantity,      // remaining (unfilled) quantity
    pub canceled_quantity: Quantity,       // quantity whose cancellation is confirmed
    pub rejected_quantity: Quantity,       // rejected quantity
}
```

## Requirements

### Order values

- **KIS-ORDER-1**: An order is built only by starting with `Order::buy` or `Order::sell` and finishing with `limit` or `market`. `OrderBuilder` is not an order, so code that passes one to `place` without choosing an order type does not compile. A limit order always has a price and a market order cannot have one (`OrderType`).
- **KIS-ORDER-2**: The quantity must be an integer of at least 1. If it is 0 or has a fractional part, `limit` and `market` return an `InvalidRequest` error.
- **KIS-ORDER-3**: The price of a limit order must be greater than 0. Otherwise `limit` returns an `InvalidRequest` error. Tick size and the upper and lower price limits are not checked. They depend on the symbol and the price band, so the decision is left to the broker.
- **KIS-ORDER-4**: The default routing of an order is KRX (ADR-0004). `on` and `smart` change it.
- **KIS-ORDER-5**: `Order` is `Clone`, `Debug`, `PartialEq` and `Eq`. Its values are read through accessor methods. Fields cannot be changed directly, so an order that has not passed validation does not exist.
- **KIS-ORDER-6**: `Side` has only `Buy` and `Sell` and will not grow. `OrderType` may grow (`#[non_exhaustive]`).

### Placing orders

- **KIS-ORDER-10**: `place`, `amend` and `cancel` exist only on the account of a client whose mode has order permission (`Paper`, `LiveTrading`). Code that calls them on `KisAccount<LiveReadOnly>` does not compile (ADR-0006).
- **KIS-ORDER-11**: The symbol must be on the Korean market, and the routing must be one this version knows. Otherwise an `Unsupported` error is returned without sending a request. This error reports that the order was not accepted (`order_definitely_not_placed`). The account number was checked when the handle was made (KIS-ACCOUNT-2).
- **KIS-ORDER-12**: The request is `POST /uapi/domestic-stock/v1/trading/order-cash`. `tr_id` is determined by the client's mode and the order's side.

  | | Buy | Sell |
  |---|---|---|
  | Paper trading | `VTTC0012U` | `VTTC0011U` |
  | Live | `TTTC0012U` | `TTTC0011U` |

  The body is a JSON object and every value is a string.

  | Name | Value |
  |---|---|
  | `CANO` | First 8 characters of the account number |
  | `ACNT_PRDT_CD` | Last 2 characters of the account number |
  | `PDNO` | Symbol code |
  | `ORD_DVSN` | `00` for limit, `01` for market |
  | `ORD_QTY` | Quantity |
  | `ORD_UNPR` | Price of a limit order. `0` for market |
  | `EXCG_ID_DVSN_CD` | `KRX` for KRX, `NXT` for NXT, `SOR` for smart order routing |
  | `SLL_TYPE`, `CNDT_PRIC` | Empty |

- **KIS-ORDER-24**: `ORD_QTY` and `ORD_UNPR` are written in decimal notation without trailing zeros after the decimal point, and without the decimal point when nothing follows it. A value keeps the scale it was written with (CORE-TYPE-26), so a price taken from the balance query (`178500.0000`) is sent as `178500`. This applies to placing and to amending.
- **KIS-ORDER-13**: Placing, amending and cancelling are mutations. They are sent once and are never resent under any circumstances (ADR-0007, TRANSPORT-HTTP-43~49). The retry policy does not apply.
- **KIS-ORDER-14**: When the broker accepts the order, `KRX_FWDG_ORD_ORGNO` (the branch number) and `ODNO` (the order number) are read from the response's `output` and an `OrderRef` is returned. The account and the routing are the ones that were sent. Accepted does not mean filled. A market order gets the same response, and fills are checked with `orders`.
- **KIS-ORDER-15**: If the two numbers cannot be read from the acceptance response, the result is an `OrderOutcomeUnknown` error, because the order was accepted but the number that refers to it is unknown (TRANSPORT-HTTP-47).
- **KIS-ORDER-16**: If the broker rejects a mutation and its code is not in the common classification of kis-http, the result is `OrderRejected`. The broker's code and message are carried in `Error::broker` as is. A rejected order was not accepted (`order_definitely_not_placed` is true). A code that is in the common classification (rate limit, authentication and so on) follows that classification, and in that case too the order was not accepted.
- **KIS-ORDER-17**: hoga does not check in advance whether the symbol trades on that venue or whether the mode supports that venue (ADR-0004). An order sent to NXT on paper trading is rejected by the broker and becomes `OrderRejected`.
- **KIS-ORDER-18**: The futures of the three methods are `Send`. If one is dropped before sending, the request does not go out. If it is dropped after sending has started, the response is still received and the result is logged (TRANSPORT-HTTP-48, 49).
- **KIS-ORDER-19**: When a mutation that was dropped after being sent is accepted, its order number is written to `tracing` at the `warn` level (ADR-0007). The account number is not written. hoga does not log the order number of a request that was not dropped. That is decided by whoever receives it.

### Order references

- **KIS-ORDER-20**: `OrderRef` holds what an amend or a cancel needs besides the account: the symbol, the branch number, the order number and the routing. So `amend` and `cancel` do not take a venue separately, and a reference cannot be sent mixed with another venue's values (ADR-0004). The account is the one of the `KisAccount` the call is made on. A reference does not say which account it belongs to; one used through another account is rejected by the broker, which knows no such order there.
- **KIS-ORDER-21**: `OrderRef::new` restores a value from stored parts. The branch number and the order number must each be 1 to 20 ASCII digits. Otherwise the result is an `InvalidRequest` error, and its message does not contain the values received.
- **KIS-ORDER-22**: The numbers are stored exactly as the broker wrote them. The order number is 10 characters, left-padded with zeros. Two `OrderRef`s are equal when all four values are equal.
- **KIS-ORDER-23**: `OrderRef` is `Clone`, `Eq`, `Hash` and `Serialize`. Its `Debug` output shows the symbol, the two numbers and the routing in full. It serializes as a map of `symbol`, `branch`, `number` and `routing` (CORE-TYPE-8, 53). It holds no account number.

### Amending

- **KIS-ORDER-30**: `amend` changes the price of the whole remaining quantity of an order. The price must be greater than 0; otherwise the result is an `InvalidRequest` error without sending a request.
- **KIS-ORDER-31**: The request is `POST /uapi/domestic-stock/v1/trading/order-rvsecncl` and `tr_id` is `VTTC0013U` for paper trading and `TTTC0013U` for live. The body is as follows.

  | Name | Amend | Cancel |
  |---|---|---|
  | `CANO`, `ACNT_PRDT_CD` | Account of the `OrderRef` | Same |
  | `KRX_FWDG_ORD_ORGNO` | Branch number | Same |
  | `ORGN_ODNO` | Order number | Same |
  | `ORD_DVSN` | `00` | `00` |
  | `RVSE_CNCL_DVSN_CD` | `01` | `02` |
  | `ORD_QTY` | `0` | `0` |
  | `ORD_UNPR` | New price | `0` |
  | `QTY_ALL_ORD_YN` | `Y` | `Y` |
  | `EXCG_ID_DVSN_CD` | Routing of the `OrderRef` | Same |

- **KIS-ORDER-32**: When an amendment is accepted, the broker issues a new order number. `amend` returns a new `OrderRef` holding that number, with the account and the routing of the original order. Later amendments and cancellations use the new value.
- **KIS-ORDER-33**: Amending or cancelling again with the `OrderRef` of an original order that has been amended is rejected by the broker and becomes `OrderRejected`. hoga does not remember which values are stale.
- **KIS-ORDER-34**: Responses and errors are handled as for placing an order (KIS-ORDER-13~16, 18, 19).

### Cancelling

- **KIS-ORDER-40**: `cancel` cancels the whole remaining quantity of an order. The request body is as in the table of KIS-ORDER-31.
- **KIS-ORDER-41**: When the cancellation is accepted, the result is `Ok(())`. The broker issues a number for a cancellation too, but nothing can be done with that number, so it is not returned. The record of the cancellation can be seen in `orders`.
- **KIS-ORDER-42**: Cancelling an order that is already fully filled or cancelled is rejected by the broker and becomes `OrderRejected`.
- **KIS-ORDER-43**: Responses and errors are handled as for placing an order (KIS-ORDER-13, 16, 18, 19). If the acceptance response cannot be read, the cancellation was still accepted, so the result is `Ok(())`, not `OrderOutcomeUnknown`.

### Today's orders

- **KIS-ORDER-50**: `orders` exists on clients of every mode (ADR-0003). It returns all orders placed today in Korean time (KST, UTC+9). The order is the one the broker gives, most recent first.
- **KIS-ORDER-51**: The request is `GET /uapi/domestic-stock/v1/trading/inquire-daily-ccld`. `tr_id` is `VTTC0081R` for paper trading and `TTTC0081R` for live. The query parameters are as follows.

  | Name | Value | Meaning |
  |---|---|---|
  | `CANO`, `ACNT_PRDT_CD` | First 8 and last 2 characters of the account number | |
  | `INQR_STRT_DT`, `INQR_END_DT` | Today (`YYYYMMDD`) | |
  | `SLL_BUY_DVSN_CD` | `00` | Both sells and buys |
  | `CCLD_DVSN` | `00` | Both filled and unfilled |
  | `INQR_DVSN` | `00` | Reverse order |
  | `INQR_DVSN_3` | `00` | All |
  | `PDNO`, `ORD_GNO_BRNO`, `ODNO`, `INQR_DVSN_1` | Empty | |
  | `CTX_AREA_FK100`, `CTX_AREA_NK100` | Empty for the first page | Continuation key |

- **KIS-ORDER-52**: The request is a query; each page goes through the rate limiter and is retried according to the policy. Continuation (KIS-PORTFOLIO-5), the 100-page cap and the error when the continuation keys are missing (KIS-PORTFOLIO-6), and the error when the continuation keys do not advance (KIS-PORTFOLIO-9) are the same as for the balance query.
- **KIS-ORDER-53**: Orders are read from the `output1` array. If there are no orders, the result is an empty `Vec`. If `output1` is missing, the result is also an empty `Vec`.

  | `OrderRecord` field | Response field |
  |---|---|
  | `order` | `ord_gno_brno`, `odno`, `excg_id_dvsn_cd` and the requested account |
  | `original` | `orgn_odno`. None if empty or all zeros |
  | `ordered_at` | `ord_dt` (`YYYYMMDD`) and `ord_tmd` (`HHMMSS`), read as Korean time (KST) |
  | `symbol`, `name` | `pdno`, `prdt_name` (leading and trailing whitespace trimmed) |
  | `side` | `sll_buy_dvsn_cd`. `01` sell, `02` buy |
  | `quantity` | `ord_qty` |
  | `price` | `ord_unpr`. None if 0, and None for a market order (KIS-ORDER-66) |
  | `filled_quantity` | `tot_ccld_qty` |
  | `average_fill_price` | `avg_prvs`. None if 0 |
  | `filled_amount` | `tot_ccld_amt` |
  | `remaining_quantity` | `rmn_qty` |
  | `canceled_quantity` | `cncl_cfrm_qty` |
  | `rejected_quantity` | `rjct_qty` |

- **KIS-ORDER-54**: `kind` is decided as follows: `Cancel` if `cncl_yn` is `Y`; otherwise `Amend` if there is an original order; `New` if neither.
- **KIS-ORDER-55**: The routing of `order` is read from `excg_id_dvsn_cd`. It is `KRX`, `NXT` or `SOR`. A returned `OrderRecord::order` can be passed to `amend` and `cancel` as is.
- **KIS-ORDER-56**: If a field that is read is missing or its value cannot be parsed (including an unknown buy/sell code, an unknown venue, and a value that is not a date or a time), the whole result is a `Decode` error. The error names the field and does not carry the value. Fields that are not read and unknown fields are ignored.
- **KIS-ORDER-57**: Numbers do not pass through floating point.
- **KIS-ORDER-58**: `OrderRecord` and `OrderKind` are `Clone`, `Debug`, `PartialEq`, `Eq` and `Serialize`, and are `#[non_exhaustive]`. A record holds no account number.
- **KIS-ORDER-59**: The future returned by `orders` is `Send` and may be dropped partway. The account number and the contents of the orders do not appear in `tracing` or in errors.

### Reconciling an order with an unknown outcome

- **KIS-ORDER-60**: The `OrderOutcomeUnknown` error of placing, amending and cancelling carries the time at which sending the request started (`Error::order_sent_at`, TRANSPORT-HTTP-58). The same holds when the numbers could not be read from the acceptance response (KIS-ORDER-15). The error does not carry the contents of the order. For the order, the caller uses the value it passed to `place`.
- **KIS-ORDER-61**: `find_orders` returns only the rows of the `orders` result for which all of the following hold: it is a new order (`OrderKind::New`), the symbol, side and quantity are the same, and the price is the same (that price for a limit order, no price for a market order). The order is the same as in `orders`.
- **KIS-ORDER-66**: A row whose `ord_dvsn_cd` is `01` (market) has no price, whatever `ord_unpr` holds. For any other code, and when `ord_dvsn_cd` is missing, the price is `ord_unpr`, with 0 meaning no price. Paper trading sends `ord_unpr` as 0 for a market order, but the live server has not been measured, and `find_orders` must not miss a market order because its row carries a price. `ord_dvsn_cd` is not a required field (KIS-ORDER-56 does not apply to it).
- **KIS-ORDER-62**: Rows whose order time is more than 60 seconds earlier than `since` are left out. The 60 seconds are a margin that covers the difference between this program's clock and the broker's clock. The broker's order time has a resolution of one second.
- **KIS-ORDER-63**: The routing is not compared. Paper trading records an order sent through smart order routing as a KRX order, so comparing it would miss an accepted order.
- **KIS-ORDER-64**: The result is a list of candidates. There may be none, one or several, and hoga does not pick one of them as the answer (ADR-0007). `find_orders` is a query and exists in every mode, and its requests and errors are the same as those of `orders`.
- **KIS-ORDER-65**: When the outcome of an amendment or a cancellation is unknown, look in `orders` for the row whose `original` is that order's number. Amendments and cancellations carry the number of the order they target, so there is no need to infer from the terms. No separate method is provided for this.

## Errors

| Situation | Classification | Was the order accepted? |
|---|---|---|
| Quantity or price breaks the rules | `InvalidRequest` (when building the `Order`) | No |
| Account number is not 10 digits | `InvalidRequest` (no request sent) | No |
| Symbol not on the Korean market, unknown routing | `Unsupported` (no request sent) | No |
| Broker rejects it (a code not in the common classification, such as an 8-digit code) | `OrderRejected` | No |
| Negative or fractional quantity (`IGW00013`), account different from the token's (`IGW00002`) | `OrderRejected` | No |
| Code in the common classification, such as rate limit or authentication failure | That classification | No |
| Connection could not be established | `Transport` | No |
| Sent but no definite response received, numbers could not be read from the acceptance response | `OrderOutcomeUnknown` | Unknown |

The measured rejection codes are in the [broker facts](../brokers/kis.md). hoga does not classify these codes one by one. Even if the broker adds codes, an order rejection stays `OrderRejected`, and the reason is read from the code and message in `Error::broker`.

## Edge cases

- **Accepted and filled**: Success of `place` means accepted. Even a market order does not report a fill. Fills are checked with `orders`.
- **Slow responses**: During market hours the paper server often took 3 to 5 seconds to respond to an order, and once took 10 seconds. Lowering the request timeout increases unknown outcomes (kis-http).
- **Venues on paper trading**: The paper server rejects NXT orders, and it accepts smart order routing (`SOR`) but handles the order as a KRX order. That order appears as KRX in `orders`. The behaviour on live has not been verified.
- **Stale `OrderRef`**: After an amendment the original order's value can no longer be used. `amend` does not consume the value because the original order's value is still needed when the amendment is rejected or its outcome is unknown.
- **Race between amending and cancelling and a fill**: The order can be filled while an amendment or a cancellation is being sent. The broker then rejects it, saying there is no remaining quantity.
- **Querying the amendable or cancellable quantity beforehand**: The official documentation says to query the available quantity before amending or cancelling, but that query does not exist on paper trading. hoga does not query in advance and follows the broker's decision.
- **Pages of `orders`**: One page holds 15 orders (paper trading). With many orders, each page takes one call interval. If an order is placed between pages, the pages may hold values from different points in time.
- **`orders` around midnight**: "Today" is the Korean date at the time the request is built.
- **Timing of reconciliation**: An order with an unknown outcome may appear in the history only a little later. An empty `find_orders` result does not immediately mean the order was not accepted. On paper trading, a query 1 to 2 seconds after the order contained it.
- **Limits of reconciliation**: If several orders with the same terms were placed within 60 seconds, there are several candidates. After midnight, yesterday's orders are not in `orders` and so cannot be found.
- **Row of a cancellation**: A cancellation appears in `orders` as a row whose `kind` is `Cancel` and which has no price. In the original order's row, `remaining_quantity` decreases and `canceled_quantity` increases.

## Verification

Verified with a fake server on loopback. The fixtures are responses received from paper trading on 2026-12-21, reduced to the field names and the form of the values; the account numbers and order numbers are made up.

What must not compile (KIS-ORDER-1, 10) is verified with `compile_fail` examples in the public documentation.

Requirements verified by code review: KIS-ORDER-11, 17, 33, 65. KIS-ORDER-11 cannot be reached by a test: every market and routing that can be written today is one hoga-kis knows. The others are left to the broker's decision or deliberately have no method, so hoga has no behaviour to test. The measurements are recorded in the broker facts.

## Open questions

- Whether the responses and rejection codes are the same in the live environment. To be verified with a live key.
- How the responses (`SOR_ODNO` and so on) and amending and cancelling differ for NXT and smart order routing orders on live.
- Whether to return `ORD_TMD` (the order time) from the acceptance response. For now it can be seen only through `ordered_at` in `orders`.
- What a partially filled order looks like in `orders`. Only a 1-share order has been filled on paper trading.
