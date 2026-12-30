# Toss client and builder

- Status: Draft
- Related ADRs: ADR-0003, ADR-0006, ADR-0008, ADR-0009, ADR-0011, ADR-0016, ADR-0022
- Broker facts: [docs/brokers/toss.md](../brokers/toss.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | TOSS-CLIENT-1~8, 10~14, 16, 17, 20~24, 30~33 |

The numbering follows [kis-client](kis-client.md): a requirement with the same number covers the same subject at every broker. TOSS-CLIENT-9 and 18 are not used: Toss Securities has one environment, so there are no credentials or base URLs of another environment to refuse. TOSS-CLIENT-15 is not used either: the builder takes no request interval, because each group of APIs has its own (TOSS-HTTP-57).

## Scope

Covers:

- The client `Toss<M>` and its modes
- The stages and settings of the builder
- What `build()` does
- The conversion that lowers the live order permission

Does not cover:

- Credentials and tokens. [toss-auth](toss-auth.md) covers them.
- How requests are sent and limited. The HTTP spec covers it.
- Accounts and the individual quote, account and order features. Each has its own spec.
- Realtime connections.

## Public API

The mode types live in `hoga-core` ([core-mode](core-mode.md)) and `hoga-toss` re-exports the two it uses. The builder's state markers live in the `hoga_toss::builder` module.

```rust
#[derive(Clone)]
pub struct Toss<M: LiveMode = LiveReadOnly> { /* ... */ }

impl Toss<LiveReadOnly> {
    pub fn builder() -> TossBuilder<NoMode, NoCredentials, NoTokenStore>;
}

impl Toss<LiveTrading> {
    pub fn read_only(&self) -> Toss<LiveReadOnly>;
}

/// `M` is the mode (or `NoMode`), `C` records whether credentials were supplied, and `S`
/// records whether a token storage option was chosen.
pub struct TossBuilder<M, C, S> { /* ... */ }

// The mode is chosen before credentials are supplied.
impl<S> TossBuilder<NoMode, NoCredentials, S> {
    pub fn live(self) -> TossBuilder<LiveReadOnly, NoCredentials, S>;
}
impl<S> TossBuilder<LiveReadOnly, NoCredentials, S> {
    pub fn allow_live_orders(self) -> TossBuilder<LiveTrading, NoCredentials, S>;
}

impl<M, C, S> TossBuilder<M, C, S> {
    pub fn base_url(self, url: impl Into<String>) -> Self;
    pub fn connect_timeout(self, timeout: Duration) -> Self;
    pub fn request_timeout(self, timeout: Duration) -> Self;
    pub fn retry(self, policy: RetryPolicy) -> Self;
    pub fn when_limited(self, mode: WhenLimited) -> Self;
    pub fn rate_limiter(self, limiter: RateLimiter) -> Self;
    pub fn token_refresh_margin(self, margin: Duration) -> Self;
}

impl<M: LiveMode> TossBuilder<M, HasCredentials, HasTokenStore> {
    pub async fn build(self) -> Result<Toss<M>>;
}
```

The methods for credentials and token storage are in [toss-auth](toss-auth.md). The builder takes no request interval (`rate_limit`): Toss Securities limits each group of APIs separately, so one interval would fit none of them. `rate_limiter` replaces the limiters of every group with one.

The bound `LiveMode` ([core-mode](core-mode.md), CORE-MODE-5) is what keeps a paper client from being named (TOSS-CLIENT-4). Code that is generic over the mode of a Toss client writes the same bound.

## Requirements

### Modes

- **TOSS-CLIENT-1**: `Toss::builder()` has no mode. Calling `.live()` makes it `LiveReadOnly`, and calling `.allow_live_orders()` on that makes it `LiveTrading` (ADR-0006, ADR-0022). A builder without a mode has no `build()`, so a program cannot reach the live server without the word `live` in its code.
- **TOSS-CLIENT-2**: `.allow_live_orders()` exists only on a `LiveReadOnly` builder.
- **TOSS-CLIENT-3**: `.live()` and `.allow_live_orders()` exist only on a builder to which credentials have not been supplied yet, and credentials can be supplied only to a builder that has a mode.
- **TOSS-CLIENT-4**: `Toss<M>` exists for `LiveReadOnly` and `LiveTrading` only: `M` must be a mode of the live environment. Code that names `Toss<Paper>` does not compile.
- **TOSS-CLIENT-5**: Both modes use the same base URL (`https://openapi.tossinvest.com`), the same environment variables (TOSS-AUTH-2) and the same token (TOSS-AUTH-40).
- **TOSS-CLIENT-6**: The internal path that sends order, amend and cancel requests exists only on `Toss<M: OrdersAllowed>` (CORE-MODE-3). Code that calls a feature using that path on `Toss<LiveReadOnly>` does not compile. The query path exists in both modes.
- **TOSS-CLIENT-7**: `Toss<LiveTrading>::read_only()` returns a `Toss<LiveReadOnly>` that shares the connections, the token and the rate limiter. It sends no request. `LiveReadOnly` does not have this method.
- **TOSS-CLIENT-8**: There is no way to change the mode of a built client to `LiveTrading`.

### Builder stages

- **TOSS-CLIENT-10**: Code that calls `build()` on a builder to which credentials were not supplied does not compile.
- **TOSS-CLIENT-11**: Code that calls `build()` on a builder for which no token storage option was chosen does not compile (TOSS-AUTH-48).
- **TOSS-CLIENT-12**: The mode, the credentials and the token storage option can each be set only once.
- **TOSS-CLIENT-13**: `token_cache_dir` performs the same checks as `FileTokenStore::new` and returns the same errors (CORE-TOKEN-2~8).
- **TOSS-CLIENT-14**: Setting methods store the value without checking it. An invalid value becomes a `Configuration` error in `build()`. This applies to the base URL (TRANSPORT-HTTP-2), a timeout of 0 (TRANSPORT-HTTP-20) and a refresh margin of 6 hours or more.
- **TOSS-CLIENT-16**: When a limiter is given directly with `rate_limiter`, that one limiter is used for every API and the registry's limiters are not (ADR-0009).
- **TOSS-CLIENT-17**: The `Debug` output of the builder and the client shows no part of the client ID, the client secret or the token (TOSS-AUTH-5). The base URL given to the builder is shown only when it passes the checks of TRANSPORT-HTTP-2; otherwise it is shown as `<invalid address>`.

### `build()`

- **TOSS-CLIENT-20**: `build()` returns the client after obtaining a usable token (TRANSPORT-AUTH-22). It looks in memory, then in the store, then issues one (TRANSPORT-AUTH-20). Issuing one invalidates the token of every other program that uses the same client ID without sharing the store (TOSS-AUTH edge cases).
- **TOSS-CLIENT-21**: If no token can be obtained, `build()` returns that error. Wrong credentials and an address that is not allowed are `Auth`, the issuance limit is `RateLimited`, and a transport failure is `Transport`.
- **TOSS-CLIENT-22**: Clients created in the same process with the same credentials and the same base URL share the token issuance state and the rate limiters (ADR-0009). The second `build()` sends no issuance request.
- **TOSS-CLIENT-23**: When a `LiveTrading` client is created, `build()` records a `tracing` warning (ADR-0006). In `LiveReadOnly` it does not.
- **TOSS-CLIENT-24**: `build()` must be called inside a tokio runtime. Calling it outside one is a `Configuration` error.

### Client

- **TOSS-CLIENT-30**: The client can be cloned. A clone shares the connections, the token and the rate limiter with the original.
- **TOSS-CLIENT-31**: When the client and all of its clones are dropped, the connections are closed and a token refresh in progress ends (TRANSPORT-HTTP-13, TRANSPORT-AUTH-39).
- **TOSS-CLIENT-32**: The client is `Send` and `Sync`.
- **TOSS-CLIENT-33**: hoga does not read the mode from an environment variable or a configuration file (ADR-0006).

## Errors

| Situation | Kind |
|---|---|
| An environment variable is missing or malformed | `Configuration` (`credentials_from_env`) |
| The permissions of the token directory or file are too broad | `Configuration` (`token_cache_dir`, `build`) |
| The base URL, a timeout or the refresh margin is invalid | `Configuration` (`build`) |
| A client exists that uses the same client ID with a different client secret (TOSS-AUTH-58) | `Configuration` (`build`) |
| The credentials are wrong; the address is not an allowed IP address | `Auth` (`build`) |
| Token issuance limit | `RateLimited` (`build`) |
| Connection failure, timeout | `Transport` (`build`) |

## Verification

Requirements verified by code review: TOSS-CLIENT-8, 33, which require that a method or code does not exist.

What must not compile (TOSS-CLIENT-1~4, 7, 10~12) is checked with `compile_fail` examples in the public documentation, each paired with an example that compiles. TOSS-CLIENT-6 gets its `compile_fail` example with the first feature that places an order ([toss-order](toss-order.md)); until then no public method uses the mutation path. The rest is checked with a fake server on loopback.

## Open questions

- Whether `build()` should issue a token at all when the store is empty, given that issuing one cuts off other programs using the same client. It does, as at the other brokers; a program that must not issue can share the store.
