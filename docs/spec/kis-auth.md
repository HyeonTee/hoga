# KIS authentication

- Status: Draft
- Related ADRs: ADR-0002, ADR-0006, ADR-0007, ADR-0008, ADR-0009, ADR-0010, ADR-0011, ADR-0015
- Broker facts: [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

The document as a whole is `Draft` because open questions remain. The requirements divide as shown below. `Accepted` requirements do not depend on the answers to the open questions; `Draft` requirements may change with the answers and are not implemented yet.

| Status | Requirements |
|---|---|
| Implemented | KIS-AUTH-1~5, 10~14, 25, 26, 40, 48, 50~52, 54, 58, the classification of token issuance errors |
| Moved | KIS-AUTH-41~47 → CORE-TOKEN-2~8 in [core-token-store](core-token-store.md) |
| Moved | KIS-AUTH-15, 16, 20~24, 30~39, 53, 55~57, 59~62 → the same numbers of TRANSPORT-AUTH in [transport-auth](transport-auth.md) |

How a token is looked for, refreshed and discarded is the same at every broker, so it is specified once in [transport-auth](transport-auth.md). The identifiers that moved there are not reused. This spec keeps what is particular to KIS: the credentials, the issuance request and its response, and which responses count as a token rejection.

## Scope

Covers:

- How credentials (app key, app secret) are accepted and validated
- Issuance, expiry calculation, caching and refresh of the access token
- The token store (`TokenStore`) and the file store
- The classification of errors related to authentication

Does not cover:

- The realtime connection key. The realtime spec covers it.
- Mode transitions of the builder and whether `Trading` is implemented. The client spec covers them.
- Request timeouts, connection management and the rate limiter. Each has its own spec.

`TokenStore`, `TokenKey`, `StoredToken`, the two store implementations and the error type live in `hoga-core`, and `hoga-kis` re-exports them (ADR-0002, ADR-0016). Their behaviour is defined by [core-token-store](core-token-store.md). `Credentials` and the builder live in `hoga-kis`.

## Public API

```rust
/// An app key and app secret. The type records which environment the key belongs to.
/// Debug does not print the values.
pub struct Credentials<E: Environment> { /* private */ }

impl Credentials<PaperEnvironment> {
    pub fn paper(app_key: impl Into<String>, app_secret: impl Into<String>) -> Result<Self>;
}

impl Credentials<LiveEnvironment> {
    pub fn live(app_key: impl Into<String>, app_secret: impl Into<String>) -> Result<Self>;
}

impl<M: Mode, S> KisBuilder<M, NoCredentials, S> {
    /// Accepts only credentials for the same environment as the mode.
    pub fn credentials(self, credentials: Credentials<M::Environment>) -> KisBuilder<M, HasCredentials, S>;
    /// Reads from the environment variables that belong to the builder's mode.
    pub fn credentials_from_env(self) -> Result<KisBuilder<M, HasCredentials, S>>;
}

impl<M, C, S> KisBuilder<M, C, S> {
    /// How long before expiry a refresh is first attempted. Defaults to 10 minutes.
    pub fn token_refresh_margin(self, margin: Duration) -> Self;
}

/// One of the three token storage options must be chosen. Until then the builder has no `build()`.
impl<M, C> KisBuilder<M, C, NoTokenStore> {
    /// Keeps the token in memory only. Restarting the process within 1 minute hits the issuance limit.
    pub fn token_in_memory(self) -> KisBuilder<M, C, HasTokenStore>;
    /// Keeps the token as a file in the given directory.
    pub fn token_cache_dir(self, dir: impl Into<PathBuf>) -> Result<KisBuilder<M, C, HasTokenStore>>;
    /// Uses a store you implemented. A store wrapped in `Arc` is accepted too.
    pub fn token_store(self, store: impl TokenStore) -> KisBuilder<M, C, HasTokenStore>;
}
```

The full builder is in [kis-client](kis-client.md) and the token store types are in [core-token-store](core-token-store.md). Credentials work the same way as the token storage option: until they are supplied, the builder has no `build()`.

## Requirements

### Credentials

- **KIS-AUTH-1**: `Credentials::paper` and `Credentials::live` return a `Configuration` error when the app key or the app secret is empty, contains whitespace, or contains a character that is not a visible ASCII character (`!`~`~`). The length is not checked. A value that passes the check is always a valid HTTP header value, so the header values attached to requests are built once on construction and marked so that they are redacted in debug output (ADR-0011).
- **KIS-AUTH-2**: `credentials_from_env` reads only the variables that belong to the builder's mode. `Paper` reads `HOGA_KIS_PAPER_APP_KEY` and `HOGA_KIS_PAPER_APP_SECRET`; `LiveReadOnly` and `LiveTrading` read `HOGA_KIS_LIVE_APP_KEY` and `HOGA_KIS_LIVE_APP_SECRET`.
- **KIS-AUTH-3**: `credentials_from_env` returns a `Configuration` error when a required variable is missing or fails KIS-AUTH-1. The error message contains the variable name and does not contain the value.
- **KIS-AUTH-4**: hoga does not read `.env` files. It reads only the environment variables of the process.
- **KIS-AUTH-5**: The `Debug` output of `Credentials`, the builder, the client and `StoredToken` shows no part of the app key, the app secret or the token.

### Token issuance request

- **KIS-AUTH-10**: The issuance request is `POST /oauth2/tokenP`, and its body is JSON containing `grant_type` (`client_credentials`), `appkey` and `appsecret`. The base URL follows the environment of the mode.
- **KIS-AUTH-11**: The response's `access_token` is used as the token and `access_token_token_expired` as the expiry time. `expires_in` is not read.
- **KIS-AUTH-12**: `access_token_token_expired` is parsed as Korean time (KST, UTC+9) in the format `YYYY-MM-DD HH:MM:SS` and converted to a `jiff::Timestamp` (ADR-0015).
- **KIS-AUTH-13**: An HTTP 200 response is a `Decode` error, and its token is not used, when `access_token` is missing, is empty or contains a character that cannot be used in an HTTP header (CORE-TOKEN-10), or when the expiry time is missing, cannot be parsed or is earlier than the current time.
- **KIS-AUTH-14**: hoga does not resend an issuance request automatically. This includes timeouts. Every issuance request goes out on a new connection, so the HTTP library does not resend it either (for the same reason as KIS-HTTP-43).

### Using a token

- **KIS-AUTH-25**: Every API request carries the `authorization: Bearer <token>` header together with the `appkey` and `appsecret` headers. The `authorization` header value is built once when the token is placed in memory and is marked so that it is redacted in debug output.
- **KIS-AUTH-26**: The error of an issuance request rejected with `EGW00133` (issuance limit) is `RateLimited`, keeps the broker's code, and its message states that issuance is limited to once per minute. It is returned without waiting (TRANSPORT-AUTH-26).

### Untrusted input

- **KIS-AUTH-54**: If the expiry time in the issuance response is more than 25 hours from the current time, it is shortened to 25 hours from now. A KIS token is valid for 24 hours; the extra hour is headroom for clock differences.
- **KIS-AUTH-58**: When a client created with a different app secret is alive for the issuance state of the same `TokenKey` and the same base URL, `build()` of the new client returns a `Configuration` error. The error does not contain the app secret. If the two were mixed, every request of one side would be rejected and that side's issuance failures would block the other side's issuance for 61 seconds.

### When the broker rejects the token

A "token rejection" means that the error code of an API response is `EGW00121` (invalid token) or `EGW00123` (expired token). Both are classified as `Auth`.

- **KIS-AUTH-50**: Only a token rejection as defined above counts as one. On a token rejection, the token that was attached to that request is reported as rejected and discarded (TRANSPORT-AUTH-50, TRANSPORT-AUTH-60). No other error discards a token.
- **KIS-AUTH-51**: If the request that received a token rejection is a query, the query is resent exactly once after a new token is obtained. This resend does not count toward the query's retry attempts (CORE-RETRY-1) and happens only once per query. If a token rejection is received again, an `Auth` error is returned. If a new token cannot be obtained, that error is returned.
- **KIS-AUTH-52**: If the request that received a token rejection is an order, amend or cancel request, it is not resent and an `Auth` error is returned (ADR-0007). This error carries the "order definitely not placed" mark. The token is removed per KIS-AUTH-50, so the next request goes out with a new token. The token is removed even if the response arrives after the caller has stopped waiting.

### Store

- **KIS-AUTH-40**: The `TokenKey` (CORE-TOKEN-1) for KIS is built from the broker label `kis`, the environment label `paper` or `live`, and the app key. `LiveReadOnly` and `LiveTrading` are the same environment and share a token.
- **KIS-AUTH-41 ~ KIS-AUTH-47**: Moved to CORE-TOKEN-2~8 in [core-token-store](core-token-store.md), because they describe store behaviour that does not depend on a broker. These identifiers are not reused. A permission error from the store (CORE-TOKEN-4) makes `build()` fail.
- **KIS-AUTH-48**: Code that calls `build()` on a builder for which no storage option was chosen does not compile. hoga defines no default storage option and no default file path (ADR-0008).

## Internal structure

This is not public API. It records the skeleton of the implementation.

- Obtaining a token (loading from the store, the issuance request, saving) is done in a task separate from the request. It therefore runs to completion even if the request that started it is dropped (TRANSPORT-AUTH-34), and the waiting requests all receive the result of that task (TRANSPORT-AUTH-32).
- The token in memory, the time and error of the previous issuance, and the task in progress are shared through the registry in `hoga-core` (`hoga_core::broker::SharedRegistry`). The name is the same `SharedKey` the rate limiter uses. When every user of the state is dropped, the registry entry is removed automatically.
- The task holds the shared state only through a weak reference, and the state aborts the task when it is dropped (TRANSPORT-AUTH-39).
- The slot of the task in progress is cleared when the value handed to the task (`Slot`) is dropped. This holds even if the task panics or is dropped without ever running (TRANSPORT-AUTH-56). Even when the slot could not be cleared, a new task is spawned after checking whether the old one has finished (`is_finished`).
- The issuance time is recorded after the limiter grants a turn, just before sending (TRANSPORT-AUTH-16).
- A rejected issuance response is classified with the same table as other requests (KIS-HTTP-30~34). The part that reads the body uses the same function too.
- The place that sends the issuance request, the limiter and the clock are plugged in through internal traits (`Issuer`, `Limiter`, `Clock`). Tests use a fake issuer and a paused clock to check expiry and the 61-second limit without waiting. Each request incurs a dynamic dispatch and the allocation of one future, which is negligible next to the round trip of one request (tens of ms).

## Errors

Two of the kinds this spec uses arise on the hoga side, not from a broker response (ADR-0010).

| Kind | Meaning |
|---|---|
| `Configuration` | hoga is configured incorrectly: credentials are missing or malformed, the permissions of the token file or directory are too broad, or the same app key is used with a different app secret (KIS-AUTH-58). Surfaces before a request is sent |
| `Storage` | The token store could not be read or written. Includes exceeding the timeout (TRANSPORT-AUTH-53) |

Errors of the token issuance request. The response is HTTP 403 and its body has `error_code` and `error_description`. Classification follows the table common to all requests (KIS-HTTP-33), and a response that cannot be classified is classified by HTTP status (KIS-HTTP-34).

| Response | Kind | Retryable |
|---|---|---|
| `EGW00103` invalid app key | `Auth` | No |
| `EGW00105` invalid app secret | `Auth` | No |
| `EGW00104` missing app secret | `Auth` | No |
| `EGW00101` invalid request | `InvalidRequest` | No |
| `EGW00133` issuance limit (once per minute) | `RateLimited` | Yes |
| Any other `error_code` | `Other` | No |
| Connection failure, timeout | `Transport` | Yes |
| Not 200, with a body that cannot be classified | By HTTP status (KIS-HTTP-34) | Depends on the kind |
| HTTP 200 that cannot be parsed; KIS-AUTH-13 | `Decode` | No |

Errors related to authentication in API requests. The response is HTTP 500 and its body has `rt_cd`, `msg_cd` and `msg1`.

| Response | Kind | What hoga does |
|---|---|---|
| `EGW00121` invalid token | `Auth` | KIS-AUTH-50~52 |
| `EGW00123` expired token | `Auth` | KIS-AUTH-50~52 |
| `EGW00205` malformed authorization header | `Auth` | Nothing. It is a defect in hoga and should be reported |

Every error preserves the broker's original code and message (ADR-0010). "Retryable" is the value of `Error::is_retryable()`; it does not mean that hoga retries automatically.

## Edge cases

- **Clock**: Expiry is judged with the system clock. Tests inject the time (ADR-0015). If the clock is behind the KIS server, an expired token can be judged usable. The refresh margin absorbs this difference, and anything beyond it is handled by KIS-AUTH-50~52.
- **A refresh margin that is too large**: When the margin is close to the token's lifetime, a token is due for refresh from the moment it is issued. Even then, because of TRANSPORT-AUTH-15 and TRANSPORT-AUTH-35, issuance requests do not exceed one per 61 seconds. The builder returns a `Configuration` error when the margin is 6 hours or more.
- **A token rejected right after issuance**: If a token that was just issued is rejected, TRANSPORT-AUTH-15 prevents a new issuance for 61 seconds. Requests during that time receive an error saying that issuance is blocked. KIS returns the same token again within 6 hours of issuance, so a token rejected as invalid may be the same after reissuance. In that case each request ends after one query and one resend, and issuance does not exceed one per 61 seconds.
- **A client that has been idle for a long time**: The first request after the token expires waits until issuance finishes (TRANSPORT-AUTH-31). Issuance was measured to take 2–5 seconds. This is the same when that request is an order.
- **Several processes using the same key**: If they share a file store, they share the token (TRANSPORT-AUTH-33, TRANSPORT-AUTH-38). When two processes request issuance at the same instant, one receives `EGW00133` and loads the other's token from the store. If the other has not saved it yet, that request fails.
- **Several processes that do not share a store**: They cannot know about each other's issuance and can fail with `EGW00133`. The same applies to a program that chose in-memory storage and is restarted within 1 minute (KIS-AUTH-26). The documentation of `token_in_memory()` states this.
- **Several clients created with the same key**: Within one process they share the issuance state, so issuance requests do not overlap (TRANSPORT-AUTH-15, TRANSPORT-AUTH-32). If they chose different storage options, an issued token is saved only to the store of the client that performed the issuance.
- **Edge cases of stores and files**: See [core-token-store](core-token-store.md).
- **The token of a request that waited a long time**: A request that waits a long time in the limiter after receiving a token can go out with a token that expired in the meantime. This does not happen when the refresh margin (10 minutes by default) is longer than the wait in the limiter, and when it does happen KIS-AUTH-50~52 handle it.

## Verification

Requirements verified by code review: KIS-AUTH-4. Showing by a test that no code reads `.env` would require changing the working directory, which affects the whole process and disturbs other tests.

KIS-AUTH-48 is checked with a `compile_fail` example in the public documentation.

## Open questions

- Whether the existing token stays valid until its original expiry time after a new token is issued. It was measured to be usable up to ten and a half hours after reissuance (5 hours before the original expiry), which is the premise of TRANSPORT-AUTH-30. Whether such a displaced token works right up to its expiry has not been verified. Even if it does not, KIS-AUTH-50~52 handle it.
- The default refresh margin of 10 minutes. A token that was not displaced is accepted until its stated expiry time and rejected within 5 seconds after it (Measured 2026-12-22), so the stated expiry can be trusted and any margin longer than a request's duration plus the clock difference is enough. Ten minutes leaves room for about nine issuance attempts under TRANSPORT-AUTH-15 and is kept. It would need revisiting only if a displaced token turns out to be rejected early.
- Whether the behaviour above is the same in the live environment. To be verified with a live key.
