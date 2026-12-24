# Kiwoom authentication

- Status: Draft
- Related ADRs: ADR-0002, ADR-0006, ADR-0007, ADR-0008, ADR-0009, ADR-0010, ADR-0011, ADR-0015
- Broker facts: [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

The document as a whole is `Draft` because open questions remain. The requirements divide as shown below. `Accepted` requirements do not depend on the answers to the open questions; `Draft` requirements may change with the answers and are not implemented yet.

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-AUTH-1~5, 10~14, 25, 40, 48, 50~52, 54, 58, 63 |
| Moved | KIWOOM-AUTH-15, 16, 20~24, 26, 30~39, 53, 55~57, 59~62 → the same numbers of TRANSPORT-AUTH in [transport-auth](transport-auth.md) |

How a token is looked for, refreshed and discarded is the same at every broker, so it is specified once in [transport-auth](transport-auth.md). The identifiers that moved there are not reused. This spec keeps what is particular to Kiwoom: the credentials, the issuance request and its response, and which responses count as a token rejection.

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

### Using a token

- **KIWOOM-AUTH-25**: Every API request carries the `authorization: Bearer <token>` header. The header value is built once when the token is placed in memory and is marked so that it is redacted in debug output. The app key and the app secret are not sent with API requests.

### Untrusted input

- **KIWOOM-AUTH-54**: If the expiry time in the issuance response is more than 25 hours from the current time, it is shortened to 25 hours from now. A Kiwoom token is valid for 24 hours; the extra hour is headroom for clock differences.
- **KIWOOM-AUTH-58**: When a client created with a different app secret is alive for the issuance state of the same `TokenKey` and the same base URL, `build()` of the new client returns a `Configuration` error. The error does not contain the app secret. If the two were mixed, every request of one side would be rejected and that side's issuance failures would block the other side's issuance for 61 seconds.

### When the broker rejects the token

A "token rejection" means that the detailed code of an API response is `8005` (the token is not valid) or `8103` (token or device authentication failed). Both are classified as `Auth`, and both arrive with HTTP 200.

- **KIWOOM-AUTH-50**: Only a token rejection as defined above counts as one. On a token rejection, the token that was attached to that request is reported as rejected and discarded (TRANSPORT-AUTH-50, TRANSPORT-AUTH-60). No other error discards a token.
- **KIWOOM-AUTH-51**: If the request that received a token rejection is a query, the query is resent exactly once after a new token is obtained. This resend does not count toward the query's retry attempts (CORE-RETRY-1) and happens only once per query. If a token rejection is received again, an `Auth` error is returned. If a new token cannot be obtained, that error is returned.
- **KIWOOM-AUTH-52**: If the request that received a token rejection is an order, amend or cancel request, it is not resent and an `Auth` error is returned (ADR-0007). This error carries the "order definitely not placed" mark. The token is removed per KIWOOM-AUTH-50, so the next request goes out with a new token. The token is removed even if the response arrives after the caller has stopped waiting.

### Store

- **KIWOOM-AUTH-40**: The `TokenKey` (CORE-TOKEN-1) for Kiwoom is built from the broker label `kiwoom`, the environment label `paper` or `live`, and the app key. `LiveReadOnly` and `LiveTrading` are the same environment and share a token.
- **KIWOOM-AUTH-48**: Code that calls `build()` on a builder for which no storage option was chosen does not compile. hoga defines no default storage option and no default file path (ADR-0008).

## Internal structure

This is not public API. It records the skeleton of the implementation.

- Obtaining a token (loading from the store, the issuance request, saving) is done in a task separate from the request. It therefore runs to completion even if the request that started it is dropped (TRANSPORT-AUTH-34), and the waiting requests all receive the result of that task (TRANSPORT-AUTH-32).
- The token in memory, the time and error of the previous issuance, and the task in progress are shared through the registry in `hoga-core` (`hoga_core::broker::SharedRegistry`). The name is the same `SharedKey` the rate limiter uses. When every user of the state is dropped, the registry entry is removed automatically.
- The task holds the shared state only through a weak reference, and the state aborts the task when it is dropped (TRANSPORT-AUTH-39).
- The slot of the task in progress is cleared when the value handed to the task (`Slot`) is dropped. This holds even if the task panics or is dropped without ever running (TRANSPORT-AUTH-56). Even when the slot could not be cleared, a new task is spawned after checking whether the old one has finished (`is_finished`).
- The issuance time is recorded after the limiter grants a turn, just before sending (TRANSPORT-AUTH-16).
- A rejected issuance response is classified with the same table as other requests (KIWOOM-HTTP-30~34). The part that reads the body uses the same function too.
- The place that sends the issuance request, the limiter and the clock are plugged in through internal traits (`Issuer`, `Limiter`, `Clock`). Tests use a fake issuer and a paused clock to check expiry and the 61-second limit without waiting. Each request incurs a dynamic dispatch and the allocation of one future, which is negligible next to the round trip of one request (tens of ms).

## Errors

Two of the kinds this spec uses arise on the hoga side, not from a broker response (ADR-0010).

| Kind | Meaning |
|---|---|
| `Configuration` | hoga is configured incorrectly: credentials are missing or malformed, the permissions of the token file or directory are too broad, or the same app key is used with a different app secret (KIWOOM-AUTH-58). Surfaces before a request is sent |
| `Storage` | The token store could not be read or written. Includes exceeding the timeout (TRANSPORT-AUTH-53) |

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
- **A refresh margin that is too large**: When the margin is close to the token's lifetime, a token is due for refresh from the moment it is issued. Even then, because of TRANSPORT-AUTH-15 and TRANSPORT-AUTH-35, issuance requests do not exceed one per 61 seconds. The builder returns a `Configuration` error when the margin is 6 hours or more (KIWOOM-CLIENT-14).
- **A token rejected right after issuance**: If a token that was just issued is rejected, TRANSPORT-AUTH-15 prevents a new issuance for 61 seconds. Requests during that time receive an error saying that issuance is blocked. Kiwoom returns the same token again while it is valid, so a token rejected as invalid may be the same after reissuance. In that case each request ends after one query and one resend, and issuance does not exceed one per 61 seconds.
- **A client that has been idle for a long time**: The first request after the token expires waits until issuance finishes (TRANSPORT-AUTH-31). This is the same when that request is an order.
- **Several processes using the same key**: If they share a file store, they share the token (TRANSPORT-AUTH-33, TRANSPORT-AUTH-38). When two processes request issuance at the same instant, one can be refused for the rate limit and then loads the other's token from the store. If the other has not saved it yet, that request fails.
- **Several processes that do not share a store**: They cannot know about each other's issuance and can be refused for the rate limit. The same applies to a program that chose in-memory storage and is restarted right away (TRANSPORT-AUTH-26). The documentation of `token_in_memory()` states this. When issuance is not refused, both receive the same token, because Kiwoom returns the valid one again.
- **Several clients created with the same key**: Within one process they share the issuance state, so issuance requests do not overlap (TRANSPORT-AUTH-15, TRANSPORT-AUTH-32). If they chose different storage options, an issued token is saved only to the store of the client that performed the issuance.
- **Edge cases of stores and files**: See [core-token-store](core-token-store.md).
- **The token of a request that waited a long time**: A request that waits a long time in the limiter after receiving a token can go out with a token that expired in the meantime. This does not happen when the refresh margin (10 minutes by default) is longer than the wait in the limiter, and when it does happen KIWOOM-AUTH-50~52 handle it.

## Verification

Requirements verified by code review: KIWOOM-AUTH-4. Showing by a test that no code reads `.env` would require changing the working directory, which affects the whole process and disturbs other tests.

KIWOOM-AUTH-48 is checked with a `compile_fail` example in the public documentation.

## Open questions

- From when before the expiry time an issuance request returns a new token. Twenty-five minutes after issuance it returned the same token; five minutes before the expiry it returned a new one, and the old token was refused with `8005` from then on although its expiry time had not passed (measured on the paper server on 2026-12-23). So a refresh (TRANSPORT-AUTH-30) that comes too early yields nothing (TRANSPORT-AUTH-35 keeps that harmless), and one that succeeds ends the old token at once: a request that is on its way with the old token, or another process that shares the key, gets a token rejection and recovers through KIWOOM-AUTH-50~52. An order caught by this is not resent (KIWOOM-AUTH-52).
- How the server answers a token that reaches its expiry time without having been replaced. The measured token was replaced five minutes before.
- The window of the issuance limit. A second request sent immediately was refused; the guide lists 5 calls per second.
- Whether `8103` should count as a token rejection (see the open questions of [kiwoom-http](kiwoom-http.md)).
- Whether the behaviour above is the same in the live environment. To be verified with a live key.
