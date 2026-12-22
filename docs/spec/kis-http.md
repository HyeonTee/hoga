# KIS HTTP layer

- Status: Draft
- Related ADRs: ADR-0007, ADR-0009, ADR-0010, ADR-0011, ADR-0012, ADR-0014
- Broker facts: [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-HTTP-1~8, 10~13, 20~23, 30~39, 40~50, 53~59, 60~63, the builder's setting methods ([kis-client](kis-client.md)) |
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

Requests are divided into queries and mutations by type.

```rust
/// Each kind fixes its payload (query parameters for a query, a JSON body for a mutation),
/// its priority and its HTTP method.
pub(crate) trait Kind { type Payload; const CLASS: RequestClass; const METHOD: &'static str; }
pub(crate) enum Query {}
pub(crate) enum Mutation {}

pub(crate) struct Request<K: Kind> { /* path, tr_id, K::Payload */ }

impl Transport {
    /// Can be retried. The caller decodes with `Raw::decode`.
    pub(crate) async fn query_raw(&self, request: Request<Query>) -> Result<Raw>;
    /// Sent once only.
    pub(crate) async fn mutate<T>(&self, request: Request<Mutation>) -> Result<Response<T>>;
}

/// The body of a response judged a success. Can be decoded into types that borrow from the body.
pub(crate) struct Raw { /* path, body, tr_cont */ }

/// Supplies the `authorization` header value for a request. The kis-auth implementation plugs in.
pub(crate) trait TokenSource { /* returns the header value of the currently usable token; is told which token the broker rejected */ }
/// Decides when a request may be sent. The limiter plugs in.
pub(crate) trait Limiter { /* takes the class (query, mutation, issuance) and waits until the turn comes */ }
// `RateLimiter` in `hoga-core` implements `Limiter`. Tests plug in other implementations.
```

The client (`Kis<M>`) has the query path in every mode and the mutation path only in modes where `M: OrdersAllowed` (KIS-CLIENT-6).

Inside the mutation path a failure is handled as `MutationFailure` (`NotPlaced` or `OutcomeUnknown`). This type does not implement `From<Error>`, so code that just passes an error along with `?` does not compile, and for every error it must be decided whether the order went out (ADR-0007).

A response is read once to judge it and once to decode it. Both passes read only the fields they need and skip the rest, and strings are borrowed from the body instead of being allocated per field. Fields are read as "a string or not a string" so that the whole decode does not fail when the broker changes the type of a field.

Queries and mutations are sent with different HTTP clients. The query client reuses connections; the mutation client keeps no connections and opens a new one for every request. An HTTP library resends a request on its own only when it hits a broken connection that was reused, so that path cannot occur in the mutation client (ADR-0014).

## Requirements

### Building requests

- **KIS-HTTP-1**: The base URL follows the environment. Paper trading is `https://openapivts.koreainvestment.com:29443` and live is `https://openapi.koreainvestment.com:9443`.
- **KIS-HTTP-2**: The base URL can be changed on the builder. A changed URL must be `https`. `http` is allowed only when the host is a loopback address. Any other `http` URL is a `Configuration` error.
- **KIS-HTTP-3**: Every API request carries the headers `authorization` (`Bearer <token>`), `appkey`, `appsecret`, `tr_id`, `custtype` (`P`) and `content-type` (`application/json; charset=utf-8`).
- **KIS-HTTP-4**: `user-agent` is `hoga-kis/<version>`. It contains no information that can identify the user.
- **KIS-HTTP-5**: Query parameters are sent in the URL's query string, and the parameters of a mutation are sent as a JSON body. Values in the query string are percent-encoded.
- **KIS-HTTP-6**: Redirects are not followed. A redirect response is handled as an error per KIS-HTTP-34.
- **KIS-HTTP-7**: The proxy environment variables (`HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`) are not read.
- **KIS-HTTP-8**: No setting is provided that turns off certificate verification.

### Connections

- **KIS-HTTP-10**: A connection that has gone 3 seconds without a request is not reused; it is closed. The server drops idle connections after about 5 seconds.
- **KIS-HTTP-11**: A mutation is not sent on a connection from the pool; it is sent on a newly opened connection. That connection is closed after the response is received.
- **KIS-HTTP-12**: A query reuses connections from the pool.
- **KIS-HTTP-13**: When the client and all of its clones are dropped, every open connection is closed.

### Timeouts

- **KIS-HTTP-20**: The connect timeout defaults to 10 seconds and the request timeout defaults to 30 seconds. A value of 0 is a `Configuration` error.
- **KIS-HTTP-21**: The request timeout applies to a single attempt. It runs from the moment sending of the request begins until the whole response body has been received.
- **KIS-HTTP-22**: Time spent waiting in the rate limiter and time spent waiting to obtain a token do not count toward the request timeout.
- **KIS-HTTP-23**: When the response body exceeds 16MiB, reading stops and a `Decode` error is returned. When `content-length` exceeds the limit, reading stops before it starts. For a mutation, KIS-HTTP-46 applies. The token issuance response is read the same way, up to 64KiB.

### Judging responses

- **KIS-HTTP-30**: A response is a success only when the HTTP status is 200, the body is a JSON object, and `rt_cd` is the string `"0"`.
- **KIS-HTTP-31**: When the body is a JSON object and `rt_cd` is a string other than `"0"`, it is a broker error, whatever the HTTP status. `msg_cd` is preserved as the code and `msg1` as the message.
- **KIS-HTTP-32**: When the body is a JSON object, has no `rt_cd` and has a string `error_code`, it is a broker error. `error_code` is preserved as the code and `error_description` as the message.
- **KIS-HTTP-33**: The kind of a broker error follows the table in the "Errors" section below. A code that is not in the table is `Other`.
- **KIS-HTTP-34**: When none of the three cases above applies, the response is classified by HTTP status. 200 is `Decode`, 401 and 403 are `Auth`, 429 is `RateLimited`, the 500s are `Transport`, and anything else is `Other`. The error keeps the HTTP status code (`Error::http_status`).
- **KIS-HTTP-35**: When the contents of a success response cannot be decoded into the caller's type, it is a `Decode` error. The error holds only the request path and the location of the field that failed, not the body.
- **KIS-HTTP-36**: The value of the `tr_cont` header of a success response is returned to the caller along with the response.
- **KIS-HTTP-39**: When requesting the next page of a continuation, the request header `tr_cont` is sent as `N`. The request for the first page does not carry this header.
- **KIS-HTTP-37**: This layer does not judge whether the contents of a success response are empty. Some APIs respond with success even for a symbol that does not exist, so each feature's spec defines how "no result" is determined.
- **KIS-HTTP-38**: A broker error (KIS-HTTP-31, 32) also records the broker name `kis` (`BrokerError::broker`).

### Queries and mutations

- **KIS-HTTP-40**: Every request is either a query or a mutation at compile time. The code path that retries accepts only the query type, and code that passes a mutation to that path does not compile.
- **KIS-HTTP-41**: A request passes through the rate limiter just before it is sent. Every retry passes through the limiter again.
- **KIS-HTTP-42**: Among requests waiting in the limiter, mutations go out before queries (ADR-0009). Mutations wait for their turn as `Urgent` and queries as `Normal` (CORE-RATE-10).
- **KIS-HTTP-57**: The default request interval is 1 second for paper trading and 50ms for live. The grounds are in "Rate limits" in [kis](../brokers/kis.md).
- **KIS-HTTP-43**: A mutation goes out on the network exactly once. Neither hoga nor the HTTP library hoga uses resends it.
- **KIS-HTTP-44**: When a mutation fails before a connection is established (rejection by the limiter, failure to obtain a token, name resolution failure, connection failure, TLS handshake failure), an error with the kind of that cause is returned. The order did not go out.
- **KIS-HTTP-45**: When a mutation receives a broker error per KIS-HTTP-31 or KIS-HTTP-32, an error with that kind is returned. The broker rejected it. A code that is not in the common classification (`Other`) becomes `OrderRejected` (KIS-ORDER-16 in kis-order).
- **KIS-HTTP-46**: When, after sending of a mutation has begun, the outcome cannot be judged by any of KIS-HTTP-30, 31 or 32, an `OrderOutcomeUnknown` error is returned. This covers a timeout, a dropped connection, a response with a missing or unparseable body, and a response that is too large.
- **KIS-HTTP-47**: When a mutation is judged a success but its contents cannot be decoded into the type (KIS-HTTP-35), an `OrderOutcomeUnknown` error is returned. The order was accepted, but its order number is not known.
- **KIS-HTTP-48**: When the future of a mutation is dropped before sending (while obtaining a token or waiting in the limiter), the request does not go out.
- **KIS-HTTP-49**: When the future of a mutation is dropped after sending has begun, the request-response exchange runs to completion in a separate task, and its result (on success, the fact that a response was received and the order number; on failure, the error kind) is recorded in `tracing` (KIS-ORDER-19 in kis-order). This task finishes within the request timeout.
- **KIS-HTTP-54**: "Sending begins" at the point where establishing the connection starts. Between the limiter granting a turn and that point there is no await point.
- **KIS-HTTP-55**: When the future of a query is dropped, the exchange in progress is aborted too.
- **KIS-HTTP-56**: The error of a mutation also records whether the request was definitely not placed (`Error::order_definitely_not_placed()`, ADR-0007). It is true for the errors of KIS-HTTP-44 and KIS-HTTP-45 and false for the errors of KIS-HTTP-46 and KIS-HTTP-47. It is false for the errors of queries. This value is not inferred from the kind; it is set where the error is created.
- **KIS-HTTP-58**: The `OrderOutcomeUnknown` error of a mutation holds the time at which sending of the request began (`Error::order_sent_at`). It is measured with this program's clock after the limiter grants a turn and just before the request is sent out. Errors that failed before sending do not have it. The caller uses this time to find the order in the order history (KIS-ORDER-60~64 in kis-order).

### Retrying queries

- **KIS-HTTP-50**: A query is retried on errors for which `Error::is_retryable` is true (`Transport`, `RateLimited`). It is not retried for any other kind. The number of attempts and the delays follow `RetryPolicy` (CORE-RETRY-1~3). The single resend after a token rejection (KIS-AUTH-51) is separate from these retries.
- **KIS-HTTP-59**: A refusal by this client's own rate limiter (`WhenLimited::Reject`, CORE-RATE-13) is not retried. The `RateLimited` error is returned at once and nothing is sent. The caller chose an error over a wait, and a retry delay would be that wait. A `RateLimited` error that the broker returned is still retried per KIS-HTTP-50.
- **KIS-HTTP-51, KIS-HTTP-52**: Moved to [core-retry](core-retry.md), because the retry delay and the default policy do not depend on a broker. These identifiers are not reused.
- **KIS-HTTP-53**: When the last attempt fails too, the error of the last attempt is returned. The number of retries is recorded in `tracing`.

KIS-AUTH-51 in kis-auth (resending a query once when the token is invalid) is separate from this policy and does not count toward the attempts.

### Logging

- **KIS-HTTP-60**: A `tracing` span is created for every request. It holds the HTTP method, the path (without the query string), `tr_id`, whether the request is a query or a mutation, the attempt number, the HTTP status, `rt_cd`, `msg_cd`, `gt_uid` and the elapsed time.
- **KIS-HTTP-61**: The headers, body and query string of requests and responses are not logged at any log level.
- **KIS-HTTP-62**: Errors do not hold the URL's query string, headers or body. When an HTTP library error is attached as the source, the URL is stripped from it.
- **KIS-HTTP-63**: When a transport failure (`Transport`) is caused by a timeout, `Error::is_timeout` is true; when it is caused by failing to establish a connection, `Error::is_connect` is true.

## Errors

The classification of broker error codes. Only codes common to all requests are listed. Codes that belong to a feature, such as order rejections, are added in that feature's spec.

| Code | Meaning | Kind |
|---|---|---|
| `EGW00201` | Rate limit exceeded | `RateLimited` |
| `EGW00121` | Invalid token | `Auth` (KIS-AUTH-50~52 in kis-auth) |
| `EGW00123` | Expired token | `Auth` (KIS-AUTH-50~52 in kis-auth) |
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
- **HTTP version**: The server supports HTTP/1.1 only. One connection handles one request at a time, so there are as many connections as queries sent concurrently.
- **Slow responses**: Responses were measured to take 3–5 seconds during market hours. The default request timeout of 30 seconds is well above that. Lowering the timeout below 5 seconds makes mutations end in an unknown outcome often during market hours. The documentation states this.
- **`rt_cd` that is not a string**: The number `0` is not treated as success, and other numbers are not treated as broker errors. The response is classified by HTTP status per KIS-HTTP-34, and for a mutation the outcome is unknown.
- **A success-shaped response that is not HTTP 200**: Even when the body's `rt_cd` is `"0"`, the response is not a success unless the HTTP status is 200. KIS-HTTP-34 applies.
- **A body that is not UTF-8**: It cannot be parsed as JSON, so KIS-HTTP-34 applies.
- **Process exit during a mutation**: KIS-HTTP-49 holds only while the process is alive. If the process exits, the outcome cannot be known and nothing is logged.
- **Connection cost of mutations**: Because of KIS-HTTP-11, every mutation opens a new TLS connection. It is slower by that much, but it prevents an order from being sent on a broken connection and ending in an unknown outcome, and it prevents the HTTP library from resending the request. No setting is provided to reuse connections. The cost of a new connection measured against the paper server has a median of 25ms ([broker facts](../brokers/kis.md)).
- **Task spawn cost of mutations**: Because of KIS-HTTP-49, every mutation spawns one task and receives the result over a channel. The cost of these two alone, measured separately, is about 250ns per request (2026-12-17, Apple Silicon, tokio 1.x, mean of 200,000 runs). That is one hundred-thousandth of the 25ms cost of a new connection.
- **Runtime shutdown**: When the user's runtime shuts down, the task of KIS-HTTP-49 is aborted with it. This is the same case as process exit.
- **Reading twice to judge**: A response is read twice, once to judge it and once to decode it. Merging the two into one pass would require every feature to read the judging fields as well, which would scatter the judging rules. The read skips without allocating, so it costs about one scan of the body.

## Verification

Requirements verified by code review: KIS-HTTP-7, 8, 40, 54. KIS-HTTP-7 is not tested because a test that changes the environment variables of the process needs `unsafe`. KIS-HTTP-8 is a setting that does not exist, KIS-HTTP-40 concerns types inside the crate and so cannot have a `compile_fail` example, and KIS-HTTP-54 is the structure of the code.

KIS-HTTP-10, 11 and 43 depend on the behaviour of the HTTP library, so they are tested with a fake server that counts the connections and requests it receives (ADR-0014).

- Whether a mutation arrives exactly once when the fake server drops the connection without responding
- Whether a new connection is opened when a mutation is sent right after a query has created a connection
- Whether the fake server receives the whole request when the future of a mutation is dropped before the response, and receives nothing when the future is dropped while waiting in the limiter
- Whether a connection that has passed the idle time is not reused

The tests were also checked to fail when the implementation is deliberately broken. Sending mutations with the query client fails the test of KIS-HTTP-11, not spawning the task fails the test of KIS-HTTP-49, treating a connection failure as an unknown outcome fails the test of KIS-HTTP-44, and waiting for the limiter inside the task fails the test of KIS-HTTP-48.

The following requirements have no automated test.

- KIS-HTTP-7 (proxy environment variables): Testing it requires changing the environment variables of the process, which needs `unsafe` and is forbidden. It is implemented by turning the proxy off when the HTTP client is created.
- KIS-HTTP-8 (certificate verification): The absence of a setting to turn it off leaves nothing to test. The fake server does not use TLS, so TLS handshake failure is not tested either.
- The connect timeout part of KIS-HTTP-44: It needs an address that does not respond, so it cannot be tested reliably. Connection refusal is tested. If the request timeout expires first while connecting, the error is classified as an unknown outcome, which is a misclassification on the safe side.

## Open questions

- The defaults for query retries (KIS-HTTP-52) were chosen without evidence. The measurement in which `EGW00201` occurred even with evenly spaced requests shows that retries are needed, but the number of attempts and the delays will be set by measuring during market hours once the limiter is implemented.
- Whether slow responses during market hours are caused by server load or by a delay imposed after exceeding the limit. If the latter, responses should be fast as long as the limiter keeps within the limit.
- The values `tr_cont` takes in a continuation. To be verified when a query spanning several pages is first implemented.
- Whether the behaviour above is the same in the live environment.
