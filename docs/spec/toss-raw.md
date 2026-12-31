# Toss raw calls

- Status: Implemented
- Related ADRs: ADR-0006, ADR-0007, ADR-0010, ADR-0011, ADR-0021, ADR-0022
- Related specs: [toss-http](toss-http.md), [transport-http](transport-http.md), [toss-account](toss-account.md), [toss-client](toss-client.md)
- Broker facts: [docs/brokers/toss.md](../brokers/toss.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | TOSS-RAW-1~24 |
| Not offered | Realtime topics hoga has no method for |

## Scope

Covers calling an API of Toss Securities that hoga has no method for: the caller names the path, the group the API is limited in and the parameters or the body, and reads the response itself. hoga supplies the token, the account header, the rate limiter of the group, retries and error classification, exactly as for its own calls. This is the way to US stocks, conditional orders, strategies, high-value orders, rankings, sectors and exchange rates (ADR-0022).

Does not cover:

- What any particular API takes or returns. The caller reads the documentation of Toss Securities.
- Issuing a token (TOSS-RAW-5).
- Realtime data.

## Public API

```rust
/// The group Toss Securities limits an API in. The documentation of each API names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ApiGroup {
    Account, Asset, Transaction,
    Stock, StockAll, StockTradingTrend,
    MarketInfo, MarketData, MarketDataChart,
    Ranking, MarketIndicator, MarketIndicatorChart,
    Sector, SectorRanking,
    Order, OrderHistory, OrderInfo,
    ConditionalOrder, ConditionalOrderHistory,
    Strategy, StrategyHistory,
    /// A group this version does not know: one call a second.
    Other,
}

impl RawQuery {
    pub fn get(path: &'static str, group: ApiGroup) -> Self;
    pub fn param(self, name: &'static str, value: impl Into<String>) -> Self;
    pub fn path_value(self, name: &'static str, value: impl Into<String>) -> Self;
}

impl RawMutation {
    pub fn post(path: &'static str, group: ApiGroup, body: &impl Serialize) -> Result<Self>;
    pub fn delete(path: &'static str, group: ApiGroup) -> Self;
    pub fn path_value(self, name: &'static str, value: impl Into<String>) -> Self;
}

impl RawResponse {
    /// Reads the `result` member of the body.
    pub fn decode<'a, T: Deserialize<'a>>(&'a self) -> Result<T>;
    /// The whole body.
    pub fn text(&self) -> Result<&str>;
    pub fn sent_at(&self) -> Option<Timestamp>;
}

impl<M: LiveMode> Toss<M> {
    /// Without an account.
    pub async fn raw_query(&self, query: RawQuery) -> Result<RawResponse>;
}

impl<M: LiveMode> TossAccount<M> {
    /// On this account.
    pub async fn raw_query(&self, query: RawQuery) -> Result<RawResponse>;
}

impl<M: LiveMode + OrdersAllowed> TossAccount<M> {
    /// On this account, sent once.
    pub async fn raw_mutation(&self, mutation: RawMutation) -> Result<RawResponse>;
}
```

A query of an API without an account, and the cancel of a conditional order:

```rust
let ranking = toss
    .raw_query(
        RawQuery::get("/api/v1/rankings", ApiGroup::Ranking)
            .param("type", "TOP_GAINERS")
            .param("marketCountry", "KR")
            .param("duration", "1d"),
    )
    .await?;

account
    .raw_mutation(
        RawMutation::delete(
            "/api/v1/conditional-orders/{conditionalOrderId}",
            ApiGroup::ConditionalOrder,
        )
        .path_value("conditionalOrderId", id),
    )
    .await?;
```

## Requirements

### Requests

- **TOSS-RAW-1**: `RawQuery::get(path, group)` describes a `GET` request to `path` on the server the client talks to. `param` adds a query parameter; parameters are sent in the order they were added, percent-encoded.
- **TOSS-RAW-2**: `RawMutation::post(path, group, body)` describes a `POST` request whose body is `body` serialized as JSON. A body that cannot be serialized is an `InvalidRequest` error marked as definitely not placed, and nothing is sent.
- **TOSS-RAW-3**: `RawMutation::delete(path, group)` describes a `DELETE` request without a body and without a `content-type` header.
- **TOSS-RAW-4**: A path may hold places for values, written as the documentation writes them (`/api/v1/orders/{orderId}`). `path_value(name, value)` fills the place `{name}`; the value is percent-encoded as one path segment under the rules of TOSS-HTTP-67. The path as given, with its places, is what logs and errors show.
- **TOSS-RAW-5**: These are `InvalidRequest` errors when the request is passed to the client, and nothing is sent: a path that does not start with `/api/`, a path that an address would read as another one (a dot segment, or a character other than letters, digits, `/`, `-`, `.`, `_` and `~` outside a place), a place left without a value, a value for a place the path does not have, a place given two values, and a value TOSS-HTTP-67 refuses. The token endpoint is outside `/api/`, so a raw call cannot issue a token and cut the client off from its own. The error shows no value. For a mutation it is marked as definitely not placed.
- **TOSS-RAW-6**: The path, the parameter names and the names of the places are `&'static str`. They appear in logs, so they must not be built from account data; a literal cannot be.
- **TOSS-RAW-7**: The `Debug` output of a `RawQuery` shows the path, the group and the parameter names, not the values. That of a `RawMutation` shows the method, the path and the group, not the body and not the values in the path (ADR-0011).

### Groups

- **TOSS-RAW-8**: A raw call waits on the rate limiter of its group, the same one hoga's own calls of that group use (TOSS-HTTP-64). A limiter supplied on the builder is used for raw calls too.
- **TOSS-RAW-9**: The groups hoga's own calls do not use have the default intervals that follow from the rule of TOSS-HTTP-57: `STOCK_TRADING_TREND`, `MARKET_INDICATOR`, `CONDITIONAL_ORDER_HISTORY` and `STRATEGY_HISTORY` 100 ms; `TRANSACTION`, `RANKING`, `MARKET_INDICATOR_CHART`, `SECTOR`, `SECTOR_RANKING`, `CONDITIONAL_ORDER` and `STRATEGY` 200 ms; `MARKET_INFO` 334 ms.
- **TOSS-RAW-10**: `ApiGroup::Other` has a limiter of its own with an interval of 1 second, the lowest limit Toss Securities documents. It is for an API whose group was added after this version.
- **TOSS-RAW-11**: hoga does not check that the group is the one the API belongs to. With the wrong group the broker's limit may be exceeded, which it answers with 429 (`RateLimited`).

### Sending

- **TOSS-RAW-12**: `Toss::raw_query` sends the request without the account header. `TossAccount::raw_query` sends it with the account header of the handle (TOSS-HTTP-66). Both exist in every mode.
- **TOSS-RAW-13**: `raw_query` sends the request as a query in the sense of [toss-http](toss-http.md): with the token, retried by the configured policy, and resent once with a new token when Toss Securities rejects the token.
- **TOSS-RAW-14**: `raw_mutation` exists on `TossAccount` only: every API of Toss Securities that changes something is on an account. It sends the account header of the handle.
- **TOSS-RAW-15**: `raw_mutation` sends the request as a mutation in the sense of [transport-http](transport-http.md): exactly once, never retried (ADR-0007), whether it is a `POST` or a `DELETE`. Dropping the future after sending began does not stop the exchange.
- **TOSS-RAW-16**: `raw_mutation` exists only in the mode that may order (`LiveTrading`). Code that calls it on a `TossAccount<LiveReadOnly>` does not compile (ADR-0006).
- **TOSS-RAW-17**: hoga adds nothing to the body and reads nothing in it. `clientOrderId` and `confirmHighValueOrder` are sent when the caller put them there. A `clientOrderId` does not make hoga send the request again.
- **TOSS-RAW-18**: A response Toss Securities marks as failed is an error classified as for hoga's own calls (TOSS-HTTP-31 to 34). The error of a mutation says whether the request was definitely not placed or whether its outcome is unknown, and an unknown outcome carries the time sending began (TRANSPORT-HTTP-56, 58).

### Responses

- **TOSS-RAW-19**: `RawResponse::decode` reads the `result` member of the body into the caller's type, which may borrow strings from the response. The type describes `result`, not the object around it. A `result` that does not fit is a `Decode` error that gives the path and the position, and nothing from the body.
- **TOSS-RAW-20**: `RawResponse::text` gives the whole body as Toss Securities sent it. A body that is not UTF-8 is a `Decode` error.
- **TOSS-RAW-21**: The response to a `DELETE` has no body (TOSS-HTTP-69): `text` gives an empty string and `decode` a `Decode` error, whatever the type.
- **TOSS-RAW-22**: `sent_at()` is the time sending began for a mutation and `None` for a query.
- **TOSS-RAW-23**: Once `raw_mutation` returns a response, Toss Securities has accepted the request. An error from `decode` or `text` after that says nothing about the order: it was placed.
- **TOSS-RAW-24**: The `Debug` output of a `RawResponse` does not show the body. `RawQuery`, `RawMutation` and `RawResponse` are `Send` and `Sync`; the futures are `Send`.

## Errors

| Situation | Classification |
|---|---|
| A path outside `/api/` or one an address would read differently; places and values that do not match; a value that cannot be a path segment; a body that cannot be serialized | `InvalidRequest` |
| Toss Securities marks the response as failed | As in [toss-http](toss-http.md) |
| `result` does not fit the caller's type; the body is not UTF-8 or is empty | `Decode` |
| A mutation whose response never arrived | `OrderOutcomeUnknown` |

## Edge cases

- **An order sent with `raw_query`**: `raw_query` sends `GET`, and every API that changes something is a `POST` or a `DELETE`. An order cannot be retried through this path by mistake.
- **The next page**: a paged API names the next page in `result` and takes it as a parameter; the caller passes it with `param`.
- **An API on an account called through `Toss`**: Toss Securities answers `account-header-required`, an `InvalidRequest` error.
- **A US order**: `Order`, `Price` and `Quantity` of hoga describe Korean stocks. The caller writes the body, and `orders()` and `portfolio()` leave out what is not in won.
- **Looking for a raw order whose outcome is unknown**: `find_orders` takes an `Order`, so it finds Korean limit and market orders only. For anything else the caller asks the list API with `raw_query`.
- **An order of 100 million won or more**: it is refused unless the body has `confirmHighValueOrder: true`. Putting it there is the caller's decision.

## Verification

A fake server in the tests checks what is sent and scripts the responses. That a `TossAccount<LiveReadOnly>` has no `raw_mutation` (TOSS-RAW-16) and that `Toss` has none (TOSS-RAW-14) is shown by `compile_fail` examples. The example `toss_raw` asks for a ranking on the live server with a read-only client; it did so on 2026-12-31. Raw mutations are not sent to the live server (ADR-0022).

Requirements verified by code review: TOSS-RAW-6, 11, 23.

## Open questions

- Whether a `DELETE` is answered with 204 and no body, as the documentation says. Not measured: hoga's checks send no mutation to the live server.
