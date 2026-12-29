# Kiwoom raw calls

- Status: Draft
- Related ADRs: ADR-0006, ADR-0007, ADR-0010, ADR-0011, ADR-0021
- Related specs: [kiwoom-http](kiwoom-http.md), [transport-http](transport-http.md), [kiwoom-client](kiwoom-client.md)
- Broker facts: "Order APIs" in [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-RAW-1~17 |
| Not implemented | Realtime types hoga has no method for |

## Scope

Covers calling an API of Kiwoom Securities that hoga has no method for: the caller names the path, the API ID and the body, and reads the response itself. hoga supplies the token, the rate limiter of that API, retries and error classification, exactly as for its own calls.

Does not cover:

- What any particular API takes or returns. The caller reads Kiwoom's API guide.
- Realtime data.

## Public API

```rust
impl RawQuery {
    pub fn new(path: &'static str, api_id: &'static str, body: &impl Serialize) -> Result<Self>;
    pub fn next_page(self, page: RawPage) -> Self;
}

impl RawMutation {
    pub fn new(path: &'static str, api_id: &'static str, body: &impl Serialize) -> Result<Self>;
}

impl RawResponse {
    pub fn decode<'a, T: Deserialize<'a>>(&'a self) -> Result<T>;
    pub fn text(&self) -> Result<&str>;
    pub fn next_page(&self) -> Option<RawPage>;
    pub fn sent_at(&self) -> Option<Timestamp>;
}

pub struct RawPage(/* private */);

impl<M: Mode> Kiwoom<M> {
    pub async fn raw_query(&self, query: RawQuery) -> Result<RawResponse>;
}

impl<M: OrdersAllowed> Kiwoom<M> {
    pub async fn raw_mutation(&self, mutation: RawMutation) -> Result<RawResponse>;
}
```

## Requirements

### Requests

- **KIWOOM-RAW-1**: `RawQuery::new(path, api_id, body)` describes a `POST` request to `path` on the server the client talks to, with the `api-id` header and `body` serialized as JSON. A body that cannot be serialized is an `InvalidRequest` error, and nothing is sent.
- **KIWOOM-RAW-2**: `next_page(page)` asks for the page a previous response pointed at: the request carries the headers `cont-yn: Y` and `next-key`. A `RawPage` comes only from `RawResponse::next_page`, so a next page cannot be asked for with a made-up key.
- **KIWOOM-RAW-3**: `RawMutation::new(path, api_id, body)` describes a `POST` request in the same way. A body that cannot be serialized is an `InvalidRequest` error marked as definitely not placed.
- **KIWOOM-RAW-4**: The path and the API ID are `&'static str`. They appear in logs and errors (KIWOOM-HTTP-60) and the API ID selects the rate limiter, so they must not be built from account data; a literal cannot be.
- **KIWOOM-RAW-5**: A path that does not start with `/` is an `InvalidRequest` error, and nothing is sent. For a mutation the error is marked as definitely not placed.
- **KIWOOM-RAW-6**: The `Debug` output of a `RawQuery` and of a `RawMutation` shows the path and the API ID, not the body. That of a `RawPage` does not show the key.

### Sending

- **KIWOOM-RAW-7**: `raw_query` sends the request as a query in the sense of [kiwoom-http](kiwoom-http.md): with the token, through the rate limiter of its API ID, retried by the configured policy, and resent once with a new token when Kiwoom rejects the token. It exists in every mode.
- **KIWOOM-RAW-8**: Every Kiwoom API is a `POST`, so the method does not tell a query from an order. `raw_query` refuses the API IDs known to place, amend or cancel an order or to request a currency exchange (the list is in [kiwoom.md](../brokers/kiwoom.md)) with an `InvalidRequest` error that names `raw_mutation`, and sends nothing: such a request must never be retried (ADR-0007). An order API added by Kiwoom after this version is not on the list; choosing `raw_mutation` for anything that changes the account is the caller's responsibility.
- **KIWOOM-RAW-9**: `raw_mutation` sends the request as a mutation in the sense of [transport-http](transport-http.md): exactly once, never retried, through the rate limiter of its API ID. Dropping the future after sending began does not stop the exchange.
- **KIWOOM-RAW-10**: `raw_mutation` exists only in the modes that may order (`Paper`, `LiveTrading`). Code that calls it on a `LiveReadOnly` client does not compile (ADR-0006).
- **KIWOOM-RAW-11**: A response Kiwoom marks as failed (`return_code` other than `0`, or an HTTP error) is an error classified as for hoga's own calls (KIWOOM-HTTP-30 to 34). The error of a mutation says whether the request was definitely not placed or whether its outcome is unknown, and an unknown outcome carries the time sending began (TRANSPORT-HTTP-56, 58).

### Responses

- **KIWOOM-RAW-12**: `RawResponse::decode` reads the body as JSON into the caller's type, which may borrow strings from the response. A body that does not fit is a `Decode` error that gives the path and the position, and nothing from the body.
- **KIWOOM-RAW-13**: `RawResponse::text` gives the body as Kiwoom sent it. A body that is not UTF-8 is a `Decode` error.
- **KIWOOM-RAW-14**: `next_page()` is the page after this one when the response says there is one (`cont-yn: Y` with a `next-key`), and `None` otherwise.
- **KIWOOM-RAW-15**: `sent_at()` is the time sending began for a mutation and `None` for a query.
- **KIWOOM-RAW-16**: Once `raw_mutation` returns a response, Kiwoom has accepted the request. An error from `decode` or `text` after that says nothing about the order: it was placed.
- **KIWOOM-RAW-17**: The `Debug` output of a `RawResponse` does not show the body. `RawQuery`, `RawMutation`, `RawResponse` and `RawPage` are `Send` and `Sync`; the futures are `Send`.

## Errors

| Situation | Classification |
|---|---|
| Path without a leading `/`; body that cannot be serialized; an order API passed to `raw_query` | `InvalidRequest` |
| Kiwoom marks the response as failed | As in [kiwoom-http](kiwoom-http.md) |
| Response body does not fit the caller's type, or is not UTF-8 | `Decode` |
| A mutation whose response never arrived | `OrderOutcomeUnknown` |

## Edge cases

- **An unknown symbol**: Kiwoom answers many queries about a missing symbol with success and empty fields. hoga's own methods turn that into `NotFound`; a raw call returns the response as it is.
- **A query sent with `raw_mutation`**: it is sent once and its response returned. Nothing is lost but the retries.
- **The account**: a Kiwoom key belongs to one account, so no request names it.

## Verification

A fake server in the tests checks what is sent and scripts the responses. That a `LiveReadOnly` client has no `raw_mutation` (KIWOOM-RAW-10) is shown by a `compile_fail` example on the method. The `kiwoom_raw` example calls an API hoga has no method for on the paper server.

Requirements verified by code review: KIWOOM-RAW-4, 16.
