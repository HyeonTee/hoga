# Kiwoom HTTP layer

- Status: Draft
- Related ADRs: ADR-0007, ADR-0009, ADR-0010, ADR-0011, ADR-0012, ADR-0014
- Broker facts: [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-HTTP-1~8, 10~13, 20~23, 30~39, 40~50, 53~59, 60~64, the builder's setting methods ([kiwoom-client](kiwoom-client.md)) |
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

Requests are divided into queries and mutations by type.

```rust
/// Each kind fixes its payload and its priority. Both kinds are sent as `POST` with a JSON
/// body, so the HTTP method does not tell them apart; the type does.
pub(crate) trait Kind { type Payload; const CLASS: RequestClass; }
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
pub(crate) struct Raw { /* path, body, next key */ }

/// Supplies the `authorization` header value for a request. The kiwoom-auth implementation plugs in.
pub(crate) trait TokenSource { /* returns the header value of the currently usable token; is told which token the broker rejected */ }
/// Decides when a request may be sent. The limiter plugs in.
pub(crate) trait Limiter { /* takes the class (query, mutation, issuance) and the API ID, and waits until the turn comes */ }
/// One `RateLimiter` for each API ID, created the first time that API is called (KIWOOM-HTTP-64).
pub(crate) struct ApiLimiters { /* ... */ }
// `RateLimiter` in `hoga-core` implements `Limiter` too, as one limiter for every API.
```

The client (`Kiwoom<M>`) has the query path in every mode and the mutation path only in modes where `M: OrdersAllowed` (KIWOOM-CLIENT-6).

Inside the mutation path a failure is handled as `MutationFailure` (`NotPlaced` or `OutcomeUnknown`). This type does not implement `From<Error>`, so code that just passes an error along with `?` does not compile, and for every error it must be decided whether the order went out (ADR-0007).

A response is read once to judge it and once to decode it. Both passes read only the fields they need and skip the rest, and strings are borrowed from the body instead of being allocated per field. Fields are read as "a string or not a string" so that the whole decode does not fail when the broker changes the type of a field.

Queries and mutations are sent with different HTTP clients. The query client reuses connections; the mutation client keeps no connections and opens a new one for every request. An HTTP library resends a request on its own only when it hits a broken connection that was reused, so that path cannot occur in the mutation client (ADR-0014).

A query is a `POST` at this broker. The HTTP library does not treat `POST` as safe to resend, and hoga does not rely on the method either: only the code path that takes `Request<Query>` retries.

## Requirements

### Building requests

- **KIWOOM-HTTP-1**: The base URL follows the environment. Paper trading is `https://mockapi.kiwoom.com` and live is `https://api.kiwoom.com`.
- **KIWOOM-HTTP-2**: The base URL can be changed on the builder. A changed URL must be `https`. `http` is allowed only when the host is a loopback address. Any other `http` URL is a `Configuration` error.
- **KIWOOM-HTTP-3**: Every API request carries the headers `authorization` (`Bearer <token>`), `api-id` (the API ID) and `content-type` (`application/json;charset=UTF-8`). The app key and app secret are not sent with API requests; they appear only in the token issuance request (KIWOOM-AUTH-10).
- **KIWOOM-HTTP-4**: `user-agent` is `hoga-kiwoom/<version>`. It contains no information that can identify the user.
- **KIWOOM-HTTP-5**: Every API request is a `POST` whose parameters are sent as a JSON body, for queries and mutations alike. The URL carries no query string.
- **KIWOOM-HTTP-6**: Redirects are not followed. A redirect response is handled as an error per KIWOOM-HTTP-34.
- **KIWOOM-HTTP-7**: The proxy environment variables (`HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`) are not read.
- **KIWOOM-HTTP-8**: No setting is provided that turns off certificate verification.

### Connections

- **KIWOOM-HTTP-10**: A connection that has gone 3 seconds without a request is not reused; it is closed. The server was measured to attach `connection: close` to every response, so in practice a connection serves one request; the idle time only bounds how long a connection is kept if the server stops doing that.
- **KIWOOM-HTTP-11**: A mutation is not sent on a connection from the pool; it is sent on a newly opened connection. That connection is closed after the response is received.
- **KIWOOM-HTTP-12**: A query reuses connections from the pool.
- **KIWOOM-HTTP-13**: When the client and all of its clones are dropped, every open connection is closed.

### Timeouts

- **KIWOOM-HTTP-20**: The connect timeout defaults to 10 seconds and the request timeout defaults to 30 seconds. A value of 0 is a `Configuration` error.
- **KIWOOM-HTTP-21**: The request timeout applies to a single attempt. It runs from the moment sending of the request begins until the whole response body has been received.
- **KIWOOM-HTTP-22**: Time spent waiting in the rate limiter and time spent waiting to obtain a token do not count toward the request timeout.
- **KIWOOM-HTTP-23**: When the response body exceeds 16MiB, reading stops and a `Decode` error is returned. When `content-length` exceeds the limit, reading stops before it starts. For a mutation, KIWOOM-HTTP-46 applies. The token issuance response is read the same way, up to 64KiB.

### Judging responses

- **KIWOOM-HTTP-30**: A response is a success only when the HTTP status is 200, the body is a JSON object, and `return_code` is `0`. `return_code` is read as a number, or as a string made of digits only.
- **KIWOOM-HTTP-31**: When the body is a JSON object and `return_code` is a number other than `0` (in either form of KIWOOM-HTTP-30), it is a broker error, whatever the HTTP status. `return_msg` is preserved whole as the message. The code is the detailed code embedded in the message: the digits of the last `[NNNN:` in it, where `NNNN` is 3 to 5 digits.
- **KIWOOM-HTTP-32**: When a broker error per KIWOOM-HTTP-31 has no detailed code in its message, the code is `return_code` written as digits. Its kind is `RateLimited` when the HTTP status is 429 and `Other` otherwise.
- **KIWOOM-HTTP-33**: The kind of a broker error with a detailed code follows the table in the "Errors" section below. A code that is not in the table is `Other`.
- **KIWOOM-HTTP-34**: When neither KIWOOM-HTTP-30 nor KIWOOM-HTTP-31 applies (the body is not a JSON object, `return_code` is missing or is not a number, or `return_code` is `0` with an HTTP status other than 200), the response is classified by HTTP status. 200 is `Decode`, 401 and 403 are `Auth`, 429 is `RateLimited`, the 500s are `Transport`, and anything else is `Other`. The error keeps the HTTP status code (`Error::http_status`).
- **KIWOOM-HTTP-35**: When the contents of a success response cannot be decoded into the caller's type, it is a `Decode` error. The error holds only the request path and the location of the field that failed, not the body.
- **KIWOOM-HTTP-36**: When a success response has the header `cont-yn` with the value `Y` and a `next-key` header of 1 to 256 bytes, the next key is returned to the caller along with the response. In every other case the response is the last page.
- **KIWOOM-HTTP-39**: The next page is requested by sending the same request with the headers `cont-yn: Y` and `next-key` set to the key of KIWOOM-HTTP-36. The request for the first page carries neither header. A next key can only be obtained from a response, so a request for a next page cannot be built from a value the caller made up.
- **KIWOOM-HTTP-37**: This layer does not judge whether the contents of a success response are empty. Kiwoom responds with success and empty fields for a symbol that does not exist, so each feature's spec defines how "no result" is determined.
- **KIWOOM-HTTP-38**: A broker error (KIWOOM-HTTP-31, 32) also records the broker name `kiwoom` (`BrokerError::broker`).

### Queries and mutations

- **KIWOOM-HTTP-40**: Every request is either a query or a mutation at compile time. The code path that retries accepts only the query type, and code that passes a mutation to that path does not compile.
- **KIWOOM-HTTP-41**: A request passes through the rate limiter of its API (KIWOOM-HTTP-64) just before it is sent. Every retry passes through the limiter again.
- **KIWOOM-HTTP-42**: Among requests waiting in one limiter, mutations go out before queries (ADR-0009). Mutations wait for their turn as `Urgent` and queries as `Normal` (CORE-RATE-10). With one limiter per API this matters only when the caller supplied a single limiter for every API.
- **KIWOOM-HTTP-57**: The default request interval is 1 second for each API, in paper trading and in live. The paper value is the spacing at which the paper server accepted every call; the live value is the same only because live has not been measured. The grounds are in "Rate limits" in [kiwoom](../brokers/kiwoom.md).
- **KIWOOM-HTTP-64**: Each API ID has its own rate limiter, because Kiwoom counts calls per API: a call to one API does not wait for a call to another. The limiter of an API is created the first time that API is called, and clients of the same key and base URL share it (ADR-0009). A limiter the caller supplies on the builder is used for every API as one limiter.
- **KIWOOM-HTTP-43**: A mutation goes out on the network exactly once. Neither hoga nor the HTTP library hoga uses resends it.
- **KIWOOM-HTTP-44**: When a mutation fails before a connection is established (rejection by the limiter, failure to obtain a token, name resolution failure, connection failure, TLS handshake failure), an error with the kind of that cause is returned. The order did not go out.
- **KIWOOM-HTTP-45**: When a mutation receives a broker error per KIWOOM-HTTP-31, an error with that kind is returned. The broker rejected it. A code that is not in the common classification (`Other`) becomes `OrderRejected`.
- **KIWOOM-HTTP-46**: When, after sending of a mutation has begun, the outcome cannot be judged by KIWOOM-HTTP-30 or 31, an `OrderOutcomeUnknown` error is returned. This covers a timeout, a dropped connection, a response with a missing or unparseable body, and a response that is too large.
- **KIWOOM-HTTP-47**: When a mutation is judged a success but its contents cannot be decoded into the type (KIWOOM-HTTP-35), an `OrderOutcomeUnknown` error is returned. The order was accepted, but its order number is not known.
- **KIWOOM-HTTP-48**: When the future of a mutation is dropped before sending (while obtaining a token or waiting in the limiter), the request does not go out.
- **KIWOOM-HTTP-49**: When the future of a mutation is dropped after sending has begun, the request-response exchange runs to completion in a separate task, and its result (on success, the fact that a response was received and the order number `ord_no`; on failure, the error kind) is recorded in `tracing`. This task finishes within the request timeout.
- **KIWOOM-HTTP-54**: "Sending begins" at the point where establishing the connection starts. Between the limiter granting a turn and that point there is no await point.
- **KIWOOM-HTTP-55**: When the future of a query is dropped, the exchange in progress is aborted too.
- **KIWOOM-HTTP-56**: The error of a mutation also records whether the request was definitely not placed (`Error::order_definitely_not_placed()`, ADR-0007). It is true for the errors of KIWOOM-HTTP-44 and KIWOOM-HTTP-45 and false for the errors of KIWOOM-HTTP-46 and KIWOOM-HTTP-47. It is false for the errors of queries. This value is not inferred from the kind; it is set where the error is created.
- **KIWOOM-HTTP-58**: The `OrderOutcomeUnknown` error of a mutation holds the time at which sending of the request began (`Error::order_sent_at`). It is measured with this program's clock after the limiter grants a turn and just before the request is sent out. Errors that failed before sending do not have it. The response of an accepted mutation carries the same time. The caller uses this time to find the order in the order history.

### Retrying queries

- **KIWOOM-HTTP-50**: A query is retried on errors for which `Error::is_retryable` is true (`Transport`, `RateLimited`). It is not retried for any other kind. The number of attempts and the delays follow `RetryPolicy` (CORE-RETRY-1~3). The single resend after a token rejection (KIWOOM-AUTH-51) is separate from these retries.
- **KIWOOM-HTTP-59**: A refusal by this client's own rate limiter (`WhenLimited::Reject`, CORE-RATE-13) is not retried. The `RateLimited` error is returned at once and nothing is sent. The caller chose an error over a wait, and a retry delay would be that wait. A `RateLimited` error that the broker returned is still retried per KIWOOM-HTTP-50.
- **KIWOOM-HTTP-53**: When the last attempt fails too, the error of the last attempt is returned. The number of retries is recorded in `tracing`.

KIWOOM-AUTH-51 in kiwoom-auth (resending a query once when the token is invalid) is separate from this policy and does not count toward the attempts.

### Logging

- **KIWOOM-HTTP-60**: A `tracing` span is created for every request. It holds the path, the API ID, whether the request is a query or a mutation, the attempt number, the HTTP status, the broker's code (the detailed code when there is one), the outcome and the elapsed time.
- **KIWOOM-HTTP-61**: The headers and bodies of requests and responses are not logged at any log level. The next key is a header and is not logged either.
- **KIWOOM-HTTP-62**: Errors do not hold headers or bodies. When an HTTP library error is attached as the source, the URL is stripped from it.
- **KIWOOM-HTTP-63**: When a transport failure (`Transport`) is caused by a timeout, `Error::is_timeout` is true; when it is caused by failing to establish a connection, `Error::is_connect` is true.

## Errors

The classification of broker error codes. Only codes common to all requests are listed. Codes that belong to a feature, such as order rejections, are added in that feature's spec.

| Code | Meaning | Kind |
|---|---|---|
| `1700`, `1701`, `1702` | Rate limit exceeded: per API, in total, per group of APIs | `RateLimited` |
| `8005` | Invalid token | `Auth` (KIWOOM-AUTH-50~52 in kiwoom-auth) |
| `8103` | Token or device authentication failed | `Auth` (KIWOOM-AUTH-50~52 in kiwoom-auth) |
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
- **Process exit during a mutation**: KIWOOM-HTTP-49 holds only while the process is alive. If the process exits, the outcome cannot be known and nothing is logged.
- **Connection cost of mutations**: Because of KIWOOM-HTTP-11, every mutation opens a new TLS connection. It is slower by that much, but it prevents an order from being sent on a broken connection and ending in an unknown outcome, and it prevents the HTTP library from resending the request. No setting is provided to reuse connections. At this broker queries pay the same cost, because the server closes every connection.
- **Task spawn cost of mutations**: Because of KIWOOM-HTTP-49, every mutation spawns one task and receives the result over a channel. The cost of these two alone, measured separately, is about 250ns per request (2026-12-17, Apple Silicon, tokio 1.x, mean of 200,000 runs). That is negligible next to the cost of a new connection.
- **Runtime shutdown**: When the user's runtime shuts down, the task of KIWOOM-HTTP-49 is aborted with it. This is the same case as process exit.
- **Reading twice to judge**: A response is read twice, once to judge it and once to decode it. Merging the two into one pass would require every feature to read the judging fields as well, which would scatter the judging rules. The read skips without allocating, so it costs about one scan of the body.

## Verification

Requirements verified by code review: KIWOOM-HTTP-7, 8, 40, 54. KIWOOM-HTTP-7 is not tested because a test that changes the environment variables of the process needs `unsafe`. KIWOOM-HTTP-8 is a setting that does not exist, KIWOOM-HTTP-40 concerns types inside the crate and so cannot have a `compile_fail` example, and KIWOOM-HTTP-54 is the structure of the code.

KIWOOM-HTTP-10, 11 and 43 depend on the behaviour of the HTTP library, so they are tested with a fake server that counts the connections and requests it receives (ADR-0014).

- Whether a mutation arrives exactly once when the fake server drops the connection without responding
- Whether a new connection is opened when a mutation is sent right after a query has created a connection
- Whether the fake server receives the whole request when the future of a mutation is dropped before the response, and receives nothing when the future is dropped while waiting in the limiter
- Whether a connection that has passed the idle time is not reused

The tests were also checked to fail when the implementation is deliberately broken. Sending mutations with the query client fails the test of KIWOOM-HTTP-11, not spawning the task fails the test of KIWOOM-HTTP-49, treating a connection failure as an unknown outcome fails the test of KIWOOM-HTTP-44, and waiting for the limiter inside the task fails the test of KIWOOM-HTTP-48.

The following requirements have no automated test.

- KIWOOM-HTTP-7 (proxy environment variables): Testing it requires changing the environment variables of the process, which needs `unsafe` and is forbidden. It is implemented by turning the proxy off when the HTTP client is created.
- KIWOOM-HTTP-8 (certificate verification): The absence of a setting to turn it off leaves nothing to test. The fake server does not use TLS, so TLS handshake failure is not tested either.
- The connect timeout part of KIWOOM-HTTP-44: It needs an address that does not respond, so it cannot be tested reliably. Connection refusal is tested. If the request timeout expires first while connecting, the error is classified as an unknown outcome, which is a misclassification on the safe side.

## Open questions

- The length of the window the server counts calls in, and the total and per-group limits. The paper server's behaviour was irregular for spacings under one second ([broker facts](../brokers/kiwoom.md)).
- Whether any response ever carries `return_code` as a string. Kiwoom's own client accepts both forms; only the token issuance limit was seen as a string.
- Whether `8103` always means the token should be replaced. It also covers device authentication, where a new token does not help; KIWOOM-AUTH-51 limits the cost to one resend.
- How order rejections are reported, and their codes.
- Whether the behaviour above is the same in the live environment.
