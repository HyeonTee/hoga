# KIS authentication

- Status: Draft
- Related ADRs: ADR-0002, ADR-0006, ADR-0007, ADR-0008, ADR-0009, ADR-0010, ADR-0011, ADR-0015
- Broker facts: [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

The document as a whole is `Draft` because open questions remain. The requirements divide as shown below. `Accepted` requirements do not depend on the answers to the open questions; `Draft` requirements may change with the answers and are not implemented yet.

| Status | Requirements |
|---|---|
| Implemented | KIS-AUTH-1~5, 10~16, 20~26, 30~40, 48, 50~62, the classification of token issuance errors |
| Moved | KIS-AUTH-41~47 → CORE-TOKEN-2~8 in [core-token-store](core-token-store.md) |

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
- **KIS-AUTH-15**: Within one process, an issuance request for a given `TokenKey` can be sent only after 61 seconds have passed since the previous issuance request was sent, whether or not that request succeeded. This state is shared by every client created with the same `TokenKey` and the same base URL (the registry of ADR-0009).
- **KIS-AUTH-59**: The interval of KIS-AUTH-15 belongs to the key, not to the clients that are alive. When every client of a key has been dropped, including by a `build()` that failed, a client created for the same key and base URL afterwards continues the interval, and during it receives the error of KIS-AUTH-37. The token in memory is not kept. A program that calls `build()` again after a failure therefore sends at most one issuance request per 61 seconds.
- **KIS-AUTH-16**: An issuance request passes through the rate limiter just before it is sent and waits for its turn in the same order as orders (ADR-0009). It waits until its turn comes regardless of the `when_limited` setting, because no request can go out without a token. If the limiter returns an error the request is not sent, and a request that was not sent does not count as a "sent issuance request" for KIS-AUTH-15.
- **KIS-AUTH-62**: An issuance request that failed because no connection could be made (`Error::is_connect`) was not sent, and does not count as a "sent issuance request" for KIS-AUTH-15. The next request that needs a token may try again at once. A request that failed any other way, a timeout included, may have reached KIS and does count.

### Order of obtaining a token

- **KIS-AUTH-20**: When a token is needed, it is looked for in memory, then in the store, then by issuance. Once an earlier step yields a usable token, the later steps are skipped.
- **KIS-AUTH-21**: A "usable token" is a token whose expiry time is later than the current time. A "token due for refresh" is a usable token whose time left until expiry is shorter than the refresh margin (`token_refresh_margin`).
- **KIS-AUTH-22**: `build()` returns the client after obtaining a usable token. If it cannot obtain one, it returns that error. Wrong credentials surface in `build()`, not in the first request.
- **KIS-AUTH-23**: When issuance succeeds, the token is kept in memory and saved to the store. If saving fails, requests continue with that token and the failure is recorded as a `tracing` warning.
- **KIS-AUTH-24**: If loading from the store fails, the token is treated as absent, the next step is taken, and the failure is recorded as a `tracing` warning. A permission error from the store (`Configuration`, CORE-TOKEN-4) is the exception: that error is returned.
- **KIS-AUTH-25**: Every API request carries the `authorization: Bearer <token>` header together with the `appkey` and `appsecret` headers. The `authorization` header value is built once when the token is placed in memory and is marked so that it is redacted in debug output.
- **KIS-AUTH-26**: If the issuance request of `build()` is rejected with `EGW00133` (issuance limit) and KIS-AUTH-38 does not yield a token either, `build()` returns a `RateLimited` error without waiting. The error message states that issuance is limited to once per minute.

### Refresh

- **KIS-AUTH-30**: When a request is about to be sent and the token in memory is due for refresh, a refresh is started. While the refresh is in progress, other requests do not wait; they go out with the existing token.
- **KIS-AUTH-31**: When the token in memory is not usable, the request waits until a new token is obtained.
- **KIS-AUTH-32**: Within one process there is only one refresh in progress for a given `TokenKey` and base URL. This holds even when the clients were created separately (the registry of ADR-0009). Requests that need a token at the same time all receive the result of that one refresh. If it failed, they receive the same error.
- **KIS-AUTH-33**: A refresh first loads from the store again. If the store holds a token that expires later than the one in memory and has more than the refresh margin left, that token is used and no issuance request is sent.
- **KIS-AUTH-34**: The refresh runs to completion even if the future of the request that started it is dropped partway.
- **KIS-AUTH-35**: If the expiry time in the issuance response is not later than that of the token in memory (the same token was returned again), memory and the store are left unchanged.
- **KIS-AUTH-36**: If a refresh fails and the existing token is still usable, requests keep going out with the existing token and the failure is recorded as a `tracing` warning. The next refresh attempt follows KIS-AUTH-15 and KIS-AUTH-61.
- **KIS-AUTH-37**: When there is no usable token and KIS-AUTH-15 prevents an issuance request from being sent, the request does not wait for the 61 seconds to pass; it receives the error of the previous issuance. The store is still loaded first (KIS-AUTH-20), and if another process saved a token in the meantime, that token is used.
- **KIS-AUTH-38**: When an issuance request is rejected with `EGW00133` (issuance limit), the store is loaded once more. If it holds a usable token, that token is used. This is the case where another process using the same key has just been issued a token.
- **KIS-AUTH-39**: When the clients that use the same issuance state, and all of their clones, are dropped, a refresh in progress ends too. No task is left running.
- **KIS-AUTH-61**: After a refresh fails while the existing token is still usable, requests do not start another refresh until 61 seconds have passed since the failure, whatever the reason was. This includes failures before any issuance request, such as a store that returns `Configuration` or a rate limiter that returns an error, which KIS-AUTH-15 does not cover. Without it every request would start a refresh and log a warning.

### Untrusted input and a blocked store

- **KIS-AUTH-53**: Each load from and each save to the store must finish within 10 seconds. Past that, it is treated as a `Storage` error and KIS-AUTH-23 and KIS-AUTH-24 apply. This keeps an unresponsive store from holding requests that wait for a token forever.
- **KIS-AUTH-54**: If the expiry time in the issuance response is more than 25 hours from the current time, it is shortened to 25 hours from now. A KIS token is valid for 24 hours; the extra hour is headroom for clock differences.
- **KIS-AUTH-55**: If the expiry time of a token loaded from the store is more than 25 hours from the current time, the token is not used and is treated as absent. This is recorded as a `tracing` warning.
- **KIS-AUTH-56**: If the task that obtains a token disappears without reporting a result (a panic, runtime shutdown), the waiting requests receive an `Other` error and the next request starts a new task. The lost task does not keep occupying the slot.
- **KIS-AUTH-57**: A newly issued token is announced to the waiting requests after it has been saved to the store (or after the timeout of KIS-AUTH-53 has passed). This makes sure the token survives even if the process exits right after the announcement.
- **KIS-AUTH-58**: When a client created with a different app secret is alive for the issuance state of the same `TokenKey` and the same base URL, `build()` of the new client returns a `Configuration` error. The error does not contain the app secret. If the two were mixed, every request of one side would be rejected and that side's issuance failures would block the other side's issuance for 61 seconds.

### When the broker rejects the token

A "token rejection" means that the error code of an API response is `EGW00121` (invalid token) or `EGW00123` (expired token). Both are classified as `Auth`.

- **KIS-AUTH-50**: On a token rejection, the token that was attached to that request is removed from memory and from the store. Only that rejected token is removed. If a different token has arrived in memory or in the store in the meantime, it is left alone. If the store cannot be loaded or the token cannot be removed from it, a `tracing` warning is recorded and processing continues (subject to the timeout of KIS-AUTH-53).
- **KIS-AUTH-60**: The token that was rejected most recently is not taken from the store again. KIS-AUTH-50 clears memory first and the store afterwards, and the removal from the store can fail or be dropped partway; a refresh that reads the store in between would otherwise put the rejected token back in memory. A token obtained by issuance is used even if it equals the rejected one, because the broker has just returned it.
- **KIS-AUTH-51**: If the request that received a token rejection is a query, the query is resent exactly once after a new token is obtained. This resend does not count toward the query's retry attempts (CORE-RETRY-1) and happens only once per query. If a token rejection is received again, an `Auth` error is returned. If a new token cannot be obtained, that error is returned.
- **KIS-AUTH-52**: If the request that received a token rejection is an order, amend or cancel request, it is not resent and an `Auth` error is returned (ADR-0007). This error carries the "order definitely not placed" mark. The token is removed per KIS-AUTH-50, so the next request goes out with a new token. The token is removed even if the response arrives after the caller has stopped waiting.

### Store

- **KIS-AUTH-40**: The `TokenKey` (CORE-TOKEN-1) for KIS is built from the broker label `kis`, the environment label `paper` or `live`, and the app key. `LiveReadOnly` and `LiveTrading` are the same environment and share a token.
- **KIS-AUTH-41 ~ KIS-AUTH-47**: Moved to CORE-TOKEN-2~8 in [core-token-store](core-token-store.md), because they describe store behaviour that does not depend on a broker. These identifiers are not reused. A permission error from the store (CORE-TOKEN-4) makes `build()` fail.
- **KIS-AUTH-48**: Code that calls `build()` on a builder for which no storage option was chosen does not compile. hoga defines no default storage option and no default file path (ADR-0008).

## Internal structure

This is not public API. It records the skeleton of the implementation.

- Obtaining a token (loading from the store, the issuance request, saving) is done in a task separate from the request. It therefore runs to completion even if the request that started it is dropped (KIS-AUTH-34), and the waiting requests all receive the result of that task (KIS-AUTH-32).
- The token in memory, the time and error of the previous issuance, and the task in progress are shared through the registry in `hoga-core` (`hoga_core::broker::SharedRegistry`). The name is the same `SharedKey` the rate limiter uses. When every user of the state is dropped, the registry entry is removed automatically.
- The task holds the shared state only through a weak reference, and the state aborts the task when it is dropped (KIS-AUTH-39).
- The slot of the task in progress is cleared when the value handed to the task (`Slot`) is dropped. This holds even if the task panics or is dropped without ever running (KIS-AUTH-56). Even when the slot could not be cleared, a new task is spawned after checking whether the old one has finished (`is_finished`).
- The issuance time is recorded after the limiter grants a turn, just before sending (KIS-AUTH-16).
- A rejected issuance response is classified with the same table as other requests (KIS-HTTP-30~34). The part that reads the body uses the same function too.
- The place that sends the issuance request, the limiter and the clock are plugged in through internal traits (`Issuer`, `Limiter`, `Clock`). Tests use a fake issuer and a paused clock to check expiry and the 61-second limit without waiting. Each request incurs a dynamic dispatch and the allocation of one future, which is negligible next to the round trip of one request (tens of ms).

## Errors

Two of the kinds this spec uses arise on the hoga side, not from a broker response (ADR-0010).

| Kind | Meaning |
|---|---|
| `Configuration` | hoga is configured incorrectly: credentials are missing or malformed, the permissions of the token file or directory are too broad, or the same app key is used with a different app secret (KIS-AUTH-58). Surfaces before a request is sent |
| `Storage` | The token store could not be read or written. Includes exceeding the timeout (KIS-AUTH-53) |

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
- **A refresh margin that is too large**: When the margin is close to the token's lifetime, a token is due for refresh from the moment it is issued. Even then, because of KIS-AUTH-15 and KIS-AUTH-35, issuance requests do not exceed one per 61 seconds. The builder returns a `Configuration` error when the margin is 6 hours or more.
- **A token rejected right after issuance**: If a token that was just issued is rejected, KIS-AUTH-15 prevents a new issuance for 61 seconds. Requests during that time receive an error saying that issuance is blocked. KIS returns the same token again within 6 hours of issuance, so a token rejected as invalid may be the same after reissuance. In that case each request ends after one query and one resend, and issuance does not exceed one per 61 seconds.
- **A client that has been idle for a long time**: The first request after the token expires waits until issuance finishes (KIS-AUTH-31). Issuance was measured to take 2–5 seconds. This is the same when that request is an order.
- **Several processes using the same key**: If they share a file store, they share the token (KIS-AUTH-33, KIS-AUTH-38). When two processes request issuance at the same instant, one receives `EGW00133` and loads the other's token from the store. If the other has not saved it yet, that request fails.
- **Several processes that do not share a store**: They cannot know about each other's issuance and can fail with `EGW00133`. The same applies to a program that chose in-memory storage and is restarted within 1 minute (KIS-AUTH-26). The documentation of `token_in_memory()` states this.
- **Several clients created with the same key**: Within one process they share the issuance state, so issuance requests do not overlap (KIS-AUTH-15, KIS-AUTH-32). If they chose different storage options, an issued token is saved only to the store of the client that performed the issuance.
- **Edge cases of stores and files**: See [core-token-store](core-token-store.md).
- **The token of a request that waited a long time**: A request that waits a long time in the limiter after receiving a token can go out with a token that expired in the meantime. This does not happen when the refresh margin (10 minutes by default) is longer than the wait in the limiter, and when it does happen KIS-AUTH-50~52 handle it.

## Verification

Requirements verified by code review: KIS-AUTH-4. Showing by a test that no code reads `.env` would require changing the working directory, which affects the whole process and disturbs other tests.

KIS-AUTH-48 is checked with a `compile_fail` example in the public documentation.

## Open questions

- Whether the existing token stays valid until its original expiry time after a new token is issued. It was measured to be usable up to ten and a half hours after reissuance (5 hours before the original expiry), which is the premise of KIS-AUTH-30. Whether such a displaced token works right up to its expiry has not been verified. Even if it does not, KIS-AUTH-50~52 handle it.
- The default refresh margin of 10 minutes. A token that was not displaced is accepted until its stated expiry time and rejected within 5 seconds after it (Measured 2026-12-22), so the stated expiry can be trusted and any margin longer than a request's duration plus the clock difference is enough. Ten minutes leaves room for about nine issuance attempts under KIS-AUTH-15 and is kept. It would need revisiting only if a displaced token turns out to be rejected early.
- Whether the behaviour above is the same in the live environment. To be verified with a live key.
