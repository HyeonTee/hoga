# Toss authentication

- Status: Draft
- Related ADRs: ADR-0002, ADR-0006, ADR-0007, ADR-0008, ADR-0009, ADR-0010, ADR-0011, ADR-0015, ADR-0022
- Broker facts: [docs/brokers/toss.md](../brokers/toss.md)

## Requirement status

The document as a whole is `Draft`: the queries were checked against the live server on 2026-12-30 ([broker facts](../brokers/toss.md)), the order requests were not, and open questions remain.

| Status | Requirements |
|---|---|
| Implemented | TOSS-AUTH-1~5, 10~14, 25, 40, 48, 50, 54, 58, 64 |

How a token is looked for, refreshed and discarded is the same at every broker and is specified once in [transport-auth](transport-auth.md). This spec keeps what is particular to Toss Securities: the credentials, the issuance request and its response, and which responses count as a token rejection.

The numbering follows [kis-auth](kis-auth.md): a requirement with the same number covers the same subject at every broker. TOSS-AUTH-64 has no counterpart.

## Scope

Covers:

- How credentials (client ID, client secret) are accepted and validated
- The issuance request, its response and the expiry calculation
- Which responses count as a token rejection
- The classification of errors related to authentication

Does not cover:

- Opening the realtime connection, which carries the same token. The realtime spec covers it.
- Registering allowed IP addresses. That is done in the Toss Securities WTS, not through the API.
- Mode transitions of the builder. The client spec covers them.
- Request timeouts, connection management and the rate limiter. Each has its own spec.

`TokenStore`, `TokenKey`, `StoredToken`, the two store implementations and the error type live in `hoga-core`, and `hoga-toss` re-exports them (ADR-0002, ADR-0016). `Credentials` and the builder live in `hoga-toss`.

## Public API

```rust
/// A client ID and client secret. Toss Securities has one environment, the live one.
/// Debug does not print the values.
pub struct Credentials { /* private */ }

impl Credentials {
    pub fn live(client_id: impl Into<String>, client_secret: impl Into<String>) -> Result<Self>;
}

impl<M: LiveMode, S> TossBuilder<M, NoCredentials, S> {
    pub fn credentials(self, credentials: Credentials) -> TossBuilder<M, HasCredentials, S>;
    /// Reads `HOGA_TOSS_LIVE_CLIENT_ID` and `HOGA_TOSS_LIVE_CLIENT_SECRET`.
    pub fn credentials_from_env(self) -> Result<TossBuilder<M, HasCredentials, S>>;
}

impl<M, C, S> TossBuilder<M, C, S> {
    /// How long before expiry a refresh is first attempted. Defaults to 10 minutes.
    pub fn token_refresh_margin(self, margin: Duration) -> Self;
}

/// One of the three token storage options must be chosen. Until then the builder has no `build()`.
impl<M, C> TossBuilder<M, C, NoTokenStore> {
    pub fn token_in_memory(self) -> TossBuilder<M, C, HasTokenStore>;
    pub fn token_cache_dir(self, dir: impl Into<PathBuf>) -> Result<TossBuilder<M, C, HasTokenStore>>;
    pub fn token_store(self, store: impl TokenStore) -> TossBuilder<M, C, HasTokenStore>;
}
```

The full builder is in [toss-client](toss-client.md). The names follow the broker: Toss Securities issues a "client ID" and a "client secret" where KIS and Kiwoom issue an app key and an app secret.

## Requirements

### Credentials

- **TOSS-AUTH-1**: `Credentials::live` returns a `Configuration` error when the client ID or the client secret is empty, contains whitespace, or contains a character that is not a visible ASCII character (`!`~`~`). The length and the prefix are not checked.
- **TOSS-AUTH-2**: `credentials_from_env` reads `HOGA_TOSS_LIVE_CLIENT_ID` and `HOGA_TOSS_LIVE_CLIENT_SECRET`, whatever the mode of the builder. Both modes use the live environment.
- **TOSS-AUTH-3**: `credentials_from_env` returns a `Configuration` error when a variable is missing or fails TOSS-AUTH-1. The error message contains the variable name and does not contain the value.
- **TOSS-AUTH-4**: hoga does not read `.env` files. It reads only the environment variables of the process.
- **TOSS-AUTH-5**: The `Debug` output of `Credentials`, the builder, the client and `StoredToken` shows no part of the client ID, the client secret or the token.

### Token issuance request

- **TOSS-AUTH-10**: The issuance request is `POST /oauth2/token` with the header `content-type: application/x-www-form-urlencoded` and a body of `grant_type=client_credentials`, `client_id` and `client_secret`, each value percent-encoded. It carries no `authorization` header.
- **TOSS-AUTH-11**: The response's `access_token` is used as the token. `token_type` is not read.
- **TOSS-AUTH-12**: The expiry time is the time the issuance request was sent plus `expires_in` seconds. Counting from the send time, not from the arrival of the response, keeps the expiry on the early side.
- **TOSS-AUTH-13**: A response with HTTP 200 is a `Decode` error, and its token is not used, when `access_token` is missing, is empty or contains a character that cannot be used in an HTTP header (CORE-TOKEN-10), or when `expires_in` is missing, is not a positive integer, does not fit a timestamp, or gives an expiry that had passed when the response arrived.
- **TOSS-AUTH-64**: A response to the issuance request with another status than 200 is read in the OAuth form (`error`, `error_description`), not in the form of the other APIs. `error` is kept as the broker's code and `error_description` as its message, and the kind follows the HTTP status (the "Errors" table below). A response that is not in the OAuth form is classified like the response of any other API ([toss-http](toss-http.md)). The description names the parameter at fault and never holds its value, so it is kept as it is.
- **TOSS-AUTH-14**: hoga does not resend an issuance request automatically. This includes timeouts. Every issuance request goes out on a new connection, so the HTTP library does not resend it either (for the same reason as TRANSPORT-HTTP-43).

### Using a token

- **TOSS-AUTH-25**: Every API request carries the `authorization: Bearer <token>` header. The header value is built once when the token is placed in memory and is marked so that it is redacted in debug output. The client ID and the client secret are not sent with API requests.

### Untrusted input

- **TOSS-AUTH-54**: If the expiry time computed from the issuance response is more than 25 hours from the current time, it is shortened to 25 hours from now. The documented lifetime is 24 hours; the extra hour is headroom.
- **TOSS-AUTH-58**: When a client created with a different client secret is alive for the issuance state of the same `TokenKey` and the same base URL, `build()` of the new client returns a `Configuration` error. The error does not contain the client secret.

### When the broker rejects the token

A "token rejection" means an API response with HTTP 401 whose code is `invalid-token`, `expired-token` or `token-revoked`.

- **TOSS-AUTH-50**: Only a token rejection as defined above counts as one. On a token rejection, the token that was attached to that request is reported as rejected and discarded (TRANSPORT-AUTH-50, TRANSPORT-AUTH-60). No other error discards a token: not `edge-blocked` (the header did not arrive), not `login-user-not-found`, not `ip-not-allowed`. What a request does next (a query is sent once more with a new token, a mutation never is) is the shared transport's behaviour: TRANSPORT-HTTP-70~72 in [transport-http](transport-http.md).

### Store

- **TOSS-AUTH-40**: The `TokenKey` (CORE-TOKEN-1) for Toss Securities is built from the broker label `toss`, the environment label `live` and the client ID. `LiveReadOnly` and `LiveTrading` share a token.
- **TOSS-AUTH-48**: Code that calls `build()` on a builder for which no storage option was chosen does not compile. hoga defines no default storage option and no default file path (ADR-0008).

## Errors

Errors of the token issuance request (OAuth form, TOSS-AUTH-64).

| Response | Kind | Retryable |
|---|---|---|
| 401 `invalid_client`: the client ID or the client secret is wrong, or the client is inactive | `Auth` | No |
| 400 `invalid_request`: the request is malformed | `InvalidRequest` | No |
| 403 `access_denied`: the address is not an allowed IP address | `Auth` | No |
| 403 `edge-blocked`: the request was blocked before the server | `Auth` | No |
| 429 | `RateLimited` | Yes |
| Any other status | By HTTP status ([toss-http](toss-http.md)) | Depends on the kind |
| Connection failure, timeout | `Transport` | Yes |
| A success that cannot be read; TOSS-AUTH-13 | `Decode` | No |

Errors related to authentication in API requests.

| Response | Kind | What hoga does |
|---|---|---|
| 401 `invalid-token`, `expired-token`, `token-revoked` | `Auth` | TRANSPORT-HTTP-70~72 |
| 401 `edge-blocked`, `login-user-not-found` | `Auth` | Nothing |
| 403 `ip-not-allowed`, `edge-blocked`, `forbidden` | `Auth` | Nothing. The address has to be registered in the WTS |

Every error preserves the broker's original code and message (ADR-0010).

## Edge cases

- **One token per client**: Issuing a token invalidates the previous one at once. Within one process, clients created with the same client ID share the issuance state (TRANSPORT-AUTH-15, TRANSPORT-AUTH-32), so they share the token. A request that was on its way with the old token is refused with `token-revoked`: a query is sent once more with the new token, and an order, amend or cancel returns the error, which says it did not reach the order system (TRANSPORT-HTTP-71, 72).
- **Several processes using the same client**: They must share a file store. The process whose token was replaced gets `token-revoked`, discards its own token only (TRANSPORT-AUTH-50), and finds the newer one in the store (TRANSPORT-AUTH-33). The documentation of `token_in_memory()` and `token_cache_dir()` states this.
- **Several processes that do not share a store**: Each issuance cuts the other process off, and the other then issues again. TRANSPORT-AUTH-15 limits each process to one issuance per 61 seconds, so the two keep invalidating each other at that rate and most requests fail. hoga cannot detect this from inside one process; the error keeps the code `token-revoked`, and its documentation names this cause.
- **Refreshing**: A refresh (TRANSPORT-AUTH-30) replaces a token that still works, so requests in flight with it are refused as above. The default margin of 10 minutes keeps this to once a day.
- **The realtime connection**: The server closes it when its token expires, and whether a token that was replaced also closes it is not documented. The realtime spec covers reopening.
- **Clock**: Expiry is judged with the system clock (ADR-0015). TOSS-AUTH-12 and the refresh margin absorb a small difference, and anything beyond it is handled by TRANSPORT-HTTP-70~72.

## Verification

Requirements verified by code review: TOSS-AUTH-4, for the same reason as KIS-AUTH-4.

TOSS-AUTH-48 is checked with a `compile_fail` example in the public documentation.

## Open questions

- Whether a token can be issued again right away (only the limit of 5 a second is documented). `expires_in` was 86400 when measured on 2026-12-30.
- Whether `login-user-not-found` should count as a token rejection.
- Whether the realtime connection is closed when its token is replaced by a new one.
- The 400 description mentions a malformed `Authorization: Basic` header, so the token endpoint may accept the credentials in a header as well. hoga sends them in the body, the documented way.
