# Kiwoom authentication

- Status: Draft
- Related ADRs: ADR-0002, ADR-0006, ADR-0007, ADR-0008, ADR-0009, ADR-0010, ADR-0011, ADR-0015
- Broker facts: [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

The document as a whole is `Draft` because open questions remain. The requirements divide as shown below. `Accepted` requirements do not depend on the answers to the open questions; `Draft` requirements may change with the answers and are not implemented yet.

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-AUTH-1~5, 10~16, 20~26, 30~40, 48, 50~63 |

The numbering follows [kis-auth](kis-auth.md): a requirement with the same number covers the same subject at both brokers. KIWOOM-AUTH-41~47 are not used, because the behaviour of the stores is in [core-token-store](core-token-store.md).

## Scope

Covers:

- How credentials (app key, app secret) are accepted and validated
- Issuance, expiry calculation, caching and refresh of the access token
- The token store (`TokenStore`) and the file store
- The classification of errors related to authentication

Does not cover:

- Logging in to the realtime connection. The realtime spec covers it.
- Revoking a token (`au10002`). hoga does not revoke tokens.
- Mode transitions of the builder and whether `Trading` is implemented. The client spec covers them.
- Request timeouts, connection management and the rate limiter. Each has its own spec.

`TokenStore`, `TokenKey`, `StoredToken`, the two store implementations and the error type live in `hoga-core`, and `hoga-kiwoom` re-exports them (ADR-0002, ADR-0016). Their behaviour is defined by [core-token-store](core-token-store.md). `Credentials` and the builder live in `hoga-kiwoom`.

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

impl<M: Mode, S> KiwoomBuilder<M, NoCredentials, S> {
    /// Accepts only credentials for the same environment as the mode.
    pub fn credentials(self, credentials: Credentials<M::Environment>) -> KiwoomBuilder<M, HasCredentials, S>;
    /// Reads from the environment variables that belong to the builder's mode.
    pub fn credentials_from_env(self) -> Result<KiwoomBuilder<M, HasCredentials, S>>;
}

impl<M, C, S> KiwoomBuilder<M, C, S> {
    /// How long before expiry a refresh is first attempted. Defaults to 10 minutes.
    pub fn token_refresh_margin(self, margin: Duration) -> Self;
}

/// One of the three token storage options must be chosen. Until then the builder has no `build()`.
impl<M, C> KiwoomBuilder<M, C, NoTokenStore> {
    /// Keeps the token in memory only. Every start of the process then sends an issuance request.
    pub fn token_in_memory(self) -> KiwoomBuilder<M, C, HasTokenStore>;
    /// Keeps the token as a file in the given directory.
    pub fn token_cache_dir(self, dir: impl Into<PathBuf>) -> Result<KiwoomBuilder<M, C, HasTokenStore>>;
    /// Uses a store you implemented. A store wrapped in `Arc` is accepted too.
    pub fn token_store(self, store: impl TokenStore) -> KiwoomBuilder<M, C, HasTokenStore>;
}
```

The full builder is in [kiwoom-client](kiwoom-client.md) and the token store types are in [core-token-store](core-token-store.md). Credentials work the same way as the token storage option: until they are supplied, the builder has no `build()`.

## Requirements

### Credentials

- **KIWOOM-AUTH-1**: `Credentials::paper` and `Credentials::live` return a `Configuration` error when the app key or the app secret is empty, contains whitespace, or contains a character that is not a visible ASCII character (`!`~`~`). The length is not checked.
- **KIWOOM-AUTH-2**: `credentials_from_env` reads only the variables that belong to the builder's mode. `Paper` reads `HOGA_KIWOOM_PAPER_APP_KEY` and `HOGA_KIWOOM_PAPER_APP_SECRET`; `LiveReadOnly` and `LiveTrading` read `HOGA_KIWOOM_LIVE_APP_KEY` and `HOGA_KIWOOM_LIVE_APP_SECRET`.
- **KIWOOM-AUTH-3**: `credentials_from_env` returns a `Configuration` error when a required variable is missing or fails KIWOOM-AUTH-1. The error message contains the variable name and does not contain the value.
- **KIWOOM-AUTH-4**: hoga does not read `.env` files. It reads only the environment variables of the process.
- **KIWOOM-AUTH-5**: The `Debug` output of `Credentials`, the builder, the client and `StoredToken` shows no part of the app key, the app secret or the token.

### Token issuance request

- **KIWOOM-AUTH-10**: The issuance request is `POST /oauth2/token`, and its body is JSON containing `grant_type` (`client_credentials`), `appkey` and `secretkey` (the app secret). It carries no `authorization` header. The base URL follows the environment of the mode.
- **KIWOOM-AUTH-11**: The response's `token` is used as the token and `expires_dt` as the expiry time. `token_type` is not read.
- **KIWOOM-AUTH-12**: `expires_dt` is parsed as Korean time (KST, UTC+9) in the format `YYYYMMDDHHmmss`, exactly 14 digits, and converted to a `jiff::Timestamp` (ADR-0015).
- **KIWOOM-AUTH-13**: A response judged a success (KIWOOM-AUTH-63) is a `Decode` error, and its token is not used, when `token` is missing, is empty or contains a character that cannot be used in an HTTP header (CORE-TOKEN-10), or when the expiry time is missing, cannot be parsed or is earlier than the current time.
- **KIWOOM-AUTH-63**: The issuance response is judged the same way as any other response (KIWOOM-HTTP-30~34) before the token is read. Kiwoom refuses wrong credentials with HTTP 200 and a non-zero `return_code`, so the HTTP status alone does not make an issuance a success. A refusal keeps the broker's code and message.
- **KIWOOM-AUTH-14**: hoga does not resend an issuance request automatically. This includes timeouts. Every issuance request goes out on a new connection, so the HTTP library does not resend it either (for the same reason as KIWOOM-HTTP-43).
- **KIWOOM-AUTH-15**: Within one process, an issuance request for a given `TokenKey` can be sent only after 61 seconds have passed since the previous issuance request was sent, whether or not that request succeeded. This state is shared by every client created with the same `TokenKey` and the same base URL (the registry of ADR-0009). The interval is hoga's own: while a token is valid Kiwoom returns the same token again, so asking sooner gains nothing, and a request that keeps failing (wrong credentials, say) is not repeated every time a caller needs a token.
- **KIWOOM-AUTH-59**: The interval of KIWOOM-AUTH-15 belongs to the key, not to the clients that are alive. When every client of a key has been dropped, including by a `build()` that failed, a client created for the same key and base URL afterwards continues the interval, and during it receives the error of KIWOOM-AUTH-37. The token in memory is not kept. A program that calls `build()` again after a failure therefore sends at most one issuance request per 61 seconds.
- **KIWOOM-AUTH-16**: An issuance request passes through the rate limiter of its API (`au10001`, KIWOOM-HTTP-64) just before it is sent. It waits until its turn comes regardless of the `when_limited` setting, because no request can go out without a token. If the limiter returns an error the request is not sent, and a request that was not sent does not count as a "sent issuance request" for KIWOOM-AUTH-15.
- **KIWOOM-AUTH-62**: An issuance request that failed because no connection could be made (`Error::is_connect`) was not sent, and does not count as a "sent issuance request" for KIWOOM-AUTH-15. The next request that needs a token may try again at once. A request that failed any other way, a timeout included, may have reached Kiwoom and does count.

### Order of obtaining a token

- **KIWOOM-AUTH-20**: When a token is needed, it is looked for in memory, then in the store, then by issuance. Once an earlier step yields a usable token, the later steps are skipped.
- **KIWOOM-AUTH-21**: A "usable token" is a token whose expiry time is later than the current time. A "token due for refresh" is a usable token whose time left until expiry is shorter than the refresh margin (`token_refresh_margin`).
- **KIWOOM-AUTH-22**: `build()` returns the client after obtaining a usable token. If it cannot obtain one, it returns that error. Wrong credentials surface in `build()`, not in the first request.
- **KIWOOM-AUTH-23**: When issuance succeeds, the token is kept in memory and saved to the store. If saving fails, requests continue with that token and the failure is recorded as a `tracing` warning.
- **KIWOOM-AUTH-24**: If loading from the store fails, the token is treated as absent, the next step is taken, and the failure is recorded as a `tracing` warning. A permission error from the store (`Configuration`, CORE-TOKEN-4) is the exception: that error is returned.
- **KIWOOM-AUTH-25**: Every API request carries the `authorization: Bearer <token>` header. The header value is built once when the token is placed in memory and is marked so that it is redacted in debug output. The app key and the app secret are not sent with API requests.
- **KIWOOM-AUTH-26**: If the issuance request of `build()` is refused for the rate limit (a `RateLimited` broker error: code `1700`, or HTTP 429 without a detailed code) and KIWOOM-AUTH-38 does not yield a token either, `build()` returns that `RateLimited` error without waiting.

### Refresh

- **KIWOOM-AUTH-30**: When a request is about to be sent and the token in memory is due for refresh, a refresh is started. While the refresh is in progress, other requests do not wait; they go out with the existing token.
- **KIWOOM-AUTH-31**: When the token in memory is not usable, the request waits until a new token is obtained.
- **KIWOOM-AUTH-32**: Within one process there is only one refresh in progress for a given `TokenKey` and base URL. This holds even when the clients were created separately (the registry of ADR-0009). Requests that need a token at the same time all receive the result of that one refresh. If it failed, they receive the same error.
- **KIWOOM-AUTH-33**: A refresh first loads from the store again. If the store holds a token that expires later than the one in memory and has more than the refresh margin left, that token is used and no issuance request is sent.
- **KIWOOM-AUTH-34**: The refresh runs to completion even if the future of the request that started it is dropped partway.
- **KIWOOM-AUTH-35**: If the expiry time in the issuance response is not later than that of the token in memory (the same token was returned again), memory and the store are left unchanged.
- **KIWOOM-AUTH-36**: If a refresh fails and the existing token is still usable, requests keep going out with the existing token and the failure is recorded as a `tracing` warning. The next refresh attempt follows KIWOOM-AUTH-15 and KIWOOM-AUTH-61.
- **KIWOOM-AUTH-37**: When there is no usable token and KIWOOM-AUTH-15 prevents an issuance request from being sent, the request does not wait for the 61 seconds to pass; it receives the error of the previous issuance. The store is still loaded first (KIWOOM-AUTH-20), and if another process saved a token in the meantime, that token is used.
- **KIWOOM-AUTH-38**: When an issuance request is refused for the rate limit (KIWOOM-AUTH-26), the store is loaded once more. If it holds a usable token, that token is used. This is the case where another process using the same key has just been issued a token.
- **KIWOOM-AUTH-39**: When the clients that use the same issuance state, and all of their clones, are dropped, a refresh in progress ends too. No task is left running.
- **KIWOOM-AUTH-61**: After a refresh fails while the existing token is still usable, requests do not start another refresh until 61 seconds have passed since the failure, whatever the reason was. This includes failures before any issuance request, such as a store that returns `Configuration` or a rate limiter that returns an error, which KIWOOM-AUTH-15 does not cover. Without it every request would start a refresh and log a warning.

### Untrusted input and a blocked store

- **KIWOOM-AUTH-53**: Each load from and each save to the store must finish within 10 seconds. Past that, it is treated as a `Storage` error and KIWOOM-AUTH-23 and KIWOOM-AUTH-24 apply. This keeps an unresponsive store from holding requests that wait for a token forever.
- **KIWOOM-AUTH-54**: If the expiry time in the issuance response is more than 25 hours from the current time, it is shortened to 25 hours from now. A Kiwoom token is valid for 24 hours; the extra hour is headroom for clock differences.
- **KIWOOM-AUTH-55**: If the expiry time of a token loaded from the store is more than 25 hours from the current time, the token is not used and is treated as absent. This is recorded as a `tracing` warning.
- **KIWOOM-AUTH-56**: If the task that obtains a token disappears without reporting a result (a panic, runtime shutdown), the waiting requests receive an `Other` error and the next request starts a new task. The lost task does not keep occupying the slot.
- **KIWOOM-AUTH-57**: A newly issued token is announced to the waiting requests after it has been saved to the store (or after the timeout of KIWOOM-AUTH-53 has passed). This makes sure the token survives even if the process exits right after the announcement.
- **KIWOOM-AUTH-58**: When a client created with a different app secret is alive for the issuance state of the same `TokenKey` and the same base URL, `build()` of the new client returns a `Configuration` error. The error does not contain the app secret. If the two were mixed, every request of one side would be rejected and that side's issuance failures would block the other side's issuance for 61 seconds.

### When the broker rejects the token

A "token rejection" means that the detailed code of an API response is `8005` (the token is not valid) or `8103` (token or device authentication failed). Both are classified as `Auth`, and both arrive with HTTP 200.

- **KIWOOM-AUTH-50**: On a token rejection, the token that was attached to that request is removed from memory and from the store. Only that rejected token is removed. If a different token has arrived in memory or in the store in the meantime, it is left alone. If the store cannot be loaded or the token cannot be removed from it, a `tracing` warning is recorded and processing continues (subject to the timeout of KIWOOM-AUTH-53).
- **KIWOOM-AUTH-60**: The token that was rejected most recently is not taken from the store again. KIWOOM-AUTH-50 clears memory first and the store afterwards, and the removal from the store can fail or be dropped partway; a refresh that reads the store in between would otherwise put the rejected token back in memory. A token obtained by issuance is used even if it equals the rejected one, because the broker has just returned it.
- **KIWOOM-AUTH-51**: If the request that received a token rejection is a query, the query is resent exactly once after a new token is obtained. This resend does not count toward the query's retry attempts (CORE-RETRY-1) and happens only once per query. If a token rejection is received again, an `Auth` error is returned. If a new token cannot be obtained, that error is returned.
- **KIWOOM-AUTH-52**: If the request that received a token rejection is an order, amend or cancel request, it is not resent and an `Auth` error is returned (ADR-0007). This error carries the "order definitely not placed" mark. The token is removed per KIWOOM-AUTH-50, so the next request goes out with a new token. The token is removed even if the response arrives after the caller has stopped waiting.

### Store

- **KIWOOM-AUTH-40**: The `TokenKey` (CORE-TOKEN-1) for Kiwoom is built from the broker label `kiwoom`, the environment label `paper` or `live`, and the app key. `LiveReadOnly` and `LiveTrading` are the same environment and share a token.
- **KIWOOM-AUTH-48**: Code that calls `build()` on a builder for which no storage option was chosen does not compile. hoga defines no default storage option and no default file path (ADR-0008).

## Internal structure

This is not public API. It records the skeleton of the implementation.

- Obtaining a token (loading from the store, the issuance request, saving) is done in a task separate from the request. It therefore runs to completion even if the request that started it is dropped (KIWOOM-AUTH-34), and the waiting requests all receive the result of that task (KIWOOM-AUTH-32).
- The token in memory, the time and error of the previous issuance, and the task in progress are shared through the registry in `hoga-core` (`hoga_core::broker::SharedRegistry`). The name is the same `SharedKey` the rate limiter uses. When every user of the state is dropped, the registry entry is removed automatically.
- The task holds the shared state only through a weak reference, and the state aborts the task when it is dropped (KIWOOM-AUTH-39).
- The slot of the task in progress is cleared when the value handed to the task (`Slot`) is dropped. This holds even if the task panics or is dropped without ever running (KIWOOM-AUTH-56). Even when the slot could not be cleared, a new task is spawned after checking whether the old one has finished (`is_finished`).
- The issuance time is recorded after the limiter grants a turn, just before sending (KIWOOM-AUTH-16).
- A rejected issuance response is classified with the same table as other requests (KIWOOM-HTTP-30~34). The part that reads the body uses the same function too.
- The place that sends the issuance request, the limiter and the clock are plugged in through internal traits (`Issuer`, `Limiter`, `Clock`). Tests use a fake issuer and a paused clock to check expiry and the 61-second limit without waiting. Each request incurs a dynamic dispatch and the allocation of one future, which is negligible next to the round trip of one request (tens of ms).

## Errors

Two of the kinds this spec uses arise on the hoga side, not from a broker response (ADR-0010).

| Kind | Meaning |
|---|---|
| `Configuration` | hoga is configured incorrectly: credentials are missing or malformed, the permissions of the token file or directory are too broad, or the same app key is used with a different app secret (KIWOOM-AUTH-58). Surfaces before a request is sent |
| `Storage` | The token store could not be read or written. Includes exceeding the timeout (KIWOOM-AUTH-53) |

Errors of the token issuance request. Classification follows the table common to all requests (KIWOOM-HTTP-33), and a response that cannot be classified is classified by HTTP status (KIWOOM-HTTP-34).

| Response | Kind | Retryable |
|---|---|---|
| `8001` the app key and app secret did not verify (HTTP 200, measured) | `Auth` | No |
| `8002`, `8003`, `8030`, `8031` and the other key errors | `Auth` | No |
| `1700` issuance asked for too soon (HTTP 429, measured) | `RateLimited` | Yes |
| Any other code | Per KIWOOM-HTTP-33 | Depends on the kind |
| Connection failure, timeout | `Transport` | Yes |
| A body that cannot be judged | By HTTP status (KIWOOM-HTTP-34) | Depends on the kind |
| A success that cannot be read; KIWOOM-AUTH-13 | `Decode` | No |

Errors related to authentication in API requests. They arrive with HTTP 200.

| Response | Kind | What hoga does |
|---|---|---|
| `8005` the token is not valid | `Auth` | KIWOOM-AUTH-50~52 |
| `8103` token or device authentication failed | `Auth` | KIWOOM-AUTH-50~52 |
| `8010` the request came from another address than the token was issued to | `Auth` | Nothing. The caller's network changed, or the key is used from two places |
| `8030`, `8031` a key or token of the other environment | `Auth` | Nothing |

Every error preserves the broker's original code and message (ADR-0010). "Retryable" is the value of `Error::is_retryable()`; it does not mean that hoga retries automatically.

## Edge cases

- **Clock**: Expiry is judged with the system clock. Tests inject the time (ADR-0015). If the clock is behind the Kiwoom server, an expired token can be judged usable. The refresh margin absorbs this difference, and anything beyond it is handled by KIWOOM-AUTH-50~52.
- **A refresh margin that is too large**: When the margin is close to the token's lifetime, a token is due for refresh from the moment it is issued. Even then, because of KIWOOM-AUTH-15 and KIWOOM-AUTH-35, issuance requests do not exceed one per 61 seconds. The builder returns a `Configuration` error when the margin is 6 hours or more (KIWOOM-CLIENT-14).
- **A token rejected right after issuance**: If a token that was just issued is rejected, KIWOOM-AUTH-15 prevents a new issuance for 61 seconds. Requests during that time receive an error saying that issuance is blocked. Kiwoom returns the same token again while it is valid, so a token rejected as invalid may be the same after reissuance. In that case each request ends after one query and one resend, and issuance does not exceed one per 61 seconds.
- **A client that has been idle for a long time**: The first request after the token expires waits until issuance finishes (KIWOOM-AUTH-31). This is the same when that request is an order.
- **Several processes using the same key**: If they share a file store, they share the token (KIWOOM-AUTH-33, KIWOOM-AUTH-38). When two processes request issuance at the same instant, one can be refused for the rate limit and then loads the other's token from the store. If the other has not saved it yet, that request fails.
- **Several processes that do not share a store**: They cannot know about each other's issuance and can be refused for the rate limit. The same applies to a program that chose in-memory storage and is restarted right away (KIWOOM-AUTH-26). The documentation of `token_in_memory()` states this. When issuance is not refused, both receive the same token, because Kiwoom returns the valid one again.
- **Several clients created with the same key**: Within one process they share the issuance state, so issuance requests do not overlap (KIWOOM-AUTH-15, KIWOOM-AUTH-32). If they chose different storage options, an issued token is saved only to the store of the client that performed the issuance.
- **Edge cases of stores and files**: See [core-token-store](core-token-store.md).
- **The token of a request that waited a long time**: A request that waits a long time in the limiter after receiving a token can go out with a token that expired in the meantime. This does not happen when the refresh margin (10 minutes by default) is longer than the wait in the limiter, and when it does happen KIWOOM-AUTH-50~52 handle it.

## Verification

Requirements verified by code review: KIWOOM-AUTH-4. Showing by a test that no code reads `.env` would require changing the working directory, which affects the whole process and disturbs other tests.

KIWOOM-AUTH-48 is checked with a `compile_fail` example in the public documentation.

## Open questions

- From when before the expiry time an issuance request returns a new token. Twenty-five minutes after issuance it returned the same token; five minutes before the expiry it returned a new one, and the old token was refused with `8005` from then on although its expiry time had not passed (measured on the paper server on 2026-12-23). So a refresh (KIWOOM-AUTH-30) that comes too early yields nothing (KIWOOM-AUTH-35 keeps that harmless), and one that succeeds ends the old token at once: a request that is on its way with the old token, or another process that shares the key, gets a token rejection and recovers through KIWOOM-AUTH-50~52. An order caught by this is not resent (KIWOOM-AUTH-52).
- How the server answers a token that reaches its expiry time without having been replaced. The measured token was replaced five minutes before.
- The window of the issuance limit. A second request sent immediately was refused; the guide lists 5 calls per second.
- Whether `8103` should count as a token rejection (see the open questions of [kiwoom-http](kiwoom-http.md)).
- Whether the behaviour above is the same in the live environment. To be verified with a live key.
