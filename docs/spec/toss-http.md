# Toss HTTP layer

- Status: Draft
- Related ADRs: ADR-0007, ADR-0009, ADR-0010, ADR-0011, ADR-0012, ADR-0014, ADR-0022
- Broker facts: [docs/brokers/toss.md](../brokers/toss.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | TOSS-HTTP-1, 3~5, 30~34, 38, 57, 60~62, 64~69, the builder's setting methods ([toss-client](toss-client.md)) |

The numbering follows [kis-http](kis-http.md): a requirement with the same number covers the same subject at every broker. TOSS-HTTP-36 and 39 are not used, because Toss Securities returns the key of the next page in the body, where each feature reads it. TOSS-HTTP-65~69 have no counterpart.

## Scope

Covers:

- How a request is built (URL, headers, body)
- How a response is judged a success, and the classification of errors
- The default request interval of each group of APIs
- What is logged and what is not

Does not cover:

- How a token is obtained and refreshed. [toss-auth](toss-auth.md) covers it.
- Connections, timeouts, sending a mutation once, retries and what happens after a rejected token. [transport-http](transport-http.md) covers them.
- The behaviour of the rate limiter. [core-rate-limiter](core-rate-limiter.md) covers it.
- The parameters and response fields of individual APIs. Each feature's spec covers them.
- Realtime connections.

This layer is internal. The only part users see is the builder's settings ([toss-client](toss-client.md)).

## Internal structure

Requests are divided into queries and mutations by type and handed to the shared transport (`hoga_transport::http::Transport`), as in the other broker crates. Three things differ at this broker and need the shared transport to change (TOSS-HTTP-65):

- A query is a `GET` with a query string. A mutation is a `POST` to a path that can hold an order ID.
- Calls on an account carry the account in a header.
- The next page is named in the body, so the page type of the protocol is `()`.

```rust
pub(crate) struct Request<K: Kind> { /* path, group, account, K::Payload */ }

/// The template that is logged, and the path that is sent when a value was placed in it.
pub(crate) struct Path { /* ... */ }

/// What a mutation carries: a `POST` with a JSON body, or a `DELETE` without one.
pub(crate) enum Payload { Post(Vec<u8>), Delete }

/// What one rate limiter is for (TOSS-HTTP-64). `ApiGroup` is public ([toss-raw](toss-raw.md)):
/// a request holds one, so an API call cannot be put in the group of token issuance.
pub(crate) enum Group { Auth, Api(ApiGroup) }

/// One `RateLimiter` for each group (TOSS-HTTP-64).
pub(crate) struct GroupLimiters { /* ... */ }

struct Toss;
impl hoga_transport::http::Protocol for Toss { /* ... */ }
```

## Requirements

### Building requests

- **TOSS-HTTP-1**: The base URL is `https://openapi.tossinvest.com` in both modes.
- **TOSS-HTTP-3**: Every API request carries the header `authorization` (`Bearer <token>`). A request with a body carries `content-type: application/json`. The client ID and the client secret are not sent with API requests; they appear only in the token issuance request (TOSS-AUTH-10).
- **TOSS-HTTP-4**: `user-agent` is `hoga-toss/<version>`. It contains no information that can identify the user.
- **TOSS-HTTP-5**: A query is a `GET` whose parameters are sent in the query string, percent-encoded; this includes the `+` of a time zone offset. A mutation of hoga's own is a `POST` with a JSON body; a raw mutation can also be a `DELETE` without one ([toss-raw](toss-raw.md)).
- **TOSS-HTTP-66**: A request on an account carries the header `X-Tossinvest-Account` with the account's number (`accountSeq`) in decimal. A request that is not on an account does not carry it. The number comes from the account handle ([toss-account](toss-account.md)), so a request on an account cannot be built without one.
- **TOSS-HTTP-67**: A value placed in a path (an order ID) is percent-encoded as one path segment. A value that is empty, longer than 256 bytes, or a dot segment (`.` or `..`, which a URL reads as another path) is an `InvalidRequest` error and nothing is sent. The error does not show the value.

### Judging responses

- **TOSS-HTTP-30**: A response is a success only when the HTTP status is 200 and the body is a JSON object with a `result` member and no `error` member.
- **TOSS-HTTP-31**: When the body is a JSON object whose `error` member is an object with a string `code`, it is a broker error. `code` is kept as the broker's code and `message` as its message, both whole. `data` is not kept (TOSS-HTTP-62).
- **TOSS-HTTP-32**: A broker error with HTTP status 500 or above is not treated as a judgement of the request: a query gets a `Transport` error, which is retried, and a mutation gets `OrderOutcomeUnknown`. The documented 500 codes (`internal-error`, `maintenance`) do not say whether an order reached the order system. The `Transport` error keeps the broker's code and message; the `OrderOutcomeUnknown` error keeps them in its source.
- **TOSS-HTTP-33**: The kind of any other broker error follows the table in the "Errors" section below. A code that is not in the table is classified by HTTP status: 400 is `InvalidRequest`, 401 and 403 are `Auth`, 404 is `NotFound`, 429 is `RateLimited`, and anything else is `Other`, which the shared transport turns into `OrderRejected` for a mutation (TRANSPORT-HTTP-45). The broker says its codes may grow, so an unknown code is expected.
- **TOSS-HTTP-34**: When neither TOSS-HTTP-30 nor TOSS-HTTP-31 applies (the body is not a JSON object, or it has neither a `result` nor a readable `error`), the response is classified by HTTP status: 200 is `Decode`, 401 and 403 are `Auth`, 429 is `RateLimited`, the 500s are `Transport`, and anything else is `Other`. For a mutation the outcome is unknown. The error keeps the HTTP status code (`Error::http_status`).
- **TOSS-HTTP-69**: A response with the HTTP status 204 and an empty body is a success too, beside TOSS-HTTP-30: it is how the `DELETE` APIs answer ([toss-raw](toss-raw.md)). hoga's own calls all expect a `result`, so for them it is a success that cannot be decoded: `Decode` for a query, `OrderOutcomeUnknown` for an order or an amend (TOSS-ORDER-23), while a cancel, which reads nothing (TOSS-ORDER-42), succeeds.
- **TOSS-HTTP-38**: A broker error also records the broker name `toss` (`BrokerError::broker`).

### Rate limit

- **TOSS-HTTP-64**: Each group of APIs has its own rate limiter, because Toss Securities counts calls per client and group. Clients of the same client ID and base URL share the limiters (ADR-0009). A limiter the caller supplies on the builder is used for every API as one limiter.
- **TOSS-HTTP-57**: The default request interval of a group is one second divided by its documented limit, rounded up to the millisecond: `ACCOUNT` and `STOCK_ALL` 1 s, `AUTH`, `ASSET`, `STOCK` and `ORDER_HISTORY` 200 ms, `MARKET_DATA` 67 ms, `MARKET_DATA_CHART` 50 ms, `ORDER` 100 ms, and `ORDER_INFO` 334 ms. `ORDER_INFO` uses its limit of the first ten minutes of the session (3 a second) all day. TOSS-RAW-9 and 10 give the intervals of the groups that only raw calls use. The limiter spaces calls evenly and does not use the burst the server allows.
- **TOSS-HTTP-68**: The limit headers of a response (`X-RateLimit-Limit`, `X-RateLimit-Remaining`, `X-RateLimit-Reset`, `Retry-After`) are not used in v0.3. A 429 on a query is retried after the delay of the retry policy (TRANSPORT-HTTP-50).

### Shared transport

- **TOSS-HTTP-65**: The shared transport's mutation carries its full address and extra headers, as its query already does, so that a mutation can go to a path with an order ID and name the account. This changes `hoga-transport` in 0.3.0; KIS and Kiwoom pass the address they already build and no extra headers. The path kept for logs and errors is the template (`/api/v1/orders/{orderId}/cancel`), not the address.

### Logging

- **TOSS-HTTP-60**: A `tracing` span is created for every request. It holds the method, the path template, the group the API is limited in, whether the request is a query or a mutation, the attempt number, the HTTP status, the broker's code, the request ID the broker returned (`X-Request-Id`), the outcome and the elapsed time. An API is identified by its method and path template; Toss Securities gives its APIs no shorter name. The request ID identifies one call for the broker's support and holds nothing about the account. An ID longer than 128 bytes, or with a character that is not visible ASCII, is left out.
- **TOSS-HTTP-61**: The headers and bodies of requests and responses are not logged at any log level, with the one exception of the request ID of TOSS-HTTP-60. The account number and order IDs are not logged.
- **TOSS-HTTP-62**: Errors do not hold headers or bodies, and the `data` member of a broker error is not kept: it can repeat values of the request. When an HTTP library error is attached as the source, the URL is stripped from it.

## Errors

The classification of broker error codes ([broker facts](../brokers/toss.md)).

| Code | HTTP | Kind |
|---|---|---|
| `invalid-request`, `confirm-high-value-required`, `unsupported-content-type` | 400, 415 | `InvalidRequest` |
| `account-header-required`, `edge-blocked` | 400, 404, 414 | `InvalidRequest`. hoga built the request incorrectly |
| `unsupported-market` | 400 | `Unsupported` |
| `invalid-token`, `expired-token`, `token-revoked` | 401 | `Auth` (TOSS-AUTH-50, TRANSPORT-HTTP-70~72) |
| `edge-blocked`, `login-user-not-found` | 401 | `Auth` |
| `ip-not-allowed`, `edge-blocked`, `forbidden` | 403 | `Auth` |
| `stock-not-found`, `account-not-found`, `order-not-found` | 404 | `NotFound` |
| `already-filled`, `already-canceled`, `already-modified`, `already-rejected`, `already-processing`, `opposite-pending-order-exists` | 409 | `OrderRejected` |
| `order-hours-closed` | 422 | `MarketClosed` |
| `insufficient-buying-power`, `insufficient-sellable-quantity`, `price-out-of-range`, `stock-restricted`, `order-type-not-allowed`, `prerequisite-required`, `market-not-supported-for-stock`, `investor-exchange-not-integrated`, `modify-restricted`, `cancel-restricted`, `order-limit-exceeded`, `account-restricted`, `max-order-amount-exceeded` | 422 | `OrderRejected` |
| `rate-limit-exceeded`, `edge-rate-limit-exceeded` | 429 | `RateLimited` |
| `internal-error`, `maintenance` | 500 | TOSS-HTTP-32 |
| Anything else | | TOSS-HTTP-33 |

`edge-blocked` is one code with several meanings; the HTTP status tells them apart. None of these codes has been received from the server yet.

The classification of transport failures is the shared transport's (TRANSPORT-HTTP-44~47).

## Edge cases

- **An order answered with 500**: The order may or may not exist. `find_orders` settles it ([toss-order](toss-order.md)).
- **An error body in another shape**: The token endpoint answers in the OAuth form; only the issuance request reads that form (TOSS-AUTH-64). Anywhere else it falls under TOSS-HTTP-34.
- **`result` that is `null`**: It is a success for the judgement; whether `null` is acceptable is the feature's decision when it decodes.
- **Burst**: The server allows a burst up to the limit and refills over the second. Spacing calls evenly never reaches the limit, at the cost of a short wait for calls that come together.
- **A lower limit for some addresses**: The broker says it limits some address ranges to one call a second. Calls then get 429 and are retried; the builder's `rate_limiter` can set a longer interval.
- **Connection cost of mutations**: Because of TRANSPORT-HTTP-11, every mutation opens a new TLS connection.

## Verification

The tests send requests through the shared transport to a fake server and check what Toss Securities does differently: the method, address and headers of a request, the judgement of a response and the fields of the span. How the transport behaves is tested once, in `hoga-transport`.

TOSS-HTTP-61 and TOSS-HTTP-62 are tested here as well as there, because this crate adds the headers that carry the token and the account.

## Open questions

- Whether a 500 on an order ever means the order was accepted. Until measured, TOSS-HTTP-32 assumes it can.
- Whether to use the limit headers: to follow a limit the server changed, and to wait `Retry-After` on a 429.
- Whether the `data` of `invalid-request` for a price off the tick (`tickSize`, `nearestPrices`) should be offered to the caller in some typed form.
- Whether queries keep their connection open between calls.
