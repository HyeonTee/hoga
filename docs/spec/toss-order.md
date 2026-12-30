# Toss orders

- Status: Draft
- Related ADRs: ADR-0003, ADR-0006, ADR-0007, ADR-0010, ADR-0011, ADR-0022
- Related specs: [core-order](core-order.md), [toss-account](toss-account.md), [toss-http](toss-http.md)
- Broker facts: [docs/brokers/toss.md](../brokers/toss.md)

## Requirement status

Nothing here has been sent to the server. Toss Securities has no paper trading, so the order requests are checked by the user on the live server before the release (ADR-0022); the requirements marked "to be measured" wait for that run.

| Status | Requirements |
|---|---|
| Implemented | TOSS-ORDER-1~9, 20~28, 30~37, 40~44, 50~59, 60~63 |
| Not implemented | TOSS-ORDER-64 |
| Not offered | Amending the quantity or to a market order, cancelling part of an order, time in force other than the day, orders by amount, fractional quantities, conditional orders, the confirmation of high-value orders, `clientOrderId` |

The numbering is this spec's own.

## Scope

Covers, for Korean stocks:

- Placing limit and market orders for the day
- Amending the price of what is left of an order, and cancelling what is left
- Today's orders, and looking for an order whose outcome is unknown

Does not cover realtime order updates ([toss-realtime](toss-realtime.md)), orders of past days, or anything in the "Not offered" row.

The order types are the common types of `hoga-core` ([core-order](core-order.md)). An order of Toss Securities is referred to by an opaque ID the server issues; it has no branch.

## Public API

```rust
impl<M: LiveMode + OrdersAllowed> TossAccount<M> {
    pub async fn place(&self, order: &Order) -> Result<OrderRef>;
    pub async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef>;
    pub async fn cancel(&self, order: &OrderRef) -> Result<()>;
}

impl<M: LiveMode> TossAccount<M> {
    /// Today's orders, oldest first.
    pub async fn orders(&self) -> Result<Vec<OrderRecord>>;
    pub async fn find_orders(&self, order: &Order, since: Timestamp) -> Result<Vec<OrderRecord>>;
}
```

## Requirements

### What can be ordered

- **TOSS-ORDER-1**: The order methods exist only on `TossAccount<M: OrdersAllowed>`, which is `TossAccount<LiveTrading>` (TOSS-CLIENT-6). The queries exist in both modes.
- **TOSS-ORDER-2**: An order whose symbol is not on the Korean market, whose type this version does not know, or whose routing names a venue (`Routing::Venue`) returns an `Unsupported` error without sending a request. An order without a routing and an order with `Routing::Smart` are accepted: Toss Securities routes every order itself (ADR-0022). `trading_support` reports the same scope.
- **TOSS-ORDER-3**: Tick size, price limits, trading hours and the 100 million won confirmation are not checked by hoga; the broker decides. hoga does not send `confirmHighValueOrder` (ADR-0022).
- **TOSS-ORDER-4**: hoga does not send `clientOrderId` (ADR-0022).
- **TOSS-ORDER-5**: Every order, amend and cancel is a mutation: it goes out exactly once (TRANSPORT-HTTP-43) and is never resent, whatever the answer (ADR-0007).
- **TOSS-ORDER-6**: The futures are `Send`. Dropping one after sending began does not stop the request (TRANSPORT-HTTP-49).
- **TOSS-ORDER-7**: An order ID is kept whole as the number of the `OrderRef`. It is an opaque string of up to 256 visible ASCII characters (CORE-ORDER-7); hoga does not read meaning into it.
- **TOSS-ORDER-8**: The `OrderRef` of an order of Toss Securities has the routing `Routing::Smart` and no branch.
- **TOSS-ORDER-9**: Order IDs do not appear in logs or errors (TOSS-HTTP-61), with the exception of TRANSPORT-HTTP-49, which records the ID of an accepted order nobody waited for.

### Placing

- **TOSS-ORDER-20**: `place` sends `POST /api/v1/orders` in the group `ORDER`, on the account of the handle, with a JSON body.

  | Field | Value |
  |---|---|
  | `symbol` | The symbol code |
  | `side` | `BUY` or `SELL` |
  | `orderType` | `LIMIT` or `MARKET` |
  | `quantity` | The quantity, as a string of digits |
  | `price` | The limit price as a string of digits; not sent for a market order |
  | `timeInForce`, `clientOrderId`, `confirmHighValueOrder`, `orderAmount` | Not sent |

- **TOSS-ORDER-21**: A limit price that is not a whole number of won is an `InvalidRequest` error without a request.
- **TOSS-ORDER-22**: `result.orderId` of the answer becomes the `OrderRef` (TOSS-ORDER-7, 8), with the symbol of the order.
- **TOSS-ORDER-23**: An answer judged a success whose `orderId` is missing, is not a string, is empty, is longer than 256 bytes or holds a character an `OrderRef` does not take is an `OrderOutcomeUnknown` error (TRANSPORT-HTTP-47): the order was accepted and its ID is not known.
- **TOSS-ORDER-24**: A refusal keeps the broker's code and message, with the kind of [toss-http](toss-http.md). `Error::order_definitely_not_placed()` is true for it.
- **TOSS-ORDER-25**: A timeout, a dropped connection, an answer that cannot be judged and an answer with HTTP 500 or above are `OrderOutcomeUnknown` (TOSS-HTTP-32, TRANSPORT-HTTP-46). The error holds the time sending began (`Error::order_sent_at`).
- **TOSS-ORDER-26**: An order refused because the same symbol has an open order in the other direction (`opposite-pending-order-exists`) is `OrderRejected`.
- **TOSS-ORDER-27**: An order refused because the account is not set to consolidated routing (`investor-exchange-not-integrated`) is `OrderRejected`; the setting is changed in the Toss Securities app.
- **TOSS-ORDER-28**: `order-hours-closed` is `MarketClosed`.

### Amending

- **TOSS-ORDER-30**: `amend` changes the price of what is left of an order. The price must be greater than zero and a whole number of won; otherwise the result is an `InvalidRequest` error without a request.
- **TOSS-ORDER-31**: A reference whose symbol is not on the Korean market is an `Unsupported` error without a request. An `OrderRef` cannot hold a number that is empty or longer than 256 bytes (CORE-ORDER-7). The number is sent as one path segment, percent-encoded; one that cannot be a segment (`.`, `..`) is an `InvalidRequest` error without a request (TOSS-HTTP-67). The routing of the reference is not looked at.
- **TOSS-ORDER-32**: Toss Securities requires the quantity in an amend of a Korean order and has no value that means "what is left". `amend` therefore first reads the order with `GET /api/v1/orders/{orderId}` (a query, group `ORDER_HISTORY`). If the read fails, `amend` returns that error and sends no amend; `Error::order_definitely_not_placed()` is true for it.
- **TOSS-ORDER-33**: The quantity sent is the order's `quantity` minus its `execution.filledQuantity`. If that is not positive, the result is an `OrderRejected` error without sending the amend. To be measured: whether the server reads the field as what is left or as the whole order.
- **TOSS-ORDER-34**: The amend is `POST /api/v1/orders/{orderId}/modify` in the group `ORDER`, with the body `orderType` `LIMIT`, `quantity` (TOSS-ORDER-33) and `price`. It is sent once.
- **TOSS-ORDER-35**: `result.orderId` of the answer becomes the new `OrderRef`, with the symbol of the reference passed in. The old reference no longer names an open order.
- **TOSS-ORDER-36**: The order can be filled between the read and the amend. The server then refuses or amends less; hoga follows its answer and does not read again.
- **TOSS-ORDER-37**: TOSS-ORDER-23~25 and 28 apply to the amend as they do to `place`.

### Cancelling

- **TOSS-ORDER-40**: `cancel` cancels what is left of an order with `POST /api/v1/orders/{orderId}/cancel` in the group `ORDER`, with an empty JSON object as the body. It is sent once, without reading the order first.
- **TOSS-ORDER-41**: TOSS-ORDER-31 applies to the reference.
- **TOSS-ORDER-42**: An answer judged a success is `Ok(())`. The ID in it is the ID of the cancel request and is not returned.
- **TOSS-ORDER-43**: `already-filled`, `already-canceled`, `already-modified`, `already-rejected`, `already-processing` and `cancel-restricted` are `OrderRejected`; `order-not-found` is `NotFound`.
- **TOSS-ORDER-44**: TOSS-ORDER-25 and 28 apply to the cancel as they do to `place`.

### Today's orders

- **TOSS-ORDER-50**: `orders` sends `GET /api/v1/orders` with `status=OPEN` and then with `status=CLOSED`, both with `from` and `to` set to today's date in Korean time, as queries in the group `ORDER_HISTORY`.
- **TOSS-ORDER-51**: The closed orders are read with `limit=100`, following `nextCursor` while `hasNext` is true. More than 100 pages, a `hasNext` that is missing or not a boolean, or a `hasNext` of true without a cursor, is a `Decode` error. The answer for open orders is one page; its `hasNext` is not read.
- **TOSS-ORDER-52**: An order whose `currency` is not `KRW` is left out; an order without a readable `currency` is a `Decode` error. An order that appears in both answers is returned once, as the closed answer has it.
- **TOSS-ORDER-53**: The result is in ascending order of `orderedAt`; orders of the same time keep the order of the answers.
- **TOSS-ORDER-54**: Each order becomes an `OrderRecord`.

  | `OrderRecord` field | Value |
  |---|---|
  | `order` | `orderId`, the symbol, `Routing::Smart` |
  | `kind` | `Cancel` for the status `CANCEL_REJECTED`, `Amend` for `REPLACE_REJECTED`, otherwise `New` |
  | `original` | `None`: an order does not name the order it replaced |
  | `ordered_at` | `orderedAt` |
  | `symbol` | `symbol` |
  | `name` | `None` |
  | `side` | `side` |
  | `quantity` | `quantity` |
  | `price` | `price`; `None` when it is `null` |
  | `filled_quantity` | `execution.filledQuantity` |
  | `average_fill_price` | `execution.averageFilledPrice`; `None` when it is `null` |
  | `remaining_quantity` | `quantity` minus the filled quantity for the statuses `PENDING`, `PARTIAL_FILLED`, `PENDING_CANCEL` and `PENDING_REPLACE`; zero for every other status |
  | `filled_amount` | `execution.filledAmount`; `None` when it is `null` |
  | `canceled_quantity`, `rejected_quantity` | `None` |

- **TOSS-ORDER-55**: An order with a `status`, `orderType` or `timeInForce` this version does not know is returned with the rules above; the broker says its values may grow. A `side` that is neither `BUY` nor `SELL` is a `Decode` error.
- **TOSS-ORDER-56**: If a field of the table is missing or cannot be read as its type, the result is a `Decode` error that names the field and holds no value. A partial list is not returned.
- **TOSS-ORDER-57**: The fee, the tax and the settlement date of a fill are not read.
- **TOSS-ORDER-58**: Orders placed through the app are in the result too; the list is the account's, not this client's.
- **TOSS-ORDER-59**: Nothing of the answers appears in a log line or an error (ADR-0011).

### Looking for an order

- **TOSS-ORDER-60**: `find_orders` reads today's orders (TOSS-ORDER-50~56) and keeps those that could be the given order: a record of kind `New` with the same symbol, side, quantity and price (`None` for a market order), ordered no earlier than 60 seconds before `since`.
- **TOSS-ORDER-61**: The routing is not compared.
- **TOSS-ORDER-62**: There may be no candidate, one, or several. Several orders with the same terms cannot be told apart.
- **TOSS-ORDER-63**: The errors are those of `orders`.
- **TOSS-ORDER-64**: The implementations of `Trading` and of `Account::orders` and `Account::find_orders` call these methods.

## Errors

| Situation | Classification |
|---|---|
| A symbol, type or routing outside the scope | `Unsupported`, nothing sent |
| A price that is not a positive whole number of won; a reference without a usable number | `InvalidRequest`, nothing sent |
| Nothing left to amend | `OrderRejected`, amend not sent |
| The broker refused | [toss-http](toss-http.md): mostly `OrderRejected`; `MarketClosed` for `order-hours-closed`; `InvalidRequest` for `invalid-request` and `confirm-high-value-required` |
| The outcome cannot be known | `OrderOutcomeUnknown` |

## Edge cases

- **After `OrderOutcomeUnknown`**: Call `find_orders` with the order and `Error::order_sent_at()`. An empty result right after the error does not prove the order was not placed; ask again after a moment.
- **An amended order**: The amend replaces the order. The old order shows the status `REPLACED` and a remaining quantity of zero, and the new one carries what is left under a new ID.
- **A refused amend or cancel**: The server adds a record of its own with the status `REPLACE_REJECTED` or `CANCEL_REJECTED`, and the original order goes back to its earlier state. Such a record has the kind `Amend` or `Cancel` and no `original`.
- **Many small orders**: The broker restricts an account that sends hundreds of small orders within tens of minutes. hoga does not count orders.
- **Around midnight**: `orders` asks for today's date in Korean time, read once at the start of the call.

## Verification

A fake server tests the requests and the reading of the answers, including that an amend that cannot read the order sends nothing and that no mutation is sent twice.

Against the live server, the example `toss_order` places one share at a price far from the market, amends it, cancels it and reads the orders. The user runs it (ADR-0022). Its result is recorded in [docs/brokers/toss.md](../brokers/toss.md) as `Measured`.

## Open questions

- Whether the quantity of an amend is what is left or the whole order (TOSS-ORDER-33).
- Whether the ID an amend returns is the ID of the new order, as the documentation says, and whether a cancel can be made with it.
- Whether a 500 on an order ever means the order was accepted (TOSS-HTTP-32).
- How soon a new order appears in the list.
