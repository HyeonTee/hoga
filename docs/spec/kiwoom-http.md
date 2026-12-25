# Kiwoom HTTP layer

- Status: Draft
- Related ADRs: ADR-0007, ADR-0009, ADR-0010, ADR-0011, ADR-0012, ADR-0014
- Broker facts: [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-HTTP-1, 3~5, 30~34, 36, 38, 39, 57, 60~62, 64, the builder's setting methods ([kiwoom-client](kiwoom-client.md)) |
| Moved | KIWOOM-HTTP-2, 6~8, 10~13, 20~23, 35, 37, 40~50, 53~56, 58, 59, 63 → the same numbers of TRANSPORT-HTTP in [transport-http](transport-http.md) |
| Draft | The live value of KIWOOM-HTTP-57 (to be set after measuring with a live key) |

The numbering follows [kis-http](kis-http.md): a requirement with the same number covers the same subject at both brokers. KIWOOM-HTTP-51 and 52 are not used, because the retry delay and the default policy are in [core-retry](core-retry.md).

## Scope

Covers:

- How a request is built (URL, headers, body) and how the next page of a result is asked for
- Connections and timeouts
- How a response is judged a success, and the classification of errors
- The distinction between queries and mutations, and retries
- What is logged and what is not

Does not cover:

- How a token is obtained and refreshed. [kiwoom-auth](kiwoom-auth.md) covers it.
- The behaviour of the rate limiter. [core-rate-limiter](core-rate-limiter.md) covers it. This spec defines only the point at which a request passes through the limiter and the default request interval.
- The parameters and response fields of individual APIs. Each feature's spec covers them.
- Realtime connections.

Following ADR-0002, this layer is a copy of the one in `hoga-kis`, changed where the two brokers differ. The parts that turn out to be the same are extracted into a shared crate before the release that includes Kiwoom.

The transport itself (connections, timeouts, sending a mutation once, retries, what happens after a rejected token) is shared by the broker crates and specified in [transport-http](transport-http.md). This spec covers what is particular to Kiwoom Securities: the endpoints, the headers, how a response is judged, how the next page is asked for and the default request interval.

This layer is internal. The only part users see is the builder's settings.

## Public API

```rust
impl<M, C, S> KiwoomBuilder<M, C, S> {
    /// The time allowed for establishing a connection. Defaults to 10 seconds.
    pub fn connect_timeout(self, timeout: Duration) -> Self;
    /// The time allowed for sending one request and receiving the whole response.
    /// Defaults to 30 seconds.
    pub fn request_timeout(self, timeout: Duration) -> Self;
    /// The retry policy for queries (`hoga_core::RetryPolicy`, core-retry.md).
    /// Does not apply to order, amend and cancel requests.
    pub fn retry(self, policy: RetryPolicy) -> Self;
}
```

## Internal structure

Requests are divided into queries and mutations by type, and handed to the shared transport (`hoga_transport::http::Transport`) together with what it needs to know about Kiwoom.

```rust
/// Each kind fixes its payload. Both kinds are sent as `POST` with a JSON body, so the HTTP
/// method does not tell them apart; the type does.
pub(crate) trait Kind { type Payload; }
pub(crate) enum Query {}
pub(crate) enum Mutation {}

pub(crate) struct Request<K: Kind> { /* path, API ID, K::Payload */ }

/// The key of the next page. It can only be taken from a response.
pub(crate) struct NextKey(/* header value */);

impl Request<Query> {
    /// The same query, asking for the page after the one that returned `next`.
    pub(crate) fn next_page(self, next: NextKey) -> Self;
}

impl Transport {
    /// Can be retried. The caller decodes with `Raw::decode`.
    pub(crate) async fn query_raw(&self, request: Request<Query>) -> Result<Raw>;
    /// Sent once only.
    pub(crate) async fn mutate<T>(&self, request: Request<Mutation>) -> Result<Response<T>>;
}

/// The body of a response judged a success. Can be decoded into types that borrow from the body.
pub(crate) struct Raw(/* the shared transport's response, with the next key as its page */);

/// What the shared transport asks about Kiwoom: the headers (KIWOOM-HTTP-3), the judgement
/// of a response (KIWOOM-HTTP-30~34), the next key (KIWOOM-HTTP-36), the token codes
/// (KIWOOM-AUTH-50) and the span (KIWOOM-HTTP-60).
struct Kiwoom;
impl hoga_transport::http::Protocol for Kiwoom { /* ... */ }

/// One `RateLimiter` for each API ID, created the first time that API is called (KIWOOM-HTTP-64).
pub(crate) struct ApiLimiters { /* ... */ }
// `RateLimiter` in `hoga-core` implements `Limiter` too, as one limiter for every API.
```

The client (`Kiwoom<M>`) has the query path in every mode and the mutation path only in modes where `M: OrdersAllowed`.

A response is read once to judge it and once to decode it. Both passes read only the fields they need and skip the rest, and strings are borrowed from the body instead of being allocated per field.

## Requirements

### Building requests

- **KIWOOM-HTTP-1**: The base URL follows the environment. Paper trading is `https://mockapi.kiwoom.com` and live is `https://api.kiwoom.com`.
- **KIWOOM-HTTP-3**: Every API request carries the headers `authorization` (`Bearer <token>`), `api-id` (the API ID) and `content-type` (`application/json;charset=UTF-8`). The app key and app secret are not sent with API requests; they appear only in the token issuance request (KIWOOM-AUTH-10).
- **KIWOOM-HTTP-4**: `user-agent` is `hoga-kiwoom/<version>`. It contains no information that can identify the user.
- **KIWOOM-HTTP-5**: Every API request is a `POST` whose parameters are sent as a JSON body, for queries and mutations alike. The URL carries no query string.

### Judging responses

- **KIWOOM-HTTP-30**: A response is a success only when the HTTP status is 200, the body is a JSON object, and `return_code` is `0`. `return_code` is read as a number, or as a string made of digits only.
- **KIWOOM-HTTP-31**: When the body is a JSON object and `return_code` is a number other than `0` (in either form of KIWOOM-HTTP-30), it is a broker error, whatever the HTTP status. `return_msg` is preserved whole as the message. The code is the detailed code embedded in the message: the digits of the last `[NNNN:` in it, where `NNNN` is 3 to 5 digits.
- **KIWOOM-HTTP-32**: When a broker error per KIWOOM-HTTP-31 has no detailed code in its message, the code is `return_code` written as digits. Its kind is `RateLimited` when the HTTP status is 429 and `Other` otherwise.
- **KIWOOM-HTTP-33**: The kind of a broker error with a detailed code follows the table in the "Errors" section below. A code that is not in the table is `Other`.
- **KIWOOM-HTTP-34**: When neither KIWOOM-HTTP-30 nor KIWOOM-HTTP-31 applies (the body is not a JSON object, `return_code` is missing or is not a number, or `return_code` is `0` with an HTTP status other than 200), the response is classified by HTTP status. 200 is `Decode`, 401 and 403 are `Auth`, 429 is `RateLimited`, the 500s are `Transport`, and anything else is `Other`. The error keeps the HTTP status code (`Error::http_status`).
- **KIWOOM-HTTP-36**: When a success response has the header `cont-yn` with the value `Y` and a `next-key` header of 1 to 256 bytes, the next key is returned to the caller along with the response. In every other case the response is the last page.
- **KIWOOM-HTTP-39**: The next page is requested by sending the same request with the headers `cont-yn: Y` and `next-key` set to the key of KIWOOM-HTTP-36. The request for the first page carries neither header. A next key can only be obtained from a response, so a request for a next page cannot be built from a value the caller made up.
- **KIWOOM-HTTP-38**: A broker error (KIWOOM-HTTP-31, 32) also records the broker name `kiwoom` (`BrokerError::broker`).

### Rate limit

- **KIWOOM-HTTP-57**: The default request interval is 1 second for each API, in paper trading and in live. The paper value is the spacing at which the paper server accepted every call; the live value is the same only because live has not been measured. The grounds are in "Rate limits" in [kiwoom](../brokers/kiwoom.md).
- **KIWOOM-HTTP-64**: Each API ID has its own rate limiter, because Kiwoom counts calls per API: a call to one API does not wait for a call to another. The limiter of an API is created the first time that API is called, and clients of the same key and base URL share it (ADR-0009). A limiter the caller supplies on the builder is used for every API as one limiter.

### Logging

- **KIWOOM-HTTP-60**: A `tracing` span is created for every request. It holds the path, the API ID, whether the request is a query or a mutation, the attempt number, the HTTP status, the broker's code (the detailed code when there is one), the outcome and the elapsed time.
- **KIWOOM-HTTP-61**: The headers and bodies of requests and responses are not logged at any log level. The next key is a header and is not logged either.
- **KIWOOM-HTTP-62**: Errors do not hold headers or bodies. When an HTTP library error is attached as the source, the URL is stripped from it.

## Errors

The classification of broker error codes. Only codes common to all requests are listed. Codes that belong to a feature, such as order rejections, are added in that feature's spec.

| Code | Meaning | Kind |
|---|---|---|
| `1700`, `1701`, `1702` | Rate limit exceeded: per API, in total, per group of APIs | `RateLimited` |
| `8005` | Invalid token | `Auth` (KIWOOM-AUTH-50 in kiwoom-auth, TRANSPORT-HTTP-70~72) |
| `8103` | Token or device authentication failed | `Auth` (KIWOOM-AUTH-50 in kiwoom-auth, TRANSPORT-HTTP-70~72) |
| `8001`, `8002`, `8003`, `8006`, `8009`, `8015` | Wrong, missing or unusable app key, app secret or token | `Auth` |
| `8010` | The address that sent the request is not the one the token was issued to | `Auth` |
| `8030`, `8031` | A live key or token used on paper trading, or the reverse | `Auth` |
| `8040`, `8050` | Device authentication | `Auth` |
| `8104`, `8200` | Not available in paper trading, not available to corporate customers | `Unsupported` |
| `1501`, `1504`, `1505` | Unknown API ID, API ID not served at this URL | `InvalidRequest` |
| `1511`~`1517` | A required value is missing or a value has the wrong form | `InvalidRequest` |
| `1901`, `1902`, `1903` | No such symbol or market | `InvalidRequest` |
| `8011`, `8012`, `8016`, `8020` | Malformed token request or authorization header | `InvalidRequest` |
| Anything else, and an error without a detailed code | | `Other` for a query (or `RateLimited` per KIWOOM-HTTP-32), `OrderRejected` for a mutation |

Only `8005`, `1504` and `1700` were received from the paper server; the rest come from Kiwoom's published list of 37 codes ([broker facts](../brokers/kiwoom.md)), and their one-line meanings above are summaries. Order rejections are not in that list. They are added when orders are implemented.

The classification of transport failures.

| Situation | Query | Mutation |
|---|---|---|
| Name resolution, connection or TLS handshake failure | `Transport` (retried) | `Transport` (definitely not placed) |
| Connect timeout exceeded | `Transport` (retried) | `Transport` (definitely not placed) |
| Request timeout exceeded | `Transport` (retried) | `OrderOutcomeUnknown` |
| Connection dropped while sending or receiving | `Transport` (retried) | `OrderOutcomeUnknown` |
| A response that cannot be judged | KIWOOM-HTTP-34 | `OrderOutcomeUnknown` |

`1501`, `1504` and `1505` occur when hoga built the request incorrectly. They are defects in hoga, not user input errors, and should be reported.

## Edge cases

- **Connections**: The server attaches `connection: close` to every response, successful or not, and closes the connection. Each request therefore goes out on a new connection, and a query costs one TLS handshake.
- **Slow responses**: The default request timeout is 30 seconds. Lowering it below a few seconds makes mutations end in an unknown outcome more often. Response times during market hours have not been measured at this broker.
- **`return_code` that is not a number**: A string that is not made of digits, a boolean, a negative or fractional number and the like are not read as a code. The response is classified by HTTP status per KIWOOM-HTTP-34, and for a mutation the outcome is unknown.
- **A success-shaped response that is not HTTP 200**: Even when the body's `return_code` is `0`, the response is not a success unless the HTTP status is 200. KIWOOM-HTTP-34 applies.
- **An error with HTTP 200**: Authentication failures and request errors arrive with HTTP 200. The status says nothing about them; only `return_code` does.
- **Brackets in a message**: The detailed code is taken from the last `[` that is followed by 3 to 5 digits and a colon. Other bracketed text in the message is ignored.
- **A body that is not UTF-8**: It cannot be parsed as JSON, so KIWOOM-HTTP-34 applies.
- **A rate limit without a hint**: A 429 response carries no `Retry-After` header, so the delay before a retry comes from the retry policy alone.
- **Connection cost of mutations**: Because of TRANSPORT-HTTP-11, every mutation opens a new TLS connection. It is slower by that much, but it prevents an order from being sent on a broken connection and ending in an unknown outcome, and it prevents the HTTP library from resending the request. No setting is provided to reuse connections. At this broker queries pay the same cost, because the server closes every connection.

## Verification

The tests send requests through the shared transport to a fake server and check what Kiwoom Securities does differently: the headers of a request, the judgement of a response, paging and the fields of the span. How the transport behaves (connections, timeouts, mutations sent once, retries) is tested once, in `hoga-transport` ([transport-http](transport-http.md)).

KIWOOM-HTTP-61 and KIWOOM-HTTP-62 are tested here as well as there, because this crate adds the headers that carry the secrets.

## Open questions

- The length of the window the server counts calls in, and the total and per-group limits. The paper server's behaviour was irregular for spacings under one second ([broker facts](../brokers/kiwoom.md)).
- Whether any response ever carries `return_code` as a string. Kiwoom's own client accepts both forms; only the token issuance limit was seen as a string.
- Whether `8103` always means the token should be replaced. It also covers device authentication, where a new token does not help; TRANSPORT-HTTP-71 limits the cost to one resend.
- How order rejections are reported, and their codes.
- Whether the behaviour above is the same in the live environment.
