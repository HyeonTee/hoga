# KIS HTTP layer

- Status: Draft
- Related ADRs: ADR-0007, ADR-0009, ADR-0010, ADR-0011, ADR-0012, ADR-0014
- Broker facts: [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-HTTP-1, 3~5, 30~34, 36, 38, 39, 57, 60~62, the builder's setting methods ([kis-client](kis-client.md)) |
| Moved | KIS-HTTP-2, 6~8, 10~13, 20~23, 35, 37, 40~50, 53~56, 58, 59, 63 → the same numbers of TRANSPORT-HTTP in [transport-http](transport-http.md) |
| Moved | KIS-HTTP-51, 52 → CORE-RETRY-1~3 in [core-retry](core-retry.md) |
| Draft | The live value of KIS-HTTP-57 (to be set after measuring with a live key) |

## Scope

Covers:

- How a request is built (URL, headers, body)
- Connections and timeouts
- How a response is judged a success, and the classification of errors
- The distinction between queries and mutations, and retries
- What is logged and what is not

Does not cover:

- How a token is obtained and refreshed. [kis-auth](kis-auth.md) covers it.
- The behaviour of the rate limiter. [core-rate-limiter](core-rate-limiter.md) covers it. This spec defines only the point at which a request passes through the limiter and the default request interval.
- The parameters and response fields of individual APIs. Each feature's spec covers them.
- Realtime connections.

The transport itself (connections, timeouts, sending a mutation once, retries, what happens after a rejected token) is shared by the broker crates and specified in [transport-http](transport-http.md). This spec covers what is particular to Korea Investment & Securities (KIS): the endpoints, the headers, how a response is judged, how the next page is asked for and the default request interval.

This layer is internal. The only part users see is the builder's settings.

## Public API

```rust
impl<M, C, S> KisBuilder<M, C, S> {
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

Requests are divided into queries and mutations by type, and handed to the shared transport (`hoga_transport::http::Transport`) together with what it needs to know about KIS.

```rust
/// Each kind fixes its payload: query parameters for a query, a JSON body for a mutation.
pub(crate) trait Kind { type Payload; }
pub(crate) enum Query {}
pub(crate) enum Mutation {}

pub(crate) struct Request<K: Kind> { /* path, tr_id, K::Payload */ }

impl Transport {
    /// Sent as a `GET`. Can be retried. The caller decodes with `Raw::decode`.
    pub(crate) async fn query_raw(&self, request: Request<Query>) -> Result<Raw>;
    /// Sent as a `POST`, once only.
    pub(crate) async fn mutate<T>(&self, request: Request<Mutation>) -> Result<Response<T>>;
}

/// The body of a response judged a success. Can be decoded into types that borrow from the body.
pub(crate) struct Raw(/* the shared transport's response, with `tr_cont` as its page */);

/// What the shared transport asks about KIS: the headers (KIS-HTTP-3), the judgement of a
/// response (KIS-HTTP-30~34), `tr_cont` (KIS-HTTP-36), the token codes (KIS-AUTH-50) and
/// the span (KIS-HTTP-60).
struct Kis { /* keys */ }
impl hoga_transport::http::Protocol for Kis { /* ... */ }
```

The client (`Kis<M>`) has the query path in every mode and the mutation path only in modes where `M: OrdersAllowed` (KIS-CLIENT-6).

A response is read once to judge it and once to decode it. Both passes read only the fields they need and skip the rest, and strings are borrowed from the body instead of being allocated per field. Fields are read as "a string or not a string" so that the whole decode does not fail when the broker changes the type of a field.

## Requirements

### Building requests

- **KIS-HTTP-1**: The base URL follows the environment. Paper trading is `https://openapivts.koreainvestment.com:29443` and live is `https://openapi.koreainvestment.com:9443`.
- **KIS-HTTP-3**: Every API request carries the headers `authorization` (`Bearer <token>`), `appkey`, `appsecret`, `tr_id`, `custtype` (`P`) and `content-type` (`application/json; charset=utf-8`).
- **KIS-HTTP-4**: `user-agent` is `hoga-kis/<version>`. It contains no information that can identify the user.
- **KIS-HTTP-5**: Query parameters are sent in the URL's query string, and the parameters of a mutation are sent as a JSON body. Values in the query string are percent-encoded.

### Judging responses

- **KIS-HTTP-30**: A response is a success only when the HTTP status is 200, the body is a JSON object, and `rt_cd` is the string `"0"`.
- **KIS-HTTP-31**: When the body is a JSON object and `rt_cd` is a string other than `"0"`, it is a broker error, whatever the HTTP status. `msg_cd` is preserved as the code and `msg1` as the message.
- **KIS-HTTP-32**: When the body is a JSON object, has no `rt_cd` and has a string `error_code`, it is a broker error. `error_code` is preserved as the code and `error_description` as the message.
- **KIS-HTTP-33**: The kind of a broker error follows the table in the "Errors" section below. A code that is not in the table is `Other`.
- **KIS-HTTP-34**: When none of the three cases above applies, the response is classified by HTTP status. 200 is `Decode`, 401 and 403 are `Auth`, 429 is `RateLimited`, the 500s are `Transport`, and anything else is `Other`. The error keeps the HTTP status code (`Error::http_status`).
- **KIS-HTTP-36**: The value of the `tr_cont` header of a success response is returned to the caller along with the response.
- **KIS-HTTP-39**: When requesting the next page of a continuation, the request header `tr_cont` is sent as `N`. The request for the first page does not carry this header.
- **KIS-HTTP-38**: A broker error (KIS-HTTP-31, 32) also records the broker name `kis` (`BrokerError::broker`).

### Rate limit

- **KIS-HTTP-57**: The default request interval is 1 second for paper trading and 50ms for live. The grounds are in "Rate limits" in [kis](../brokers/kis.md).

### Retrying queries

- **KIS-HTTP-51, KIS-HTTP-52**: Moved to [core-retry](core-retry.md), because the retry delay and the default policy do not depend on a broker. These identifiers are not reused.

### Logging

- **KIS-HTTP-60**: A `tracing` span is created for every request. It holds the HTTP method, the path (without the query string), `tr_id`, whether the request is a query or a mutation, the attempt number, the HTTP status, `rt_cd`, `msg_cd`, `gt_uid` and the elapsed time.
- **KIS-HTTP-61**: The headers, body and query string of requests and responses are not logged at any log level.
- **KIS-HTTP-62**: Errors do not hold the URL's query string, headers or body. When an HTTP library error is attached as the source, the URL is stripped from it.

## Errors

The classification of broker error codes. Only codes common to all requests are listed. Codes that belong to a feature, such as order rejections, are added in that feature's spec.

| Code | Meaning | Kind |
|---|---|---|
| `EGW00201` | Rate limit exceeded | `RateLimited` |
| `EGW00121` | Invalid token | `Auth` (KIS-AUTH-50 in kis-auth, TRANSPORT-HTTP-70~72) |
| `EGW00123` | Expired token | `Auth` (KIS-AUTH-50 in kis-auth, TRANSPORT-HTTP-70~72) |
| `EGW00102`, `EGW00103` | Missing app key, wrong app key | `Auth` |
| `EGW00104`, `EGW00105`, `EGW00304` | Missing app secret, wrong app secret | `Auth` |
| `EGW00205` | Malformed authorization header | `Auth` |
| `EGW00133` | Token issuance limit | `RateLimited` |
| `EGW02006` | TR not available in paper trading | `Unsupported` |
| `EGW00101`, `OPSQ2001` | Malformed request, missing required parameter | `InvalidRequest` |
| `OPSQ2000` | Input value not accepted (such as an account that does not exist) | `InvalidRequest` |
| `EGW00203` | Routing error (missing `tr_id`) | `Other` |
| Anything else | | `Other` for a query, `OrderRejected` for a mutation |

The classification of transport failures.

| Situation | Query | Mutation |
|---|---|---|
| Name resolution, connection or TLS handshake failure | `Transport` (retried) | `Transport` (definitely not placed) |
| Connect timeout exceeded | `Transport` (retried) | `Transport` (definitely not placed) |
| Request timeout exceeded | `Transport` (retried) | `OrderOutcomeUnknown` |
| Connection dropped while sending or receiving | `Transport` (retried) | `OrderOutcomeUnknown` |
| A response that cannot be judged | KIS-HTTP-34 | `OrderOutcomeUnknown` |

`EGW00203` and `OPSQ2001` occur when hoga built the request incorrectly. They are defects in hoga, not user input errors, and should be reported.

## Edge cases

- **The connection after an error response**: The server attaches `connection: close` to an HTTP 500 response and closes the connection. The next request goes out on a new connection.
- **Idle connections**: The server drops idle connections after about 5 seconds, so the 3 seconds after which the shared transport stops reusing a connection (TRANSPORT-HTTP-10) stay below it.
- **HTTP version**: The server supports HTTP/1.1 only. One connection handles one request at a time, so there are as many connections as queries sent concurrently.
- **Slow responses**: Responses were measured to take 3–5 seconds during market hours. The default request timeout of 30 seconds is well above that. Lowering the timeout below 5 seconds makes mutations end in an unknown outcome often during market hours. The documentation states this.
- **`rt_cd` that is not a string**: The number `0` is not treated as success, and other numbers are not treated as broker errors. The response is classified by HTTP status per KIS-HTTP-34, and for a mutation the outcome is unknown.
- **A success-shaped response that is not HTTP 200**: Even when the body's `rt_cd` is `"0"`, the response is not a success unless the HTTP status is 200. KIS-HTTP-34 applies.
- **A body that is not UTF-8**: It cannot be parsed as JSON, so KIS-HTTP-34 applies.
- **Connection cost of mutations**: Because of TRANSPORT-HTTP-11, every mutation opens a new TLS connection. It is slower by that much, but it prevents an order from being sent on a broken connection and ending in an unknown outcome, and it prevents the HTTP library from resending the request. No setting is provided to reuse connections. The cost of a new connection measured against the paper server has a median of 25ms ([broker facts](../brokers/kis.md)).

## Verification

The tests send requests through the shared transport to a fake server and check what Korea Investment & Securities (KIS) does differently: the headers of a request, the judgement of a response, paging and the fields of the span. How the transport behaves (connections, timeouts, mutations sent once, retries) is tested once, in `hoga-transport` ([transport-http](transport-http.md)).

KIS-HTTP-61 and KIS-HTTP-62 are tested here as well as there, because this crate adds the headers that carry the secrets.

## Open questions

- The defaults for query retries (KIS-HTTP-52) were chosen without evidence. The measurement in which `EGW00201` occurred even with evenly spaced requests shows that retries are needed, but the number of attempts and the delays will be set by measuring during market hours once the limiter is implemented.
- Whether slow responses during market hours are caused by server load or by a delay imposed after exceeding the limit. If the latter, responses should be fast as long as the limiter keeps within the limit.
- The values `tr_cont` takes in a continuation. To be verified when a query spanning several pages is first implemented.
- Whether the behaviour above is the same in the live environment.
