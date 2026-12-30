# KIS realtime

- Status: Draft
- Related ADRs: ADR-0002, ADR-0004, ADR-0005, ADR-0009, ADR-0011, ADR-0012, ADR-0015, ADR-0017
- Related specs: [core-types](core-types.md), [core-realtime](core-realtime.md), [kis-auth](kis-auth.md), [kis-quote](kis-quote.md), [kis-order-book](kis-order-book.md)
- Broker facts: "Realtime" in [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-RT-1~8, 10~19, 20~29, 30, 33, 34, 36, 38, 40~47, 50, 52~54, 57, 60~68 |
| Moved | KIS-RT-31, 32, 37 → the same numbers of CORE-RT in [core-realtime](core-realtime.md) |
| Not implemented | Expected trades, market status, the side of a trade, the time of an order book |

## Scope

Covers:

- The realtime connection of Korea Investment & Securities (KIS): issuing the connection key, connecting, keeping the connection alive, reconnecting and resubscribing
- Realtime trades and realtime order books of domestic stocks, from one venue (KRX, NXT) or consolidated
- Realtime order updates: the acceptances, fills and rejections of the orders of one HTS ID
- What a subscription delivers when data may have been missed, and what happens when its consumer is slow

Does not cover:

- The side that initiated a trade. The field exists (`CCLD_DVSN`) but the meaning of its values has not been verified.
- The time of an order book. The record carries a time of day with no date, as in the REST response ([kis-order-book](kis-order-book.md)).
- Overseas stocks, derivatives, expected trades, market status.

Following ADR-0002, the types here live in `hoga-kis` for now. Once a second broker is implemented, the overlapping parts move up to `hoga-core`.

## Public API

```rust
impl<M: Mode> Kis<M> {
    /// Starts setting up the realtime connection.
    pub fn realtime(&self) -> RealtimeBuilder<NoPlaintext>;
}

pub struct RealtimeBuilder<P> { /* ... */ }

impl RealtimeBuilder<NoPlaintext> {
    /// Allows the unencrypted connection, the only kind KIS offers.
    pub fn allow_plaintext(self) -> RealtimeBuilder<PlaintextAllowed>;
}

impl<P> RealtimeBuilder<P> {
    pub fn url(self, url: impl Into<String>) -> Self;
    pub fn buffer(self, capacity: NonZeroUsize) -> Self;   // per subscription, default 1024
    pub fn when_full(self, mode: WhenFull) -> Self;         // default DropOldest
}

impl RealtimeBuilder<PlaintextAllowed> {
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
    pub fn orders(&self, hts_id: &str) -> Result<KisOrders>;
}

#[derive(Clone)]
pub struct KisOrders { /* the connection and the HTS ID */ }

impl KisOrders {
    pub async fn order_updates(&self) -> Result<Subscription<OrderUpdate>>;
}

// `OrderUpdate` and `OrderEvent` are defined in hoga-core (core-order) and re-exported.
// From KIS, `account` and `branch` are always Some, `open_quantity` is always None, and the
// event `Confirmed` does not occur.

// `Subscription`, `Update`, `Gap` and `WhenFull` are those of hoga-core (core-realtime),
// re-exported.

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

// Defined in hoga-core (core-market) and re-exported.
#[non_exhaustive]
pub struct Trade {
    pub symbol: Symbol,
    pub source: QuoteSource,
    pub venue: Option<Venue>,     // always None: KIS does not say
    pub time: Timestamp,          // when the trade happened
    pub price: Price,
    pub quantity: Quantity,       // quantity of this trade
    pub side: Option<Side>,       // always None: KIS does not say
    pub change: Option<PriceChange>, // change from the previous close
    pub change_rate: Option<Percent>,
    pub volume: Option<Quantity>, // cumulative volume
    pub turnover: Option<Amount>, // cumulative turnover
}
```

`OrderBook` is the type of [kis-order-book](kis-order-book.md).

A field that is an `Option` in the common type only because another broker does not give it is always `Some` here, unless a requirement below says otherwise.

## Requirements

### Setting up and connecting

- **KIS-RT-1**: `realtime()` exists on clients of every mode. It sends nothing. The builder holds what it needs from the client and does not borrow it.
- **KIS-RT-2**: `connect()` exists only on a builder on which `allow_plaintext()` was called. Code that calls `connect()` without it does not compile (ADR-0012). KIS offers its realtime connection only as `ws://`, so the connection key and all realtime data travel unencrypted.
- **KIS-RT-3**: The default address is `ws://ops.koreainvestment.com:31000` for paper trading and `ws://ops.koreainvestment.com:21000` for live, chosen by the client's mode. `url()` replaces it. The address must be a `ws://` URL with a host; anything else, including `wss://`, makes `connect()` return a `Configuration` error. The error does not echo the address.
- **KIS-RT-4**: `connect()` issues a connection key with `POST /oauth2/Approval` on the client's REST address, with a JSON body of `grant_type` (`client_credentials`), `appkey` and `secretkey`. The request passes through the client's rate limiter with the priority of token issuance (ADR-0009) and is sent once; it is not retried. A response without a readable `approval_key` is a `Decode` error, and a rejection is classified as for token issuance ([kis-auth](kis-auth.md)).
- **KIS-RT-5**: `connect()` then opens the WebSocket connection, within the client's connect timeout. A failure is a `Transport` error. `connect()` returns once the connection is open. No subscription is sent yet.
- **KIS-RT-6**: Within one process, one realtime connection can be alive per app key and address. While one is alive, `connect()` for the same key and address returns a `Configuration` error without issuing a key or connecting. KIS closes a second connection of the same app key. Share the connection by cloning `Realtime`.
- **KIS-RT-7**: The connection key, the app key and the app secret do not appear in `Debug` output, `tracing` or errors (ADR-0011). The message of a control response is never passed on verbatim, because KIS repeats the connection key in the message that rejects it.
- **KIS-RT-8**: The connection is closed and its background task ends when every `Realtime` clone and every `Subscription` has been dropped. There is no close function to call. `Realtime`, `Subscription<T>` and the futures of the methods are `Send`.

### Subscribing

- **KIS-RT-10**: `trades(symbols)` is the same as `trades_on(symbols, Venue::Krx)`, and `order_books(symbols)` the same as `order_books_on(symbols, Venue::Krx)` (ADR-0004).
- **KIS-RT-11**: The `tr_id` follows the kind and the quote source, and is the same for paper and live.

  | | KRX | NXT | Consolidated |
  |---|---|---|---|
  | Trades | `H0STCNT0` | `H0NXCNT0` | `H0UNCNT0` |
  | Order book | `H0STASP0` | `H0NXASP0` | `H0UNASP0` |

- **KIS-RT-12**: A symbol that is not on the Korean market, or a venue or quote source this version does not know, returns an `Unsupported` error without sending anything. An empty `symbols` returns an `InvalidRequest` error. A symbol that appears twice in `symbols` is subscribed once.
- **KIS-RT-13**: One subscription message is sent per symbol: a text frame with the JSON `{"header": {"approval_key", "custtype": "P", "tr_type": "1", "content-type": "utf-8"}, "body": {"input": {"tr_id", "tr_key"}}}`, where `tr_key` is the symbol code.
- **KIS-RT-14**: The method returns after KIS has answered every one of its subscription messages with `OPSP0000`. A different answer is an error: `OPSP0008` (limit) is `InvalidRequest`, and any other code is `Other`, carrying the code but not the message (KIS-RT-7). If no answer arrives within 10 seconds, the error is `Transport`, and the connection counts as lost (KIS-RT-40).
- **KIS-RT-15**: When subscribing fails partway, the symbols of this call that were already subscribed are unsubscribed again, and no `Subscription` is returned. A call whose future is dropped before it returns is taken back the same way, once the answer it was waiting for has arrived.
- **KIS-RT-16**: One connection carries at most 41 subscriptions, counted per `tr_id` and symbol across all kinds. A call that would exceed the limit returns an `InvalidRequest` error without sending anything.
- **KIS-RT-17**: A `tr_id` and symbol that an alive `Subscription` of this connection already covers cannot be subscribed again; the call returns an `InvalidRequest` error without sending anything. KIS sends each record once per connection, so two subscriptions could not both receive it.
- **KIS-RT-18**: KIS accepts a subscription for a symbol that does not exist and sends no data for it. hoga cannot tell this apart from a symbol that does not trade, so no `NotFound` error is produced.
- **KIS-RT-19**: Dropping a `Subscription` sends an unsubscribe message (`tr_type` `2`) for each of its symbols and frees their places in the limit. Nothing waits for the answer. Records for those symbols that still arrive are discarded.

### Receiving

- **KIS-RT-20**: A data message is a text frame of four parts separated by `|`: the encryption flag, the `tr_id`, the number of records in decimal, and the fields separated by `^`. The fields are divided evenly among the records. A message that does not have this shape, whose count is 0, or whose fields do not divide evenly, counts as one unreadable record (KIS-RT-26).
- **KIS-RT-21**: A trade record is read by position.

  | `Trade` | Position (from 0) | Field |
  |---|---|---|
  | `symbol` | 0 | `MKSC_SHRN_ISCD` |
  | time of day of `time` | 1 | `STCK_CNTG_HOUR` (`HHMMSS`) |
  | `price` | 2 | `STCK_PRPR` |
  | `change` | 4 | `PRDY_VRSS` |
  | `change_rate` | 5 | `PRDY_CTRT` |
  | `quantity` | 12 | `CNTG_VOL` |
  | `volume` | 13 | `ACML_VOL` |
  | `turnover` | 14 | `ACML_TR_PBMN` |
  | date of `time` | 33 | `BSOP_DATE` (`YYYYMMDD`) |

  `time` is the date and the time of day read as Korean time (KST, UTC+9). A record must have at least 34 fields.
- **KIS-RT-22**: An order book record is read by position: the symbol at 0, ask prices 1 to 10 at 3 to 12, bid prices at 13 to 22, ask quantities at 23 to 32, bid quantities at 33 to 42, the total ask quantity at 43 and the total bid quantity at 44. A record must have at least 45 fields. Levels are in the order received, and a level with a price of 0 is left out, as in KIS-BOOK-11 and KIS-BOOK-12.
- **KIS-RT-23**: `source` is the quote source of the subscription, and `symbol` is the subscribed symbol whose code equals the record's code. Values are converted from the text straight to decimal types (ADR-0005).
- **KIS-RT-24**: Records are delivered to the subscription that covers their `tr_id` and symbol, in the order received. A record for which no subscription is alive is discarded, without a gap.
- **KIS-RT-25**: The item of a `Subscription<T>` is `Result<Update<T>>`. `Update::Data` carries one record. `Update::Gap` says that records may be missing between the items before and after it, and why. An `Err` item means the subscription has ended; the next item is `None`.
- **KIS-RT-26**: A record that cannot be read (too few fields, a value that is not a number, a date or time that does not exist) is not delivered. The subscription its `tr_id` and symbol point at receives `Gap::Unreadable` with the number of such records (not of messages); consecutive ones are merged into one item. If the symbol cannot be read either, every subscription of that `tr_id` receives it. A `tracing` warning names the `tr_id` and the position, not the value.
- **KIS-RT-27**: A message whose encryption flag is not `0` is decrypted with the key of the subscription it belongs to (KIS-RT-62). If there is no such key, as for every market data message, its records are counted as unreadable.
- **KIS-RT-28**: A control message is a text frame holding JSON. One whose `header.tr_id` is `PINGPONG` is answered by sending the same text back. Other control messages answer a subscription or unsubscription (KIS-RT-14). A control message that is not understood is ignored with a `tracing` warning.
- **KIS-RT-29**: A WebSocket ping frame is answered with a pong frame. Binary frames are ignored.

### Slow consumers

- **KIS-RT-30**: Each subscription has its own buffer of `buffer` records (default 1024). `buffer` takes a `NonZeroUsize`, so a buffer of 0 cannot be written. `buffer` and `when_full` are settings of the connection and apply to every subscription made from it. What the buffer does when it is full, how gaps are placed and merged, and how a subscription is read are CORE-RT-30 to 43 in [core-realtime](core-realtime.md).
- **KIS-RT-33**: A slow consumer under `DropOldest` does not delay the other subscriptions or the keepalive.
- **KIS-RT-34**: With `WhenFull::Wait`, a record that arrives while the buffer is full waits for the consumer, and nothing is dropped. The connection is shared, so while it waits no other subscription receives anything, `PINGPONG` is not answered, and KIS may close the connection.
- **KIS-RT-36**: Dropping a `Subscription` whose buffer is full releases a connection that was waiting on it.
- **KIS-RT-38**: `Update<T>`, `Gap` and `Trade` are `Clone`, `Debug`, `PartialEq` and `Eq`, and are `#[non_exhaustive]`. `WhenFull` is `Clone`, `Copy`, `Debug`, `PartialEq` and `Eq`.

### Keeping the connection

The order of events here (commands, frames, the loss, the wait between attempts, the end) is that of the loop the broker crates share ([transport-realtime](transport-realtime.md)). These requirements state what a user of this broker sees.

- **KIS-RT-40**: The connection is lost when the socket reports an error or the end of the stream, when KIS sends a close frame, or when no frame at all has arrived for 30 seconds. KIS sends `PINGPONG` about every 10 seconds on a connection with no data.
- **KIS-RT-41**: After a loss, hoga reconnects by itself. The first attempt is made at once; after a failed attempt the wait is 1 second, doubling up to 30 seconds, with up to 50% added at random (CORE-RETRY-3). Attempts continue until the connection is back or everything that uses it has been dropped.
- **KIS-RT-42**: On the new connection every alive subscription is subscribed again, in the order they were made. When the answers of a subscription have all arrived, it receives `Gap::Reconnected`. Records are not replayed; what was sent while the connection was down is lost.
- **KIS-RT-43**: A subscription whose resubscription KIS refuses ends with an `Err` item of the kind of KIS-RT-14. The other subscriptions continue.
- **KIS-RT-44**: The connection key is kept and used again when reconnecting. If KIS rejects it (`OPSP0011`), a new key is issued (KIS-RT-4), at most once per reconnect attempt, and the next attempt, made after the wait of KIS-RT-41, uses it.
- **KIS-RT-45**: If KIS answers that the app key is already in use (`OPSP8996`), another program holds the connection. Every subscription ends with a `Configuration` error, the calls waiting to subscribe fail with it, and hoga does not reconnect; fighting over the connection would break both programs. Later calls on the `Realtime` return the same error.
- **KIS-RT-46**: A call to subscribe made while hoga is waiting to reconnect fails at once with a `Transport` error. It is not queued behind a connection that may stay down.
- **KIS-RT-47**: Losses, reconnect attempts and resubscriptions are recorded in `tracing`, without the connection key.

### Types

- **KIS-RT-50**: `RealtimeBuilder` and `Realtime` are `Debug`; the output shows the address and the number of subscriptions and no secret.
- **KIS-RT-52**: The realtime connection does not use the access token. A client whose token has expired can still connect.
- **KIS-RT-53**: Must be called from within a tokio runtime; otherwise `connect()` returns a `Configuration` error.
- **KIS-RT-54**: Subscription messages are sent one at a time, each after the answer to the one before it.
- **KIS-RT-57**: After the `Err` item of KIS-RT-25 or after the connection has ended for good, `next()` returns `None` every time.

### Order updates

- **KIS-RT-60**: `Realtime::orders(hts_id)` returns a `KisOrders`, which holds the connection and the HTS ID and keeps the connection open like a clone of `Realtime`; it sends nothing. `KisOrders::order_updates()` subscribes with the `tr_id` `H0STCNI9` on a paper client and `H0STCNI0` on a live one, and the HTS ID as `tr_key`, with the message of KIS-RT-13 and the rules of KIS-RT-14, 15 and 19. It takes one place in the limit of KIS-RT-16. A connection carries one subscription to order updates; a second call while the first is alive returns an `InvalidRequest` error without sending anything.
- **KIS-RT-61**: The HTS ID is the ID used to log in to KIS, given to `orders` because only this feature needs it, so that the value subscribing takes no argument (ADR-0003). It must be 1 to 32 printable ASCII characters; otherwise `orders` returns an `InvalidRequest` error. If KIS answers that it does not know the ID (`OPSP0017`), the error is `InvalidRequest`; KIS then closes the connection, which is a loss like any other (KIS-RT-40). The HTS ID does not appear in `Debug` output, `tracing` or errors (ADR-0011).
- **KIS-RT-62**: Order updates arrive encrypted. The answer to the subscription carries `output.key` (32 characters) and `output.iv` (16 characters); the body of a data message is the base64 of AES-256-CBC with PKCS#7 padding under that key and IV, the characters used as bytes as they are. The key and IV are those of the latest answer, so they are replaced on every resubscription, and they do not appear in `Debug` output, `tracing` or errors. A message that cannot be decrypted counts as as many unreadable records as it says it holds (KIS-RT-26). Decryption uses the RustCrypto `aes` and `cbc` crates and `base64`, as internal dependencies.
- **KIS-RT-63**: An order update record is read by position.

  | `OrderUpdate` | Position (from 0) |
  |---|---|
  | `account` | 1 (10 digits) |
  | `order_number` | 2 |
  | `original` | 3 (empty when there is none) |
  | `side` | 4: `01` sell, `02` buy |
  | `kind` | 5: `0` new, `1` amend, `2` cancel |
  | `symbol` | 8 |
  | quantity and price of the event | 9, 10 |
  | time of day of `time` | 11 (`HHMMSS`) |
  | rejection flag | 12 |
  | acceptance or fill | 13 |
  | `branch` | 15 |
  | `order_quantity` | 16 |

  A record must have at least 17 fields. The numbers are 1 to 20 digits and are kept as sent, with their leading zeros. A record with any other value at 4 or 5 is unreadable (KIS-RT-26). The account holder's name and the fields after position 16 are not read.
- **KIS-RT-64**: `event` follows positions 12 and 13. `0` and `1` is `Accepted`, with the quantity at 9 and the price at 10, where a price of 0 (a market order, a cancel) is `None`. `0` and `2` is `Filled`, with the quantity and the price of that fill; a fill without a price is unreadable. `1` at 12 is `Rejected`; this value comes from the official description and has not been measured. Any other combination is unreadable.
- **KIS-RT-65**: The record carries no date. `time` is the time of day at 11 on the date, in Korean time, on which hoga received the record.
- **KIS-RT-66**: Every record of the `tr_id` goes to the one subscription, in the order received; order updates are not divided by symbol or account.
- **KIS-RT-67**: `OrderUpdate` and `OrderEvent` are `Clone`, `Debug`, `PartialEq`, `Eq` and `#[non_exhaustive]`. The `Debug` output of `OrderUpdate` shows only the last four digits of the account (ADR-0011). `account`, `branch` and `time` are always `Some`, and `open_quantity` and `filled_quantity` are `None`.
- **KIS-RT-68**: After a reconnection the subscription to order updates is made again like the others (KIS-RT-42), its records are decrypted with the key of the new answer, and it receives `Gap::Reconnected`. Updates sent while the connection was down are lost; the state of open orders is found with `orders()`.

## Errors

| Situation | Classification |
|---|---|
| Address that is not `ws://`; a connection of the same key is already alive in this process; the app key is in use by another program; called outside a tokio runtime | `Configuration` |
| Connection key rejected at issuance | Classification of token issuance in [kis-auth](kis-auth.md) |
| Could not connect; no answer to a subscription within 10 seconds; subscribing while the connection is down | `Transport` |
| Empty symbol list; over the 41-subscription limit; already subscribed; an HTS ID that is malformed or that KIS does not know | `InvalidRequest` |
| Symbol not on the Korean market, unknown venue | `Unsupported` |
| Subscription refused with another code | `Other`, with the code |

## Edge cases

- **Several records in one message**: Trades arrive several to a message (up to 21 seen). Each becomes its own item.
- **A symbol that does not exist**: The subscription succeeds and stays silent (KIS-RT-18). It takes a place in hoga's count of the limit.
- **Outside market hours**: Nothing arrives except `PINGPONG`. That is not a loss of the connection.
- **Missed data after a reconnect**: hoga does not fetch what was missed. After `Gap::Reconnected`, a consumer that keeps state fetches the current quote or order book itself.
- **`Wait` and the keepalive**: A consumer that stops reading under `Wait` stalls the connection; KIS may then close it, and the reconnection waits behind the same consumer.
- **Field layouts per venue**: Positions are the same for KRX, NXT and consolidated in the fields that are read. The number of fields after them differs: an order book record has 63 fields on KRX, 62 on NXT and 66 consolidated.

## Verification

A fake WebSocket server in the tests plays the server's side: it records the messages it receives and sends scripted answers and data. The fixtures are messages measured on the paper server, reduced to their shape. Against the real paper server, the `realtime` example is used.

Requirements verified by code review: KIS-RT-18, 52. KIS-RT-18 is the broker's behaviour and leaves hoga nothing to do, and KIS-RT-52 is the absence of a code path.

## Open questions

- Order updates: how a rejection and a partial fill of a limit order look, whether the live server sends the same 23 fields, and what the fields after position 16 mean.
- The lifetime of the connection key. A key stopped working after a newer one was issued for the same app key (see the broker facts); KIS-RT-44 covers it by issuing a new key when the old one is rejected.
- Whether the live server has the same limit of 41 and the same one-connection rule. Connecting and receiving were verified on the live server on 2026-12-22.
- Whether a subscription for a symbol that does not exist takes a place in the server's limit.
