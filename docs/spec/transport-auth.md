# Token handling shared by the broker crates

- Status: Implemented
- Related ADRs: ADR-0008, ADR-0009, ADR-0011, ADR-0016

## Scope

Covers how `hoga-transport` hands out an access token that is usable now: looking for it in memory, in the token store and by issuance, refreshing it before it expires, and discarding it when the broker rejects it. The broker crates use this unchanged.

Does not cover:

- What an issuance request and its response look like, and which broker codes mean what. Each broker's auth spec covers them ([kis-auth](kis-auth.md), [kiwoom-auth](kiwoom-auth.md)).
- The behaviour of the stores. [core-token-store](core-token-store.md) covers it.
- What a request does after its token was rejected (resending a query, never resending an order). Each broker's auth and HTTP specs cover it.

The requirements were moved here from KIS-AUTH and KIWOOM-AUTH when the code of the two crates was merged, and keep their numbers: TRANSPORT-AUTH-20 is what TRANSPORT-AUTH-20 and TRANSPORT-AUTH-20 were. Numbers that stayed with the brokers are not used here.

## Public API

`hoga-transport` is not for use by programs and makes no promise of stability (ADR-0016). This is what the broker crates build on.

```rust
pub trait Issuer: Send + Sync + 'static {
    /// Sends one issuance request.
    fn issue(&self) -> BoxFuture<'_, Result<StoredToken>>;
}

pub trait Clock: Send + Sync + 'static { fn now(&self) -> Timestamp; }

pub trait TokenSource: Send + Sync + 'static {
    fn authorization(&self) -> BoxFuture<'_, Result<HeaderValue>>;
    fn rejected<'a>(&'a self, authorization: &'a HeaderValue) -> BoxFuture<'a, ()>;
}

pub struct Sources { key, store, issuer, limiter, issue_api, clock, refresh_margin }

impl Tokens {
    pub fn shared(key: &SharedKey, app_secret: &str, sources: Sources) -> Result<Self>;
    pub fn isolated(sources: Sources) -> Self;
    pub async fn authorization(&self) -> Result<HeaderValue>;
    pub async fn rejected(&self, authorization: &HeaderValue);
}
```

In the requirements, "a client" is a broker client that holds a `Tokens`, and "the same key" means the same `SharedKey`, which a broker crate builds from the `TokenKey` and the base URL.

## Requirements

### Secrets

- **TRANSPORT-AUTH-5**: The `Debug` output of `Tokens` shows no part of the token or of the app secret.

### Issuance

- **TRANSPORT-AUTH-15**: Within one process, an issuance request for a given `TokenKey` can be sent only after 61 seconds have passed since the previous issuance request was sent, whether or not that request succeeded. This state is shared by every client created with the same `TokenKey` and the same base URL (the registry of ADR-0009).
- **TRANSPORT-AUTH-59**: The interval of TRANSPORT-AUTH-15 belongs to the key, not to the clients that are alive. When every client of a key has been dropped, including by a `build()` that failed, a client created for the same key and base URL afterwards continues the interval, and during it receives the error of TRANSPORT-AUTH-37. The token in memory is not kept. A program that calls `build()` again after a failure therefore sends at most one issuance request per 61 seconds.
- **TRANSPORT-AUTH-16**: An issuance request passes through the rate limiter just before it is sent, under the name of the issuance API that the broker crate gives, and with the priority of an order (ADR-0009). The broker crate supplies a limiter that waits for its turn whatever the `when_limited` setting is, because no request can go out without a token. If the limiter returns an error the request is not sent, and a request that was not sent does not count as a "sent issuance request" for TRANSPORT-AUTH-15.
- **TRANSPORT-AUTH-62**: An issuance request that failed because no connection could be made (`Error::is_connect`) was not sent, and does not count as a "sent issuance request" for TRANSPORT-AUTH-15. The next request that needs a token may try again at once. A request that failed any other way, a timeout included, may have reached the broker and does count.

### Using a token

- **TRANSPORT-AUTH-20**: When a token is needed, it is looked for in memory, then in the store, then by issuance. Once an earlier step yields a usable token, the later steps are skipped.
- **TRANSPORT-AUTH-21**: A "usable token" is a token whose expiry time is later than the current time. A "token due for refresh" is a usable token whose time left until expiry is shorter than the refresh margin (`token_refresh_margin`).
- **TRANSPORT-AUTH-22**: `Tokens::authorization` called before any request returns only after a usable token has been obtained, and returns the error if none can be. A broker client calls it in `build()`, so wrong credentials surface there and not in the first request.
- **TRANSPORT-AUTH-23**: When issuance succeeds, the token is kept in memory and saved to the store. If saving fails, requests continue with that token and the failure is recorded as a `tracing` warning.
- **TRANSPORT-AUTH-24**: If loading from the store fails, the token is treated as absent, the next step is taken, and the failure is recorded as a `tracing` warning. A permission error from the store (`Configuration`, CORE-TOKEN-4) is the exception: that error is returned.
- **TRANSPORT-AUTH-26**: When there is no usable token and the issuance request is refused for the broker's rate limit, and TRANSPORT-AUTH-38 does not yield a token either, the request receives that `RateLimited` error without waiting.

### Refresh

- **TRANSPORT-AUTH-30**: When a request is about to be sent and the token in memory is due for refresh, a refresh is started. While the refresh is in progress, other requests do not wait; they go out with the existing token.
- **TRANSPORT-AUTH-31**: When the token in memory is not usable, the request waits until a new token is obtained.
- **TRANSPORT-AUTH-32**: Within one process there is only one refresh in progress for a given `TokenKey` and base URL. This holds even when the clients were created separately (the registry of ADR-0009). Requests that need a token at the same time all receive the result of that one refresh. If it failed, they receive the same error.
- **TRANSPORT-AUTH-33**: A refresh first loads from the store again. If the store holds a token that expires later than the one in memory and has more than the refresh margin left, that token is used and no issuance request is sent.
- **TRANSPORT-AUTH-34**: The refresh runs to completion even if the future of the request that started it is dropped partway.
- **TRANSPORT-AUTH-35**: If the expiry time in the issuance response is not later than that of the token in memory (the same token was returned again), memory and the store are left unchanged.
- **TRANSPORT-AUTH-36**: If a refresh fails and the existing token is still usable, requests keep going out with the existing token and the failure is recorded as a `tracing` warning. The next refresh attempt follows TRANSPORT-AUTH-15 and TRANSPORT-AUTH-61.
- **TRANSPORT-AUTH-37**: When there is no usable token and TRANSPORT-AUTH-15 prevents an issuance request from being sent, the request does not wait for the 61 seconds to pass; it receives the error of the previous issuance. The store is still loaded first (TRANSPORT-AUTH-20), and if another process saved a token in the meantime, that token is used.
- **TRANSPORT-AUTH-38**: When an issuance request is refused for the broker's rate limit (a `RateLimited` error that carries the broker's code), the store is loaded once more. If it holds a usable token, that token is used. This is the case where another process using the same key has just been issued a token.
- **TRANSPORT-AUTH-39**: When the clients that use the same issuance state, and all of their clones, are dropped, a refresh in progress ends too. No task is left running.
- **TRANSPORT-AUTH-61**: After a refresh fails while the existing token is still usable, requests do not start another refresh until 61 seconds have passed since the failure, whatever the reason was. This includes failures before any issuance request, such as a store that returns `Configuration` or a rate limiter that returns an error, which TRANSPORT-AUTH-15 does not cover. Without it every request would start a refresh and log a warning.

### Robustness

- **TRANSPORT-AUTH-53**: Each load from and each save to the store must finish within 10 seconds. Past that, it is treated as a `Storage` error and TRANSPORT-AUTH-23 and TRANSPORT-AUTH-24 apply. This keeps an unresponsive store from holding requests that wait for a token forever.
- **TRANSPORT-AUTH-55**: If the expiry time of a token loaded from the store is more than 25 hours from the current time, the token is not used and is treated as absent. This is recorded as a `tracing` warning.
- **TRANSPORT-AUTH-56**: If the task that obtains a token disappears without reporting a result (a panic, runtime shutdown), the waiting requests receive an `Other` error and the next request starts a new task. The lost task does not keep occupying the slot.
- **TRANSPORT-AUTH-57**: A newly issued token is announced to the waiting requests after it has been saved to the store (or after the timeout of TRANSPORT-AUTH-53 has passed). This makes sure the token survives even if the process exits right after the announcement.

### When the broker rejects the token

- **TRANSPORT-AUTH-50**: When a token is reported as rejected by the broker (`TokenSource::rejected`), it is removed from memory and from the store. Only the reported token is removed. If a different token has arrived in memory or in the store in the meantime, it is left alone. If the store cannot be loaded or the token cannot be removed from it, a `tracing` warning is recorded and processing continues (subject to the timeout of TRANSPORT-AUTH-53).
- **TRANSPORT-AUTH-60**: The token that was rejected most recently is not taken from the store again. TRANSPORT-AUTH-50 clears memory first and the store afterwards, and the removal from the store can fail or be dropped partway; a refresh that reads the store in between would otherwise put the rejected token back in memory. A token obtained by issuance is used even if it equals the rejected one, because the broker has just returned it.

## Errors

| Kind | Meaning |
|---|---|
| `Storage` | The token store could not be read or written. Includes exceeding the timeout (TRANSPORT-AUTH-53) |
| `RateLimited` | Issuance may not be sent yet (TRANSPORT-AUTH-37), or the broker refused it for its rate limit (TRANSPORT-AUTH-26) |
| `Other` | The task that obtains a token was lost (TRANSPORT-AUTH-56), or every client that used the token has been dropped |

An error of the issuance request itself is passed on as the broker crate's `Issuer` returned it.

## Edge cases

- **A refresh margin that is too large**: When the margin is close to the token's lifetime, a token is due for refresh from the moment it is issued. Even then, because of TRANSPORT-AUTH-15 and TRANSPORT-AUTH-35, issuance requests do not exceed one per 61 seconds.
- **A token rejected right after issuance**: TRANSPORT-AUTH-15 prevents a new issuance for 61 seconds. Requests during that time receive an error saying that issuance is blocked.
- **Several processes using the same key**: If they share a file store, they share the token (TRANSPORT-AUTH-33, TRANSPORT-AUTH-38).
- **Several clients created with the same key**: Within one process they share the issuance state, so issuance requests do not overlap (TRANSPORT-AUTH-15, TRANSPORT-AUTH-32). If they chose different stores, an issued token is saved only to the store of the client that performed the issuance.

## Internal structure

- Obtaining a token (loading from the store, the issuance request, saving) is done in a task separate from the request. It therefore runs to completion even if the request that started it is dropped (TRANSPORT-AUTH-34), and the waiting requests all receive the result of that task (TRANSPORT-AUTH-32).
- The token in memory, the time and error of the previous issuance, and the task in progress are shared through the registry in `hoga-core` (`hoga_core::broker::SharedRegistry`). When every user of the state is dropped, the registry entry is removed automatically.
- The task holds the shared state only through a weak reference, and the state aborts the task when it is dropped (TRANSPORT-AUTH-39).
- The slot of the task in progress is cleared when the value handed to the task (`Slot`) is dropped. This holds even if the task panics or is dropped without ever running (TRANSPORT-AUTH-56).
- The issuance time is recorded after the limiter grants a turn, just before sending (TRANSPORT-AUTH-16).

## Open questions

None.
