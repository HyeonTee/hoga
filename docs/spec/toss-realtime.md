# Toss realtime

- Status: Draft
- Related ADRs: ADR-0003, ADR-0010, ADR-0011, ADR-0012, ADR-0016, ADR-0022
- Related specs: [core-realtime](core-realtime.md), [transport-realtime](transport-realtime.md), [toss-auth](toss-auth.md), [toss-order](toss-order.md)
- Broker facts: [docs/brokers/toss.md](../brokers/toss.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | TOSS-RT-1~8, 10~22, 30~39, 40~46, 50~53, 60~70 |
| Not offered | US symbols, conditional order events |

The opening, the declarations, the rejection of an item, trades and order books were checked against the live server on 2026-12-30 ([broker facts](../brokers/toss.md)); order events were not. Every test runs against a fake WebSocket server. The implementations of `RealtimeMarketData` and `RealtimeOrders` are requirements of [toss-traits](toss-traits.md).

The numbering is this spec's own.

## Scope

Covers the realtime connection of Toss Securities: trades and order books of Korean symbols on the consolidated feed, and the order events of an account.

The loop that keeps the connection (serving commands and frames, the idle limit, reconnecting with backoff, refusing commands while the connection is down) is shared and specified in [transport-realtime](transport-realtime.md). This spec covers what is particular to this broker: opening the socket, the declaration that holds every subscription, the frames, the keepalive and the order events.

Three things differ from KIS and Kiwoom:

- Subscriptions are declared as a whole. The client sends one array that is the complete set, and a new array replaces it. There is no message that adds or removes one item.
- The connection carries the access token and is closed by the server when that token stops being valid, which includes hoga replacing it with a new one.
- An order event is the order as it stands, not a fill.

## Public API

```rust
impl<M: Mode> Toss<M> {
    /// Starts setting up the realtime connection.
    pub fn realtime(&self) -> RealtimeBuilder;
}

impl RealtimeBuilder {
    pub fn url(self, url: impl Into<String>) -> Self;
    pub fn buffer(self, capacity: NonZeroUsize) -> Self;   // per subscription, default 1024
    pub fn when_full(self, mode: WhenFull) -> Self;         // default DropOldest
    pub async fn connect(self) -> Result<Realtime>;
}

#[derive(Clone)]
pub struct Realtime { /* ... */ }

impl Realtime {
    pub async fn trades(&self, symbols: &[Symbol]) -> Result<Subscription<Trade>>;
    pub async fn trades_on(&self, symbols: &[Symbol], source: impl Into<QuoteSource>) -> Result<Subscription<Trade>>;
    pub async fn order_books(&self, symbols: &[Symbol]) -> Result<Subscription<OrderBook>>;
    pub async fn order_books_on(&self, symbols: &[Symbol], source: impl Into<QuoteSource>) -> Result<Subscription<OrderBook>>;
    /// The order events of one account.
    pub fn orders(&self, account: AccountSeq) -> TossOrders;
}

#[derive(Clone)]
pub struct TossOrders { /* ... */ }

impl TossOrders {
    pub async fn order_updates(&self) -> Result<Subscription<OrderUpdate>>;
}
```

`Subscription`, `Update`, `Gap` and `WhenFull` are those of `hoga-core` ([core-realtime](core-realtime.md)). `Realtime` implements `RealtimeMarketData` and `TossOrders` implements `RealtimeOrders`.

## Requirements

### Setting up and connecting

- **TOSS-RT-1**: `realtime()` is available in both modes. Subscribing to order events does not need the order permission.
- **TOSS-RT-2**: The default address is `wss://openapi-ws.tossinvest.com/ws/v1`. An address given with `url` must be `wss`; `ws` is accepted only for a loopback address, for tests. Anything else is a `Configuration` error from `connect`.
- **TOSS-RT-3**: The opening request carries `authorization: Bearer <token>` with the client's current token (TRANSPORT-AUTH-22) and `user-agent` as in TOSS-HTTP-4. The token is not placed in the address.
- **TOSS-RT-4**: `connect` returns after the connection is open. It sends no declaration; a connection without subscriptions is kept alive by TOSS-RT-40.
- **TOSS-RT-5**: A refused opening is classified by its HTTP status: 401 and 403 are `Auth`, 503 and a failure to connect are `Transport`, anything else `Other`. On 401 the token that was sent is reported as rejected (TOSS-AUTH-50) and the opening is tried once more with a new token before `connect` returns the error.
- **TOSS-RT-6**: `Realtime` can be cloned; clones share the connection. When every clone and every subscription is dropped, the connection is closed (TRANSPORT-RT-9). There is no cleanup function to call.
- **TOSS-RT-7**: The `Debug` output of the builder, `Realtime` and `TossOrders` shows no token and no account sequence.
- **TOSS-RT-8**: A client opens one connection per `Realtime`. Toss Securities keeps two connections per account and closes the oldest when a third opens; hoga does not count connections across programs.

### Subscribing

- **TOSS-RT-10**: `trades` and `order_books` use `QuoteSource::Consolidated`. Another source, or a symbol that is not on the Korean market, is an `Unsupported` error and nothing is sent. An empty slice or a repeated symbol is an `InvalidRequest` error.
- **TOSS-RT-11**: hoga keeps the complete set of what is subscribed: for each of trades, order books and order events, the codes and the subscriptions that receive them. Two subscriptions to the same code share one item of the declaration.
- **TOSS-RT-12**: A declaration is the whole set: a JSON array with an `id` element hoga generates and, for each type that has codes, one element `{"type": …, "codes": […]}` with the types `trade:kr`, `orderbook:kr` and `personal:order`. The codes of `personal:order` are account sequences written as strings. A declaration is sent when the set differs from the one the server holds, so a subscription whose items are all subscribed already sends nothing. An empty set is declared as `[]`, without an `id`.
- **TOSS-RT-13**: The call returns the subscription when the acknowledgement with the same `id` (`subscriptions`) arrives and lists none of its items under `rejected`. hoga does not require the items to be listed under `subscribed`: whether the server lists items it held already is not known.
- **TOSS-RT-14**: If the acknowledgement lists a new item under `rejected`, the call returns an error and the item is taken out of the set, so that later declarations do not repeat it. `stock-not-found` is `NotFound`, `account-not-found` is `NotFound`, `symbol-market-mismatch` is `InvalidRequest`, and another code is `Other`; the broker's code and message are kept. If only some of the new items were rejected, the call still fails, and the ones accepted are taken out with the next declaration.
- **TOSS-RT-15**: If the answer is an `error` frame with the same `id`, the declaration was refused as a whole and the server kept the previous set. hoga restores its own set to match, by taking out the subscriptions that were waiting, and returns the error: `too-many-topics` and `too-many` are `InvalidRequest`, `rate-limit-exceeded` is `RateLimited`, another code is `Other`.
- **TOSS-RT-16**: A subscription that would make the set larger than 100 items is an `InvalidRequest` error and nothing is sent.
- **TOSS-RT-17**: Declarations are sent at least 200 ms apart (the limit is 5 a second). A declaration waits for the acknowledgement of the previous one; calls made meanwhile are merged into the next declaration and answered by its acknowledgement.
- **TOSS-RT-18**: If no answer to a declaration arrives within 10 seconds, the connection is treated as lost (TRANSPORT-RT-6) and the calls waiting on it return a `Transport` error.
- **TOSS-RT-19**: Dropping a subscription takes its items out of the set, unless another subscription uses them, and a declaration without them follows (TOSS-RT-17). Nobody waits for its acknowledgement.
- **TOSS-RT-20**: Dropping the future of a subscribing call before it returns leaves the set as if the subscription had been made and dropped.
- **TOSS-RT-21**: While the connection is down, a subscribing call returns a `Transport` error at once (TRANSPORT-RT-8).
- **TOSS-RT-22**: `orders(account)` sends nothing. `order_updates` subscribes `personal:order` for that account. Two subscriptions to the same account each receive every event.

### Receiving

- **TOSS-RT-30**: A text frame is read as a JSON object and told apart by `type`: `subscriptions`, `message`, `error` and `pong`. A frame of another type, a frame that is not a JSON object and a binary frame are counted and skipped; they do not end the connection.
- **TOSS-RT-31**: A `message` is routed by `topic`, which is the type, a colon and the code. A topic nobody is subscribed to is skipped.
- **TOSS-RT-32**: A trade becomes a `Trade`: `symbol` from the topic, `source` `Consolidated`, `time` from `timestamp`, `price` and `quantity` from `price` and `volume`. `venue`, `side`, `change`, `change_rate`, `volume` and `turnover` are `None` (ADR-0022): the frame has no running totals, and frames can be dropped, so they cannot be summed.
- **TOSS-RT-33**: An order book becomes an `OrderBook` with the rules of TOSS-BOOK-5~9. Each frame is a whole book, not a change.
- **TOSS-RT-34**: A `data` that cannot be read as its type is not delivered. Each subscription of the topic receives `Gap::Unreadable` with the number skipped since its last update, before its next update.
- **TOSS-RT-35**: Updates of one topic are delivered in the order received.
- **TOSS-RT-36**: An `error` frame without an `id` concerns the connection. `auth-revoked` and `server-shutdown` are a loss of the connection (TOSS-RT-50); any other code is recorded as a `tracing` warning with the code and without the message.
- **TOSS-RT-37**: An acknowledgement or error whose `id` hoga is not waiting for is skipped.
- **TOSS-RT-38**: Nothing of a frame is logged, apart from the codes of TOSS-RT-36 (ADR-0011).
- **TOSS-RT-39**: A slow consumer is handled per subscription as [core-realtime](core-realtime.md) says (`WhenFull`). With `WhenFull::Wait` on an order subscription, a consumer that stops reading stops the reading of the socket, and the server closes a connection whose reader is blocked for two seconds.

### Keeping the connection

- **TOSS-RT-40**: hoga sends the text frame `PING` 60 seconds after the last frame it sent, whatever it has received (the timer hook of TRANSPORT-RT-5). The server closes a connection it has heard nothing from for 180 seconds.
- **TOSS-RT-41**: If no frame of any kind arrives for 150 seconds, the connection is treated as lost (TRANSPORT-RT-4). A healthy connection answers every `PING` with a `pong`, so it is never silent that long.
- **TOSS-RT-42**: A WebSocket ping is answered with a pong, and a close frame or the end of the stream is a loss of the connection.
- **TOSS-RT-43**: The first reconnection attempt is made at once, then after 1 second, doubling up to 30 seconds, without a limit on attempts (TRANSPORT-RT-7).
- **TOSS-RT-44**: A reconnection opens the socket with the client's current token (TOSS-RT-3, 5) and, if the set is not empty, sends one declaration of the whole set and waits for its acknowledgement. Items it rejects are taken out and their subscriptions end with the error of TOSS-RT-14; if that leaves items the server accepted for an ended subscription, a second declaration without them follows before the reconnection counts as made. If the declaration is refused as a whole or not answered, the attempt has failed and another is made (TOSS-RT-43).
- **TOSS-RT-45**: After a reconnection every subscription receives `Gap::Reconnected` before its next update.
- **TOSS-RT-46**: An opening refused with 403 ends the connection for good (`Break::Fatal`): the address is not allowed, and trying again does not change that. Every subscription ends with that error.

### The token

- **TOSS-RT-50**: When the server sends `auth-revoked`, the token the connection was opened with is no longer valid. hoga reports that token as rejected (TOSS-AUTH-50), which leaves a newer token in place, and reconnects (TOSS-RT-44).
- **TOSS-RT-51**: This is what happens when the client itself refreshes its token (TRANSPORT-AUTH-30): the realtime connection is closed by the server and reopened with the new token, once a day with the default margin.
- **TOSS-RT-52**: hoga does not issue a token for the realtime connection on its own schedule. It uses the token the client has.
- **TOSS-RT-53**: `server-shutdown` is a loss of the connection without a rejected token.

### Order events

- **TOSS-RT-60**: An order event is read from `data`: `event` and the snapshot `order`. An order whose `currency` is not `KRW` is skipped without a gap (ADR-0022).
- **TOSS-RT-61**: The fields of `OrderUpdate` that do not depend on the event:

  | Field | Value |
  |---|---|
  | `order_number` | `order.orderId` |
  | `original` | `None` |
  | `symbol`, `side`, `order_quantity` | `order.symbol`, `order.side`, `order.quantity` |
  | `time` | `None`: the event has no time of its own |
  | `account`, `branch` | `None` |
  | `open_quantity` | `order.quantity` minus the filled quantity for the statuses `PENDING`, `PARTIAL_FILLED`, `PENDING_CANCEL` and `PENDING_REPLACE`; zero otherwise |
  | `filled_quantity` | `order.execution.filledQuantity` |

- **TOSS-RT-62**: The event decides `kind` and `event`.

  | `event` | `kind` | `OrderEvent` |
  |---|---|---|
  | `PENDING` | `New` | `Accepted` with the order's quantity and price |
  | `PARTIAL_FILL`, `FILL` | `New` | `Filled` (TOSS-RT-64) |
  | `CANCELING` | `Cancel` | `Accepted` with the open quantity, no price |
  | `CANCELED` | `Cancel` | `Confirmed` with the quantity that was not filled, no price |
  | `REPLACING` | `Amend` | `Accepted` with the open quantity and the order's price |
  | `REPLACED` | `Amend` | `Confirmed` with the quantity that was not filled and the order's price |
  | `REJECTED` | `New` | `Rejected` |
  | `CANCEL_REJECTED` | `Cancel` | `Rejected` |
  | `REPLACE_REJECTED` | `Amend` | `Rejected` |

- **TOSS-RT-63**: An `event` this version does not know is counted as unreadable (TOSS-RT-34); the broker says its values may grow.
- **TOSS-RT-64**: hoga keeps, for each order ID seen on the connection, the filled quantity and the filled amount of its last snapshot. A fill event reports the quantity filled since then and, as its price, the amount filled since then divided by that quantity (ADR-0022). An order not seen before starts from zero.
- **TOSS-RT-65**: If the filled quantity did not grow, no `Filled` is delivered and the totals are kept. If the amount is missing or the division does not give a price that is exact to the won, the price is the snapshot's average fill price, and if that is missing too the event is counted as unreadable. A snapshot with nothing filled counts as an amount of zero, whether or not it has one.
- **TOSS-RT-66**: The totals of an order are forgotten when it reaches a status that ends it (`FILLED`, `CANCELED`, `REJECTED`, `REPLACED`), and all of them when the connection is lost. After a reconnection a fill is therefore reported from zero again for an order hoga had seen; the `Gap::Reconnected` before it says that events were missed, and `filled_quantity` is the total.
- **TOSS-RT-67**: Every snapshot of an order updates the kept totals, whatever its event.
- **TOSS-RT-68**: At most 10,000 orders are remembered per connection. Beyond that the oldest is forgotten, and a later fill of it is reported from zero.
- **TOSS-RT-69**: Events of an account are delivered to every subscription of that account in the order received. The server does not drop order events while the connection lasts.
- **TOSS-RT-70**: Orders placed through the app are reported too; the events are the account's.

## Errors

| Situation | Classification |
|---|---|
| A source, symbol or address outside the scope | `Unsupported` / `Configuration`, nothing sent |
| More than 100 items | `InvalidRequest`, nothing sent |
| An item the server rejected | `NotFound` or `InvalidRequest`, with the broker's code |
| The opening was refused | `Auth` (401, 403), `Transport` (503) |
| The connection is down | `Transport` |

## Edge cases

- **Missed order events**: Events of the time the connection was down are not sent again. After `Gap::Reconnected`, read the orders with `TossAccount::orders`.
- **Two programs, one client**: A token issued by the other program closes this connection (`auth-revoked`). With a shared token store hoga finds the new token and reconnects; without one, the two programs keep closing each other's connections (TOSS-AUTH edge cases).
- **A crossed book**: See TOSS-BOOK-9.
- **No snapshot on subscribing**: The server sends nothing until the next trade or change. Ask the REST queries for the state at the start.
- **A fill worked out from snapshots**: If the server ever merges two fills into one event, hoga reports one fill with their combined quantity at their average price.

## Verification

A fake WebSocket server tests the opening request and its refusals, the declarations, the acknowledgements and the frames, with the waits of the keepalive, the pace and the limits shortened. The loop itself is tested in `hoga-transport`.

Against the live server, the example `toss_realtime` listens to trades and order books in read-only mode. Order events are observed during the user's order run (ADR-0022).

## Open questions

- Whether a fill event is sent for every fill, and whether `FILL` follows a `PARTIAL_FILL` of the same quantity.
- What the snapshot of `REPLACED` holds, and whether the new order of an amend announces itself with `PENDING`.
- Whether `auth-revoked` is sent at once when a token is replaced.
- Whether the acknowledgement lists items that were already subscribed (TOSS-RT-13 does not depend on it).
