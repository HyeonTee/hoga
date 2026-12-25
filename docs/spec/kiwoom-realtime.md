# Kiwoom realtime

- Status: Draft
- Related ADRs: ADR-0002, ADR-0004, ADR-0005, ADR-0009, ADR-0011, ADR-0012, ADR-0015, ADR-0017
- Related specs: [core-types](core-types.md), [kiwoom-auth](kiwoom-auth.md), [kiwoom-http](kiwoom-http.md), [kiwoom-quote](kiwoom-quote.md), [kiwoom-order-book](kiwoom-order-book.md), [kis-realtime](kis-realtime.md)
- Broker facts: "Realtime" in [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-RT-1~8, 10~19, 20~26, 28~34, 36~38, 40~48, 50, 52~54, 57, 60, 63~69 |
| Not implemented | The balance item, expected trades, market status, the time of an order book |

The numbering follows [kis-realtime](kis-realtime.md): a requirement with the same number covers the same subject at both brokers. KIWOOM-RT-27, 61 and 62 are not used: Kiwoom encrypts nothing beyond TLS and asks for no ID of the customer. KIWOOM-RT-48 and KIWOOM-RT-69 have no counterpart at KIS.

## Scope

Covers:

- The realtime connection of Kiwoom Securities: connecting, logging in with the access token, keeping the connection alive, reconnecting and registering again
- Realtime trades and realtime order books of domestic stocks, from one venue (KRX, NXT) or consolidated
- Order updates: the acceptance, confirmation, fill and rejection of the orders of the account
- What a subscription delivers when data may have been missed, and what happens when its consumer is slow

Does not cover:

- The fee and the tax of an order update. The official description calls them the fee and tax of the day, and whether they add up over several fills has not been measured.
- The time of an order book. The message carries a time of day with no date, as in the REST response ([kiwoom-order-book](kiwoom-order-book.md)).
- The other realtime items (best quote, expected trades, market time, VI, balance), overseas stocks, condition search.

Following ADR-0002, the types here live in `hoga-kiwoom` for now, next to those of `hoga-kis`. `Subscription`, `Update`, `Gap` and `WhenFull` have the same shape at both brokers and move up to `hoga-core` when the common interface is extracted.

## Public API

```rust
impl<M: Mode> Kiwoom<M> {
    /// Starts setting up the realtime connection.
    pub fn realtime(&self) -> RealtimeBuilder;
}

pub struct RealtimeBuilder { /* ... */ }

impl RealtimeBuilder {
    pub fn url(self, url: impl Into<String>) -> Self;
    pub fn buffer(self, capacity: NonZeroUsize) -> Self;   // per subscription, default 1024
    pub fn when_full(self, mode: WhenFull) -> Self;         // default DropOldest
    pub async fn connect(self) -> Result<Realtime>;
}

#[non_exhaustive]
pub enum WhenFull { DropOldest, Wait }

#[derive(Clone)]
pub struct Realtime { /* ... */ }

impl Realtime {
    pub async fn trades(&self, symbols: &[Symbol]) -> Result<Subscription<Trade>>;
    pub async fn trades_on(&self, symbols: &[Symbol], source: impl Into<QuoteSource>) -> Result<Subscription<Trade>>;
    pub async fn order_books(&self, symbols: &[Symbol]) -> Result<Subscription<OrderBook>>;
    pub async fn order_books_on(&self, symbols: &[Symbol], source: impl Into<QuoteSource>) -> Result<Subscription<OrderBook>>;
    pub async fn order_updates(&self) -> Result<Subscription<OrderUpdate>>;
}

/// `Stream<Item = Result<Update<T>>>`. Dropping it unsubscribes.
pub struct Subscription<T> { /* ... */ }

impl<T> Subscription<T> {
    pub async fn next(&mut self) -> Option<Result<Update<T>>>;
}

#[non_exhaustive]
pub enum Update<T> {
    Data(T),
    Gap(Gap),
}

#[non_exhaustive]
pub enum Gap {
    Reconnected,
    Dropped { count: u64 },
    Unreadable { count: u64 },
}

#[non_exhaustive]
pub struct Trade {
    pub symbol: Symbol,
    pub source: QuoteSource,
    pub venue: Venue,             // where this trade happened
    pub time: Timestamp,          // when the trade happened
    pub price: Price,
    pub quantity: Quantity,       // quantity of this trade
    pub side: Option<Side>,       // the side that took the trade
    pub change: PriceChange,      // change from the previous close
    pub change_rate: Percent,
    pub volume: Quantity,         // cumulative volume
    pub turnover: Amount,         // cumulative turnover, to the million won
}

#[non_exhaustive]
pub struct OrderUpdate {
    pub order_number: String,
    pub original: Option<String>, // the order an amend or a cancel targets
    pub kind: OrderKind,          // new, amend, cancel
    pub symbol: Symbol,
    pub side: Side,
    pub order_quantity: Quantity,
    pub open_quantity: Quantity,  // what is still unfilled
    pub time: Timestamp,
    pub event: OrderEvent,
}

#[non_exhaustive]
pub enum OrderEvent {
    Accepted { quantity: Quantity, price: Option<Price> },
    Confirmed { quantity: Quantity, price: Option<Price> },
    Filled { quantity: Quantity, price: Price },
    Rejected,
}
```

`OrderBook` is the type of [kiwoom-order-book](kiwoom-order-book.md), and `Side` and `OrderKind` are those of [kiwoom-order](kiwoom-order.md).

Unlike `hoga-kis`, there is no `allow_plaintext()` step: the connection is encrypted (KIWOOM-RT-2). `Trade` has two fields the `Trade` of `hoga-kis` lacks, `venue` and `side`, because Kiwoom sends them. `OrderUpdate` has no account and no branch, because a key belongs to one account and an order number stands alone; it has `open_quantity` and the event `Confirmed`, which KIS does not send. `order_updates()` takes no ID.

## Requirements

### Setting up and connecting

- **KIWOOM-RT-1**: `realtime()` exists on clients of every mode. It sends nothing. The builder holds what it needs from the client and does not borrow it.
- **KIWOOM-RT-2**: The connection is a WebSocket over TLS, with the same TLS settings as the REST requests (ADR-0012): the server's certificate is checked against the bundled roots, and the check cannot be turned off. `connect()` therefore needs no step that allows an unencrypted connection.
- **KIWOOM-RT-3**: The default address is `wss://mockapi.kiwoom.com:10000/api/dostk/websocket` for paper trading and `wss://api.kiwoom.com:10000/api/dostk/websocket` for live, chosen by the client's mode. `url()` replaces it. The address must be a `wss://` URL with a host, or a `ws://` URL whose host is a loopback address (as in TRANSPORT-HTTP-2), and must carry no user name or password; anything else makes `connect()` return a `Configuration` error. So does an address whose host is the official realtime host of the environment other than the mode's (as in KIWOOM-CLIENT-18). The error does not echo the address.
- **KIWOOM-RT-4**: After the connection is open, `connect()` logs in: it takes the access token from the client, exactly as a REST request does ([kiwoom-auth](kiwoom-auth.md)), and sends the text frame `{"trnm":"LOGIN","token":"<access token>"}`. The login succeeded when a message with `trnm` `LOGIN` and `return_code` 0 arrives; `return_code` is read whether it is a JSON number or a string. If no answer arrives within 10 seconds, the error is `Transport`. An answer whose message carries `CODE=8005` or `CODE=8103` is a token rejection: the token is reported as rejected (KIWOOM-AUTH-50), and `connect()` takes a new token and logs in once more on a new connection; a second token rejection is an `Auth` error, and if no new token can be obtained (TRANSPORT-AUTH-37, for one), that error is returned. Any other answer is an `Other` error that carries the `return_code` and not the message.
- **KIWOOM-RT-5**: `connect()` opens the WebSocket connection within the client's connect timeout. A failure is a `Transport` error. `connect()` returns once the login has succeeded. No subscription is sent yet.
- **KIWOOM-RT-6**: Within one process, one realtime connection can be alive per app key and address. While one is alive, `connect()` for the same key and address returns a `Configuration` error without taking a token or connecting. Kiwoom closes the older connection when a second one logs in with the same app key (KIWOOM-RT-45). Share the connection by cloning `Realtime`.
- **KIWOOM-RT-7**: The access token, the app key and the app secret do not appear in `Debug` output, `tracing` or errors (ADR-0011). The message of a control response is never passed on verbatim; errors carry its code.
- **KIWOOM-RT-8**: The connection is closed and its background task ends when every `Realtime` clone and every `Subscription` has been dropped. There is no close function to call. `Realtime`, `Subscription<T>` and the futures of the methods are `Send`.

### Subscribing

- **KIWOOM-RT-10**: `trades(symbols)` is the same as `trades_on(symbols, Venue::Krx)`, and `order_books(symbols)` the same as `order_books_on(symbols, Venue::Krx)` (ADR-0004).
- **KIWOOM-RT-11**: The realtime type follows the kind: `0B` for trades and `0D` for order books, the same for paper and live. The item follows the symbol and the quote source, as in the REST queries (KIWOOM-QUOTE-4): the code alone for KRX, with `_NX` appended for NXT and `_AL` for consolidated.
- **KIWOOM-RT-12**: A symbol that is not on the Korean market, or a venue or quote source this version does not know, returns an `Unsupported` error without sending anything. An empty `symbols` returns an `InvalidRequest` error. A symbol that appears twice in `symbols` is subscribed once.
- **KIWOOM-RT-13**: One registration message is sent per call, carrying every symbol of the call: a text frame with the JSON `{"trnm":"REG","grp_no":"1","refresh":"1","data":[{"item":[...],"type":["0B"]}]}`. hoga uses the one group `1` and always keeps earlier registrations (`refresh` `1`).
- **KIWOOM-RT-14**: The method returns after Kiwoom has answered the message with `trnm` `REG` and `return_code` 0. A different `return_code` is an error: `105115` and `105118` (limit) are `InvalidRequest`, `105110` (too many requests in a second) is `RateLimited`, and any other code is `Other`, carrying the code but not the message (KIWOOM-RT-7). If no answer arrives within 10 seconds, the error is `Transport`, and the connection counts as lost (KIWOOM-RT-40). An answer carries nothing that names its request, so answers are matched to requests by order (KIWOOM-RT-54).
- **KIWOOM-RT-15**: Kiwoom registers all of a message or none of it, so a call that fails leaves nothing registered and returns no `Subscription`. A call whose future is dropped before it returns is taken back with an unregistration (KIWOOM-RT-19), once the answer it was waiting for has arrived.
- **KIWOOM-RT-16**: One connection carries at most 200 items, counted per symbol and quote source whatever the number of kinds subscribed for it. A call that would exceed the limit returns an `InvalidRequest` error without sending anything.
- **KIWOOM-RT-17**: A kind and item that an alive `Subscription` of this connection already covers cannot be subscribed again; the call returns an `InvalidRequest` error without sending anything. Kiwoom sends each entry once per connection, so two subscriptions could not both receive it.
- **KIWOOM-RT-18**: Kiwoom accepts a registration for a symbol that does not exist and sends no data for it. hoga cannot tell this apart from a symbol that does not trade, so no `NotFound` error is produced.
- **KIWOOM-RT-19**: Dropping a `Subscription` sends an unregistration, `{"trnm":"REMOVE","grp_no":"1","data":[{"item":[...],"type":["0B"]}]}`, for its symbols and frees their places in the limit at once. Nothing waits for the answer. Entries for those symbols that still arrive are discarded. An unregistration that is still waiting for its turn (KIWOOM-RT-54) is dropped for the items a new subscription of the same kind asks for, so that it cannot undo the new registration.

### Receiving

- **KIWOOM-RT-20**: A data message is a text frame holding the JSON `{"trnm":"REAL","data":[{"type","name","item","values":{...}}, ...]}`. Each element of `data` is one entry; a message holds one or more, of any types and items. `values` maps numeric field IDs to strings. A text frame that is not JSON, or a `REAL` message whose `data` cannot be read as such a list, cannot be attributed to a subscription: every subscription receives `Gap::Unreadable` with a count of 1.
- **KIWOOM-RT-21**: A trade entry (`0B`) is read from these values.

  | `Trade` | ID | Meaning and form |
  |---|---|---|
  | time of day of `time` | `20` | `HHmmss` |
  | `price` | `10` | Price with a direction prefix, which is dropped (KIWOOM-QUOTE-12) |
  | `change` | `11` | Signed |
  | `change_rate` | `12` | Signed, in percent |
  | `quantity`, `side` | `15` | Signed quantity: `+` is a trade a buyer took (`Side::Buy`), `-` one a seller took (`Side::Sell`). `quantity` is the number without the sign. A value without a sign gives `side` `None` |
  | `volume` | `13` | Shares |
  | `turnover` | `14` | Millions of won; `turnover` is that number times one million, as for daily candles (KIWOOM-CANDLE-39) |
  | `venue` | `9081` | `KRX` or `NXT`. Any other value makes the entry unreadable |

  The entry carries no date: `time` is the time of day on the date, in Korean time (KST, UTC+9), on which hoga received the entry. A value that is missing or cannot be read makes the entry unreadable (KIWOOM-RT-26). The other values are not read.
- **KIWOOM-RT-22**: An order book entry (`0D`) is read from these values: ask prices 1 to 10 at `41` to `50`, ask quantities at `61` to `70`, bid prices at `51` to `60`, bid quantities at `71` to `80`, the total ask quantity at `121` and the total bid quantity at `125`. Prices carry a direction prefix, which is dropped. Levels are in the order of their numbers, and a level whose price is 0 is left out, as in KIWOOM-BOOK-11 and KIWOOM-BOOK-12; its values must still be readable.
- **KIWOOM-RT-23**: `source` is the quote source of the subscription, and `symbol` is the subscribed symbol whose item equals the entry's `item`. Values are converted from the text straight to decimal types (ADR-0005). A value may begin with a space where a sign would be (`" 0"`); the space is ignored.
- **KIWOOM-RT-24**: Entries are delivered to the subscription that covers their type and item, in the order received. An entry for which no subscription is alive, or of a type hoga does not read, is discarded, without a gap.
- **KIWOOM-RT-25**: The item of a `Subscription<T>` is `Result<Update<T>>`. `Update::Data` carries one entry. `Update::Gap` says that entries may be missing between the items before and after it, and why. An `Err` item means the subscription has ended; the next item is `None`.
- **KIWOOM-RT-26**: An entry that cannot be read (a missing value, a value that is not a number, a time that does not exist) is not delivered. The subscription its type and item point at receives `Gap::Unreadable` with the number of such entries (not of messages); consecutive ones are merged into one item. A `tracing` warning names the type, not the value.
- **KIWOOM-RT-28**: Every other text frame is a control message, told apart by `trnm`. `PING` is answered by sending the same text back. `REG` and `REMOVE` answer a registration or unregistration (KIWOOM-RT-14). `SYSTEM` is a notice from the server (KIWOOM-RT-45, KIWOOM-RT-48). A control message that is not understood is ignored with a `tracing` warning.
- **KIWOOM-RT-29**: A WebSocket ping frame is answered with a pong frame. Binary frames are ignored.

### Slow consumers

- **KIWOOM-RT-30**: Each subscription has its own buffer of `buffer` entries (default 1024). `buffer` takes a `NonZeroUsize`, so a buffer of 0 cannot be written. `buffer` and `when_full` are settings of the connection and apply to every subscription made from it.
- **KIWOOM-RT-31**: With `WhenFull::DropOldest` (the default), an entry that arrives while the buffer is full replaces the oldest entry in it. The consumer then receives `Gap::Dropped` with the number of entries dropped, placed where the dropped entries were, before the entries that follow them.
- **KIWOOM-RT-32**: A `Gap` item never takes a place away from an entry and is never dropped. Consecutive gaps of the same kind are merged into one item: counts are added, and several `Gap::Reconnected` in a row become one.
- **KIWOOM-RT-33**: A slow consumer under `DropOldest` does not delay the other subscriptions or the keepalive.
- **KIWOOM-RT-34**: With `WhenFull::Wait`, an entry that arrives while the buffer is full waits for the consumer, and nothing is dropped. The connection is shared, so while it waits no other subscription receives anything, `PING` is not answered, and Kiwoom closes the connection after 40 seconds without an answer.
- **KIWOOM-RT-36**: Dropping a `Subscription` whose buffer is full releases a connection that was waiting on it.
- **KIWOOM-RT-37**: `Subscription<T>` implements `Stream` (ADR-0017) and is `Unpin`. `next()` gives the same items without importing a stream extension trait.
- **KIWOOM-RT-38**: `Update<T>`, `Gap` and `Trade` are `Clone`, `Debug`, `PartialEq` and `Eq`, and are `#[non_exhaustive]`. `WhenFull` is `Clone`, `Copy`, `Debug`, `PartialEq` and `Eq`.

### Keeping the connection

- **KIWOOM-RT-40**: The connection is lost when the socket reports an error or the end of the stream, when Kiwoom sends a close frame, or when no frame at all has arrived for 30 seconds. Kiwoom sends `PING` every 10 seconds, with or without data.
- **KIWOOM-RT-41**: After a loss, hoga reconnects by itself. The first attempt is made at once; after a failed attempt the wait is 1 second, doubling up to 30 seconds, with up to 50% added at random (CORE-RETRY-3). Attempts continue until the connection is back or everything that uses it has been dropped.
- **KIWOOM-RT-42**: On the new connection hoga logs in (KIWOOM-RT-4, with the token the client holds then) and registers every alive subscription again in one `REG` message, with one `data` element per subscription in the order they were made. When the answer has arrived, each subscription receives `Gap::Reconnected`. Entries are not replayed; what was sent while the connection was down is lost.
- **KIWOOM-RT-43**: If Kiwoom refuses the registration after a reconnection with `105110`, the attempt has failed and another is made (KIWOOM-RT-41). With any other code the subscriptions end with an `Err` item of the kind of KIWOOM-RT-14; the connection itself stays usable for new subscriptions.
- **KIWOOM-RT-44**: If the login of a reconnect attempt is a token rejection (KIWOOM-RT-4), the token is reported as rejected, at most once per attempt, and the next attempt, made after the wait of KIWOOM-RT-41, logs in with the token the client holds then. Any other failure to log in is a failed attempt.
- **KIWOOM-RT-45**: If Kiwoom sends a `SYSTEM` message with the code `R10001`, another connection has logged in with the same app key and this one is being closed. Every subscription ends with a `Configuration` error, the calls waiting to subscribe fail with it, and hoga does not reconnect; fighting over the connection would break both programs. Later calls on the `Realtime` return the same error.
- **KIWOOM-RT-46**: A call to subscribe made while hoga is waiting to reconnect fails at once with a `Transport` error. It is not queued behind a connection that may stay down.
- **KIWOOM-RT-47**: Losses, reconnect attempts and registrations are recorded in `tracing`, without the access token.
- **KIWOOM-RT-48**: A `SYSTEM` message with any other code, such as `R10002` (the keepalive was not answered), is recorded as a `tracing` warning with its code. The close frame that follows it is a loss like any other (KIWOOM-RT-40).

### Types

- **KIWOOM-RT-50**: `RealtimeBuilder` and `Realtime` are `Debug`; the output shows the address and the number of items subscribed and no secret.
- **KIWOOM-RT-52**: The connection uses the access token only to log in. What Kiwoom does to an open connection when its token expires or is replaced has not been measured; if it closes the connection, that is a loss like any other, and the reconnection logs in with the client's current token.
- **KIWOOM-RT-53**: Must be called from within a tokio runtime; otherwise `connect()` returns a `Configuration` error.
- **KIWOOM-RT-54**: Registration messages are sent one at a time, each after the answer to the one before it, and at least 250 ms after it was sent. Unregistration messages are sent at least 250 ms apart; they wait in a queue without holding up the delivery of data. Kiwoom refuses more than five requests of one kind in a second.
- **KIWOOM-RT-57**: After the `Err` item of KIWOOM-RT-25 or after the connection has ended for good, `next()` returns `None` every time.

### Order updates

- **KIWOOM-RT-60**: `order_updates()` registers the type `00` with the one item `""`, with the message of KIWOOM-RT-13 and the rules of KIWOOM-RT-14, 15 and 19. Kiwoom then sends the updates of every order of the account the key belongs to, whatever program placed it. The registration does not count towards the limit of KIWOOM-RT-16 (measured). A connection carries one subscription to order updates; a second call while the first is alive returns an `InvalidRequest` error without sending anything.
- **KIWOOM-RT-63**: An order update entry (`00`) is read from these values. The entry goes to the subscription whatever its `item` says.

  | ID | Field | Meaning |
  |---|---|---|
  | `9203` | `order_number` | 1 to 20 digits, kept as written, leading zeros included |
  | `904` | `original` | The number of the order targeted. Only zeros means there is none (`None`) |
  | `905` | `kind` | The text contains `정정` for an amend and `취소` for a cancel; otherwise it is a new order and must contain `매수` or `매도` |
  | `9001` | `symbol` | The symbol code, without a venue suffix |
  | `907` | `side` | `1` sell, `2` buy. Any other value is unreadable |
  | `900` | `order_quantity` | The quantity of the order |
  | `902` | `open_quantity` | The quantity still unfilled |
  | `908` | `time` | `HHmmss` (KIWOOM-RT-65) |
  | `913` | `event` | KIWOOM-RT-64 |

- **KIWOOM-RT-64**: `event` follows `913`. `접수` is `Accepted` and `확인` is `Confirmed`, both with the quantity at `900` and the price at `901`, where a price of 0 (a market order, a cancel) or a `906` of `시장가` is `None`. `체결` is `Filled`, with the price at `914` and the quantity at `915`, whose official names (`단위체결가`, `단위체결량`) say they are of the single fill; a fill without a price is unreadable. `거부` is `Rejected`; this value comes from the official description and has not been measured. Any other value, including the `취소` the official description lists without saying when it is sent, is unreadable, so the subscription receives `Gap::Unreadable`.
- **KIWOOM-RT-65**: The entry carries no date. `time` is the time of day at `908` on the date, in Korean time, on which hoga received the entry.
- **KIWOOM-RT-66**: Every entry of the type goes to the one subscription, in the order received. hoga leaves none out and merges none.
- **KIWOOM-RT-67**: `OrderUpdate` and `OrderEvent` are `Clone`, `Debug`, `PartialEq`, `Eq` and `#[non_exhaustive]`. The account number at `9201` is not read, so it appears in no output (ADR-0011).
- **KIWOOM-RT-68**: After a reconnection the subscription to order updates is registered again with the others in the one message of KIWOOM-RT-42 and receives `Gap::Reconnected`. Updates sent while the connection was down are lost; the state of open orders is found with `orders()`.
- **KIWOOM-RT-69**: When an amend or a cancel takes effect, Kiwoom sends the order it targeted once more, with its last status and its own time unchanged and an open quantity of 0. hoga delivers it as it is: an `Accepted` or `Confirmed` with an `open_quantity` of 0 means that nothing is left of that order, not that it was accepted again.

## Errors

| Situation | Classification |
|---|---|
| Address that is neither `wss://` nor loopback `ws://`, or that belongs to the other environment; a connection of the same key is already alive in this process; another program logged in with the app key; called outside a tokio runtime | `Configuration` |
| The token cannot be obtained | Classification of [kiwoom-auth](kiwoom-auth.md) |
| The token is rejected at login twice in a row | `Auth` |
| Could not connect; no answer to the login or to a registration within 10 seconds; subscribing while the connection is down | `Transport` |
| Empty symbol list; over the 200-item limit; already subscribed, order updates included | `InvalidRequest` |
| Registration refused for too many requests in a second | `RateLimited` |
| Symbol not on the Korean market, unknown venue | `Unsupported` |
| Login or registration refused with another code | `Other`, with the code |

## Edge cases

- **Several entries in one message**: One message carried up to five entries of different types and items (measured). Each becomes its own item, in its own subscription.
- **A symbol that does not exist**: The registration succeeds and stays silent (KIWOOM-RT-18). It takes a place in the limit.
- **A consolidated subscription**: Its trades come from both venues, each with its own `venue`, and `volume` and `turnover` are summed over both. `source` stays `Consolidated`.
- **Two programs with one app key**: The one that logs in later takes the connection (KIWOOM-RT-45). The same holds for a second process of the same program.
- **Missed data after a reconnect**: hoga does not fetch what was missed. After `Gap::Reconnected`, a consumer that keeps state fetches the current quote or order book itself.
- **`Wait` and the keepalive**: A consumer that stops reading under `Wait` stalls the connection; Kiwoom then closes it, and the reconnection waits behind the same consumer.
- **A trade just after midnight**: The date of `time` is the date of arrival. An entry stamped late on one day and received after midnight would get the next day's date; Korean markets are closed then.

- **The updates of one amend**: Three entries in one message: the amend `Accepted`, the amend `Confirmed`, then the original order with an open quantity of 0 (KIWOOM-RT-69). A cancel gives the same three.
- **An order placed elsewhere**: Orders from other programs or from Kiwoom's own apps arrive too, as far as they belong to the account of the key.
- **Fills and the REST answer**: The update of an order can arrive before the answer to the request that placed it. A consumer that matches updates to its own orders must allow for a number it does not know yet.

## Verification

A fake WebSocket server in the tests plays the server's side: it records the messages it receives and sends scripted answers and data. The fixtures are messages measured on the paper server on 2026-12-23 and 2026-12-24, reduced to their shape. Against the real paper server, the `kiwoom_realtime` example is used.

Requirements verified by code review: KIWOOM-RT-2, 18, 52. KIWOOM-RT-2 is the TLS configuration shared with the REST client, which a test server on a loopback address does not exercise. KIWOOM-RT-18 is the broker's behaviour and leaves hoga nothing to do, and KIWOOM-RT-52 is the absence of a code path.

## Open questions

- The order update of a partial fill (whether `915` is the quantity of that fill, as its official name says), of a rejection, of an order on NXT or with SOR, and when the status `취소` is sent.
- The balance item (`04`) has been measured and is not offered yet: `Kiwoom::portfolio` answers the same question, and no use for the pushed form has come up.
- Whether the live server has the same limits (200 items, five requests a second), the same one-connection rule and the same messages. Nothing here has been measured on the live server.
- What happens to an open connection when its token expires or is replaced by a newer one.
- Whether a trade in a call auction carries a sign in its quantity. All 588 trades measured, in continuous trading, did.
- Whether the registrations of one item are counted once per item on the live server too, and whether hoga should use further groups to carry more than 200 items.
