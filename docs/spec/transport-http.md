# HTTP transport shared by the broker crates

- Status: Implemented
- Related ADRs: ADR-0007, ADR-0009, ADR-0010, ADR-0011, ADR-0012, ADR-0014, ADR-0016

## Scope

Covers what `hoga-transport` does when a broker crate sends a request: connections and timeouts, the distinction between queries and mutations, retries, what happens when the broker rejects the token, and what is logged. The broker crates use this unchanged.

Does not cover:

- The endpoints, the headers of a request, how a response is judged a success or a broker error, how the next page is asked for, and the default request interval. Each broker's HTTP spec covers them ([kis-http](kis-http.md), [kiwoom-http](kiwoom-http.md)).
- How a token is obtained and refreshed. [transport-auth](transport-auth.md) covers it.
- The behaviour of the rate limiter and of the retry policy. [core-rate-limiter](core-rate-limiter.md) and [core-retry](core-retry.md) cover them.

The requirements were moved here from KIS-HTTP and KIWOOM-HTTP when the code of the two crates was merged, and keep their numbers: TRANSPORT-HTTP-43 is what KIS-HTTP-43 and KIWOOM-HTTP-43 were. TRANSPORT-HTTP-70 to 72 were KIS-AUTH-50 to 52 and KIWOOM-AUTH-50 to 52. A number that both this spec and a broker's spec use (5, 34, 36, 60 to 62) is split: this spec has the part every broker shares, and the broker's spec has what is particular to it.

## Public API

`hoga-transport` is not for use by programs and makes no promise of stability (ADR-0016). This is what the broker crates build on.

```rust
/// What one broker's HTTP API does differently from another's.
pub trait Protocol: Send + Sync + 'static {
    /// What a response says about the next page of a paginated query.
    type Page;
    const USER_AGENT: &'static str;
    /// The span field that receives the broker's error code.
    const CODE_FIELD: &'static str;
    fn span(&self, class: RequestClass, method: &Method, path: &'static str, api: &'static str, attempt: u32) -> Span;
    fn headers(&self, api: &'static str, authorization: HeaderValue) -> HeaderMap;
    fn page(&self, headers: &HeaderMap) -> Self::Page;
    fn judge(&self, http_status: u16, body: &[u8]) -> Judgement;
    fn is_token_rejected(&self, error: &Error) -> bool;
    fn accepted_order_number(&self, body: &[u8]) -> Option<String>;
}

pub enum Judgement { Success, Rejected(Error), Unjudged(Error) }

/// May be sent more than once.
pub struct Query { path, api, method, url, headers, body }
/// Sent once only.
pub struct Mutation { path, api, method, url, headers, body }

impl<P: Protocol> Transport<P> {
    pub fn new(config: &HttpConfig, protocol: P, tokens: Arc<dyn TokenSource>, limiter: Arc<dyn Limiter>) -> Result<Self>;
    /// Can be retried. The caller decodes with `Raw::decode`.
    pub async fn query(&self, query: &Query) -> Result<Raw<P::Page>>;
    /// Sent once only.
    pub async fn mutate<T>(&self, mutation: Mutation) -> Result<Response<T, P::Page>>;
    /// A public file from outside the broker's API: no key, no token, no rate limiter.
    pub async fn download(&self, url: &Url, limit: usize) -> Result<Vec<u8>>;
}

/// A validated endpoint address, and the timeouts and retry policy.
pub struct BaseUrl(/* ... */);
pub struct HttpConfig { base_url, connect_timeout, request_timeout, pool_idle_timeout, retry }

/// Decides when a request may be sent. `RateLimiter` in `hoga-core` implements it.
pub trait Limiter { fn acquire(&self, class: RequestClass, api: &'static str) -> BoxFuture<'_, Result<()>>; }
```

With the `test-util` feature the crate also has the fake server the broker crates test against (`http::test_server`, ADR-0014).

## Internal structure

Inside the mutation path a failure is handled as `MutationFailure` (`NotPlaced` or `OutcomeUnknown`). This type does not implement `From<Error>`, so code that just passes an error along with `?` does not compile, and for every error it must be decided whether the order went out (ADR-0007).

Queries and mutations are sent with different HTTP clients. The query client reuses connections; the mutation client keeps no connections and opens a new one for every request. An HTTP library resends a request on its own only when it hits a broken connection that was reused, so that path cannot occur in the mutation client (ADR-0014).

## Requirements

### Building requests

- **TRANSPORT-HTTP-2**: The base URL must be `https`. `http` is allowed only when the host is a loopback address. Any other `http` URL is a `Configuration` error, and so is a URL with user information, a path, a query string or a fragment. The error does not repeat the address.
- **TRANSPORT-HTTP-5**: Values added to the URL's query string are percent-encoded.
- **TRANSPORT-HTTP-6**: Redirects are not followed. A redirect response is judged like any other response.
- **TRANSPORT-HTTP-7**: The proxy environment variables (`HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`) are not read.
- **TRANSPORT-HTTP-8**: No setting is provided that turns off certificate verification.

### Connections

- **TRANSPORT-HTTP-10**: A connection that has gone 3 seconds without a request is not reused; it is closed. Brokers drop idle connections after a few seconds, and a request sent on a connection the server has just closed fails.
- **TRANSPORT-HTTP-11**: A mutation is not sent on a connection from the pool; it is sent on a newly opened connection. That connection is closed after the response is received.
- **TRANSPORT-HTTP-12**: A query reuses connections from the pool.
- **TRANSPORT-HTTP-13**: When the client and all of its clones are dropped, every open connection is closed.

### Timeouts

- **TRANSPORT-HTTP-20**: The connect timeout defaults to 10 seconds and the request timeout defaults to 30 seconds. A value of 0 is a `Configuration` error.
- **TRANSPORT-HTTP-21**: The request timeout applies to a single attempt. It runs from the moment sending of the request begins until the whole response body has been received.
- **TRANSPORT-HTTP-22**: Time spent waiting in the rate limiter and time spent waiting to obtain a token do not count toward the request timeout.
- **TRANSPORT-HTTP-23**: When the response body exceeds 16MiB, reading stops and a `Decode` error is returned. When `content-length` exceeds the limit, reading stops before it starts. For a mutation, TRANSPORT-HTTP-46 applies. `read_body` reads any other response a broker crate receives the same way, up to the limit that crate gives.

### Judging responses

- **TRANSPORT-HTTP-34**: A response whose body says neither success nor error is classified by HTTP status. 200 is `Decode`, 401 and 403 are `Auth`, 429 is `RateLimited`, the 500s are `Transport`, and anything else is `Other`. The error holds the status and none of the body. When this applies is the broker's rule.
- **TRANSPORT-HTTP-35**: When the contents of a success response cannot be decoded into the caller's type, it is a `Decode` error. The error holds only the request path and the location of the field that failed, not the body.
- **TRANSPORT-HTTP-36**: What the broker's protocol reads from the headers of a success response about the next page is returned to the caller along with the response.
- **TRANSPORT-HTTP-73**: A response judged a success can be handed to the broker crate undecoded, with its body as received, so that the broker crate can pass on a response hoga has no type for. The body is not logged and does not appear in the response's `Debug` output.
- **TRANSPORT-HTTP-37**: The transport does not judge whether the contents of a success response are empty. Each feature's spec defines how "no result" is determined.

### Queries and mutations

- **TRANSPORT-HTTP-40**: Every request is either a query or a mutation at compile time. The code path that retries accepts only the query type, and code that passes a mutation to that path does not compile.
- **TRANSPORT-HTTP-41**: A request passes through the rate limiter just before it is sent, with its class and the broker's name for the API. Every retry passes through the limiter again.
- **TRANSPORT-HTTP-42**: Among requests waiting in the limiter, mutations go out before queries (ADR-0009). Mutations wait for their turn as `Urgent` and queries as `Normal` (CORE-RATE-10).
- **TRANSPORT-HTTP-43**: A mutation goes out on the network exactly once. Neither hoga nor the HTTP library hoga uses resends it.
- **TRANSPORT-HTTP-44**: When a mutation fails before a connection is established (rejection by the limiter, failure to obtain a token, name resolution failure, connection failure, TLS handshake failure), an error with the kind of that cause is returned. The order did not go out.
- **TRANSPORT-HTTP-45**: When the broker answers a mutation with an error, an error with that kind is returned. The broker rejected it. A code that is not in the common classification (`Other`) becomes `OrderRejected`, with the broker's code and message unchanged.
- **TRANSPORT-HTTP-46**: When, after sending of a mutation has begun, the broker's protocol cannot judge the outcome a success or a broker error, an `OrderOutcomeUnknown` error is returned. This covers a timeout, a dropped connection, a response with a missing or unparseable body, and a response that is too large.
- **TRANSPORT-HTTP-47**: When a mutation is judged a success but its contents cannot be decoded into the type (TRANSPORT-HTTP-35), an `OrderOutcomeUnknown` error is returned. The order was accepted, but its order number is not known.
- **TRANSPORT-HTTP-74**: A mutation can also be sent without decoding its response: the accepted response is returned as in TRANSPORT-HTTP-73, with the time sending began. It is sent once and fails as any mutation does (TRANSPORT-HTTP-43 to 46, 56, 58); TRANSPORT-HTTP-47 does not apply, since nothing is decoded.
- **TRANSPORT-HTTP-75**: A mutation is sent to the address it carries, with its own headers on top of those of the broker's protocol, so that a broker can put an order ID in the path and name the account in a header. The header that closes the connection (TRANSPORT-HTTP-11) is set after them and cannot be replaced. `path` is what logs and errors show; it need not be the path of the address.
- **TRANSPORT-HTTP-76**: A mutation carries its HTTP method, and its body is optional, so that a broker whose cancel is a `DELETE` without a body can be served. Everything else about a mutation holds whatever the method is: it goes out exactly once (TRANSPORT-HTTP-43), and the span shows its method.
- **TRANSPORT-HTTP-48**: When the future of a mutation is dropped before sending (while obtaining a token or waiting in the limiter), the request does not go out.
- **TRANSPORT-HTTP-49**: When the future of a mutation is dropped after sending has begun, the request-response exchange runs to completion in a separate task, and its result (on success, the fact that a response was received and the order number the broker's protocol reads from the body; on failure, the error kind) is recorded in `tracing`. This task finishes within the request timeout.
- **TRANSPORT-HTTP-54**: "Sending begins" at the point where establishing the connection starts. Between the limiter granting a turn and that point there is no await point.
- **TRANSPORT-HTTP-55**: When the future of a query is dropped, the exchange in progress is aborted too.
- **TRANSPORT-HTTP-56**: The error of a mutation also records whether the request was definitely not placed (`Error::order_definitely_not_placed()`, ADR-0007). It is true for the errors of TRANSPORT-HTTP-44 and TRANSPORT-HTTP-45 and false for the errors of TRANSPORT-HTTP-46 and TRANSPORT-HTTP-47. It is false for the errors of queries. This value is not inferred from the kind; it is set where the error is created.
- **TRANSPORT-HTTP-58**: The `OrderOutcomeUnknown` error of a mutation holds the time at which sending of the request began (`Error::order_sent_at`). It is measured with this program's clock after the limiter grants a turn and just before the request is sent out. Errors that failed before sending do not have it. The response of an accepted mutation carries the same time. The caller uses this time to find the order in the order history.

### Retrying queries

- **TRANSPORT-HTTP-50**: A query is retried on errors for which `Error::is_retryable` is true (`Transport`, `RateLimited`). It is not retried for any other kind. The number of attempts and the delays follow `RetryPolicy` (CORE-RETRY-1~3). The single resend after a token rejection (TRANSPORT-HTTP-71) is separate from these retries.
- **TRANSPORT-HTTP-59**: A refusal by this client's own rate limiter (`WhenLimited::Reject`, CORE-RATE-13) is not retried. The `RateLimited` error is returned at once and nothing is sent. The caller chose an error over a wait, and a retry delay would be that wait. A `RateLimited` error that the broker returned is still retried per TRANSPORT-HTTP-50.
- **TRANSPORT-HTTP-53**: When the last attempt fails too, the error of the last attempt is returned. The number of retries is recorded in `tracing`.

### A rejected token

- **TRANSPORT-HTTP-70**: When the broker rejects the access token sent with a request, the token source is told which token was rejected, so that it is discarded (TRANSPORT-AUTH-36 in [transport-auth](transport-auth.md)). This happens for queries and for mutations, and for a mutation even when nobody is waiting for the result. Which responses mean a rejected token is the broker's rule.
- **TRANSPORT-HTTP-71**: A query whose token was rejected is sent once more with a new token. This happens at most once per query, however many times it is retried, and does not count toward the retry attempts. A second rejection, or a failure to obtain the new token, is returned as the error.
- **TRANSPORT-HTTP-72**: A mutation whose token was rejected is not sent again. The error says the order was definitely not placed.

### Logging

- **TRANSPORT-HTTP-60**: A `tracing` span is created for every attempt at a request. The broker's protocol names the span and its fields; the transport records the HTTP status, the outcome (`success`, `rejected`, `not_connected`, `undetermined`), the elapsed time and the broker's error code on it.
- **TRANSPORT-HTTP-61**: The headers, body and query string of requests and responses are not logged at any log level.
- **TRANSPORT-HTTP-62**: Errors do not hold the URL's query string, headers or body. When an HTTP library error is attached as the source, the URL is stripped from it.
- **TRANSPORT-HTTP-63**: When a transport failure (`Transport`) is caused by a timeout, `Error::is_timeout` is true; when it is caused by failing to establish a connection, `Error::is_connect` is true.

## Errors

The classification of transport failures.

| Situation | Query | Mutation |
|---|---|---|
| Name resolution, connection or TLS handshake failure | `Transport` (retried) | `Transport` (definitely not placed) |
| Connect timeout exceeded | `Transport` (retried) | `Transport` (definitely not placed) |
| Request timeout exceeded | `Transport` (retried) | `OrderOutcomeUnknown` |
| Connection dropped while sending or receiving | `Transport` (retried) | `OrderOutcomeUnknown` |
| A response that cannot be judged | TRANSPORT-HTTP-34 | `OrderOutcomeUnknown` |
| A broker error outside the common classification | `Other` | `OrderRejected` |

## Edge cases

- **HTTP version**: Only HTTP/1.1 is used. One connection handles one request at a time, so there are as many connections as queries sent concurrently.
- **Process exit during a mutation**: TRANSPORT-HTTP-49 holds only while the process is alive. If the process exits, the outcome cannot be known and nothing is logged.
- **Runtime shutdown**: When the user's runtime shuts down, the task of TRANSPORT-HTTP-49 is aborted with it. This is the same case as process exit.
- **Connection cost of mutations**: Because of TRANSPORT-HTTP-11, every mutation opens a new TLS connection. It is slower by that much, but it prevents an order from being sent on a broken connection and ending in an unknown outcome, and it prevents the HTTP library from resending the request. No setting is provided to reuse connections.
- **Task spawn cost of mutations**: Because of TRANSPORT-HTTP-49, every mutation spawns one task and receives the result over a channel. The cost of these two alone, measured separately, is about 250ns per request (2026-12-17, Apple Silicon, tokio 1.x, mean of 200,000 runs).
- **Reading twice to judge**: A response is read twice, once to judge it and once to decode it. Merging the two into one pass would require every feature to read the judging fields as well, which would scatter the judging rules.
- **A token rejected while another request already replaced it**: The token source discards only the token it is told about (TRANSPORT-AUTH-36), so a late rejection of an old token does not discard the new one.

## Verification

The tests run the transport against a fake server with a made-up broker protocol, so that nothing in them depends on one broker's formats. Each broker crate tests its own protocol (headers, judging, paging, span fields) against the same server.

Requirements verified by code review: TRANSPORT-HTTP-7, 8, 40, 54. TRANSPORT-HTTP-7 is not tested because a test that changes the environment variables of the process needs `unsafe`. TRANSPORT-HTTP-8 is a setting that does not exist, TRANSPORT-HTTP-40 is two separate types whose misuse cannot be shown without a test that must fail to compile inside the crate, and TRANSPORT-HTTP-54 is the structure of the code.

TRANSPORT-HTTP-10, 11 and 43 depend on the behaviour of the HTTP library, so they are tested with a fake server that counts the connections and requests it receives (ADR-0014).

- Whether a mutation arrives exactly once when the fake server drops the connection without responding
- Whether a new connection is opened when a mutation is sent right after a query has created a connection
- Whether the fake server receives the whole request when the future of a mutation is dropped before the response, and receives nothing when the future is dropped while waiting in the limiter
- Whether a connection that has passed the idle time is not reused

The connect timeout part of TRANSPORT-HTTP-44 has no automated test: it needs an address that does not respond, so it cannot be tested reliably. Connection refusal is tested. If the request timeout expires first while connecting, the error is classified as an unknown outcome, which is a misclassification on the safe side.
