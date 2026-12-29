# KIS raw calls

- Status: Draft
- Related ADRs: ADR-0006, ADR-0007, ADR-0010, ADR-0011, ADR-0021
- Related specs: [kis-http](kis-http.md), [transport-http](transport-http.md), [kis-client](kis-client.md)
- Broker facts: [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-RAW-1~16 |
| Not implemented | Realtime subscriptions hoga has no method for |

## Scope

Covers calling an API of Korea Investment & Securities (KIS) that hoga has no method for: the caller names the path, the `tr_id` and the parameters, and reads the response itself. hoga supplies the token, the app key headers, the rate limiter, retries and error classification, exactly as for its own calls.

Does not cover:

- What any particular API takes or returns. The caller reads KIS's documentation.
- The mapping of `tr_id`s between the paper and the live server. The caller passes the `tr_id` of the server the client talks to.
- Realtime data.

## Public API

```rust
impl RawQuery {
    pub fn get(path: &'static str, tr_id: &'static str) -> Self;
    pub fn param(self, name: &'static str, value: impl Into<String>) -> Self;
    pub fn next_page(self) -> Self;
}

impl RawMutation {
    pub fn post(path: &'static str, tr_id: &'static str, body: &impl Serialize) -> Result<Self>;
}

impl RawResponse {
    pub fn decode<'a, T: Deserialize<'a>>(&'a self) -> Result<T>;
    pub fn text(&self) -> Result<&str>;
    pub fn has_next_page(&self) -> bool;
    pub fn sent_at(&self) -> Option<Timestamp>;
}

impl<M: Mode> Kis<M> {
    pub async fn raw_query(&self, query: RawQuery) -> Result<RawResponse>;
}

impl<M: OrdersAllowed> Kis<M> {
    pub async fn raw_mutation(&self, mutation: RawMutation) -> Result<RawResponse>;
}
```

## Requirements

### Requests

- **KIS-RAW-1**: `RawQuery::get(path, tr_id)` describes a `GET` request to `path` on the server the client talks to, with the `tr_id` header. `param` adds a query parameter; parameters are sent in the order they were added, percent-encoded.
- **KIS-RAW-2**: `next_page()` asks for the next page of a paginated API: the request carries the header `tr_cont: N`. The position parameters an API wants on a next page (such as `CTX_AREA_FK100`) are the caller's to pass with `param`.
- **KIS-RAW-3**: `RawMutation::post(path, tr_id, body)` describes a `POST` request whose body is `body` serialized as JSON. A body that cannot be serialized is an `InvalidRequest` error marked as definitely not placed, and nothing is sent.
- **KIS-RAW-4**: The path and the `tr_id` are `&'static str`, and so are parameter names. They appear in logs and errors (KIS-HTTP-60), so they must not be built from account data; a literal cannot be.
- **KIS-RAW-5**: A path that does not start with `/` is an `InvalidRequest` error, and nothing is sent. For a mutation the error is marked as definitely not placed.
- **KIS-RAW-6**: The `Debug` output of a `RawQuery` shows the path, the `tr_id` and the parameter names, not the parameter values. That of a `RawMutation` shows the path and the `tr_id`, not the body. Both can hold an account number (ADR-0011).

### Sending

- **KIS-RAW-7**: `raw_query` sends the request as a query in the sense of [kis-http](kis-http.md): with the token, the app key headers and `custtype`, through the rate limiter, retried by the configured policy, and resent once with a new token when KIS rejects the token. It exists in every mode.
- **KIS-RAW-8**: `raw_mutation` sends the request as a mutation in the sense of [transport-http](transport-http.md): exactly once, never retried (ADR-0007), with the same headers and through the rate limiter. Dropping the future after sending began does not stop the exchange.
- **KIS-RAW-9**: `raw_mutation` exists only in the modes that may order (`Paper`, `LiveTrading`). Code that calls it on a `LiveReadOnly` client does not compile (ADR-0006).
- **KIS-RAW-10**: A response KIS marks as failed (`rt_cd` other than `0`, or an HTTP error) is an error classified as for hoga's own calls (KIS-HTTP-30 to 34). The error of a mutation says whether the request was definitely not placed or whether its outcome is unknown, and an unknown outcome carries the time sending began (TRANSPORT-HTTP-56, 58).

### Responses

- **KIS-RAW-11**: `RawResponse::decode` reads the body as JSON into the caller's type, which may borrow strings from the response. A body that does not fit is a `Decode` error that gives the path and the position, and nothing from the body.
- **KIS-RAW-12**: `RawResponse::text` gives the body as KIS sent it. A body that is not UTF-8 is a `Decode` error.
- **KIS-RAW-13**: `has_next_page()` is true when the `tr_cont` header of the response is `M` or `F`.
- **KIS-RAW-14**: `sent_at()` is the time sending began for a mutation and `None` for a query.
- **KIS-RAW-15**: Once `raw_mutation` returns a response, KIS has accepted the request. An error from `decode` or `text` after that says nothing about the order: it was placed.
- **KIS-RAW-16**: The `Debug` output of a `RawResponse` does not show the body. `RawQuery`, `RawMutation` and `RawResponse` are `Send` and `Sync`; the futures are `Send`.

## Errors

| Situation | Classification |
|---|---|
| Path without a leading `/`; body that cannot be serialized | `InvalidRequest` |
| KIS marks the response as failed | As in [kis-http](kis-http.md) |
| Response body does not fit the caller's type, or is not UTF-8 | `Decode` |
| A mutation whose response never arrived | `OrderOutcomeUnknown` |

## Edge cases

- **A `POST` API that only reads**: it can be sent only with `raw_mutation`, so only in a mode that may order, and it is sent once.
- **An order sent with `raw_query`**: KIS's order APIs are `POST`, and `raw_query` sends `GET`, so KIS refuses it. An order cannot be retried through this path by mistake.
- **`tr_id` of the wrong server**: KIS answers with an error; hoga does not check.
- **The account number**: APIs that need it take it as parameters or body fields (`CANO`, `ACNT_PRDT_CD`). The caller supplies them; hoga does not add them.

## Verification

A fake server in the tests checks what is sent and scripts the responses. That a `LiveReadOnly` client has no `raw_mutation` (KIS-RAW-9) is shown by a `compile_fail` example on the method. The `raw` example calls an API hoga has no method for on the paper server.

Requirements verified by code review: KIS-RAW-4, 15.
