# KIS client and builder

- Status: Draft
- Related ADRs: ADR-0003, ADR-0006, ADR-0008, ADR-0009, ADR-0011, ADR-0016
- Broker facts: [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-CLIENT-1~18, 20~24, 30~33 |
| Not implemented | Implementations of the feature traits (`MarketData`, `Account`, `Trading`). Each feature's spec covers them |

## Scope

Covers:

- The client `Kis<M>` and its modes
- The stages and settings of the builder
- What `build()` does
- The conversion that lowers the live order permission

Does not cover:

- Credentials and tokens. [kis-auth](kis-auth.md) covers them.
- How requests are sent. [kis-http](kis-http.md) covers it.
- The individual quote, account and order features. Each feature's spec covers them.
- Realtime connections and allowing plaintext connections (ADR-0012). The realtime spec covers them.

## Public API

The mode and environment types live in `hoga-core` ([core-mode](core-mode.md)) and `hoga-kis` re-exports them. The builder's state markers (`NoCredentials` and so on) live in the `hoga_kis::builder` module.

```rust
// hoga-core (core-mode.md)
pub enum Paper {}
pub enum LiveReadOnly {}
pub enum LiveTrading {}
pub trait Mode { type Environment: Environment; type Orders: OrderPermission; /* ... */ }
pub trait OrdersAllowed: Mode<Orders = Permitted> {}

// hoga-kis
/// Credentials whose type records the environment (kis-auth.md).
pub struct Credentials<E: Environment> { /* ... */ }

#[derive(Clone)]
pub struct Kis<M: Mode = Paper> { /* ... */ }

impl Kis<Paper> {
    pub fn builder() -> KisBuilder<Paper, NoCredentials, NoTokenStore>;
}

impl Kis<LiveTrading> {
    pub fn read_only(&self) -> Kis<LiveReadOnly>;
}

/// `M` is the mode, `C` records whether credentials were supplied, and `S` records whether a
/// token storage option was chosen.
pub struct KisBuilder<M, C, S> { /* ... */ }

// The mode is chosen before credentials are supplied.
impl<S> KisBuilder<Paper, NoCredentials, S> {
    pub fn live(self) -> KisBuilder<LiveReadOnly, NoCredentials, S>;
}
impl<S> KisBuilder<LiveReadOnly, NoCredentials, S> {
    pub fn allow_live_orders(self) -> KisBuilder<LiveTrading, NoCredentials, S>;
}

impl<M: Mode, S> KisBuilder<M, NoCredentials, S> {
    pub fn credentials(self, credentials: Credentials<M::Environment>) -> KisBuilder<M, HasCredentials, S>;
    pub fn credentials_from_env(self) -> Result<KisBuilder<M, HasCredentials, S>>;
}

impl<M, C> KisBuilder<M, C, NoTokenStore> {
    pub fn token_in_memory(self) -> KisBuilder<M, C, HasTokenStore>;
    pub fn token_cache_dir(self, dir: impl Into<PathBuf>) -> Result<KisBuilder<M, C, HasTokenStore>>;
    pub fn token_store(self, store: impl TokenStore) -> KisBuilder<M, C, HasTokenStore>;
}

impl<M, C, S> KisBuilder<M, C, S> {
    pub fn base_url(self, url: impl Into<String>) -> Self;
    pub fn connect_timeout(self, timeout: Duration) -> Self;
    pub fn request_timeout(self, timeout: Duration) -> Self;
    pub fn retry(self, policy: RetryPolicy) -> Self;
    pub fn rate_limit(self, limit: RateLimit) -> Self;
    pub fn when_limited(self, mode: WhenLimited) -> Self;
    pub fn rate_limiter(self, limiter: RateLimiter) -> Self;
    pub fn token_refresh_margin(self, margin: Duration) -> Self;
}

impl<M: Mode> KisBuilder<M, HasCredentials, HasTokenStore> {
    pub async fn build(self) -> Result<Kis<M>>;
}
```

## Requirements

### Modes

- **KIS-CLIENT-1**: The mode of `Kis::builder()` is `Paper`. Calling `.live()` makes it `LiveReadOnly`, and calling `.allow_live_orders()` on that makes it `LiveTrading` (ADR-0006).
- **KIS-CLIENT-2**: `.allow_live_orders()` exists only on a `LiveReadOnly` builder. Code that calls it on a `Paper` builder does not compile.
- **KIS-CLIENT-3**: `.live()` and `.allow_live_orders()` exist only on a builder to which credentials have not been supplied yet. Code that changes the mode after supplying credentials does not compile. This prevents creating a live client with credentials read from the paper trading environment variables.
- **KIS-CLIENT-4**: There are exactly three modes, `Paper`, `LiveReadOnly` and `LiveTrading`, and `Mode` cannot be implemented outside hoga (CORE-MODE-1).
- **KIS-CLIENT-5**: The environment of the mode (CORE-MODE-2) determines the default base URL (KIS-HTTP-1), the environment variables that are read (KIS-AUTH-2), the name of the token (KIS-AUTH-40) and the default request interval (KIS-HTTP-57).
- **KIS-CLIENT-6**: The internal path that sends order, amend and cancel requests exists only on `Kis<M: OrdersAllowed>` (CORE-MODE-3). Code that calls a feature using that path on `Kis<LiveReadOnly>` does not compile. The query path exists in every mode.
- **KIS-CLIENT-7**: `Kis<LiveTrading>::read_only()` returns a `Kis<LiveReadOnly>` that shares the connections, the token and the rate limiter. It sends no request. `Paper` and `LiveReadOnly` do not have this method.
- **KIS-CLIENT-8**: There is no way to change the mode of a built client to `LiveTrading`.
- **KIS-CLIENT-9**: `credentials` accepts only credentials for the same environment as the builder's mode (`Credentials<M::Environment>`). Code that gives a paper key (`Credentials::paper`) to a live builder, or a live key to a paper builder, does not compile (ADR-0006).

### Builder stages

- **KIS-CLIENT-10**: Code that calls `build()` on a builder to which credentials were not supplied does not compile.
- **KIS-CLIENT-11**: Code that calls `build()` on a builder for which no token storage option was chosen does not compile (KIS-AUTH-48).
- **KIS-CLIENT-12**: Credentials and the token storage option can each be set only once. Code that sets either twice does not compile.
- **KIS-CLIENT-13**: `token_cache_dir` performs the same checks as `FileTokenStore::new` and returns the same errors (KIS-AUTH-44).
- **KIS-CLIENT-14**: Setting methods store the value without checking it. An invalid value becomes a `Configuration` error in `build()`. This applies to the base URL (TRANSPORT-HTTP-2), a timeout of 0 (TRANSPORT-HTTP-20) and a refresh margin of 6 hours or more.
- **KIS-CLIENT-15**: When `rate_limit` sets a request interval shorter than the default, `build()` records a `tracing` warning (ADR-0009). A longer interval is accepted without a warning.
- **KIS-CLIENT-16**: When a limiter is given directly with `rate_limiter`, that limiter is used and the registry's limiter is not. The values of `rate_limit` and `when_limited` are not used. This is for turning the limiter off or isolating it in tests (ADR-0009).
- **KIS-CLIENT-17**: The `Debug` output of the builder and the client shows no part of the app key, the app secret or the token (KIS-AUTH-5). The base URL given to the builder is shown only when it passes the checks of TRANSPORT-HTTP-2; otherwise it is shown as `<invalid address>`. This keeps user information that may be embedded in the URL from being exposed.
- **KIS-CLIENT-18**: When the base URL is the official URL (KIS-HTTP-1) of an environment other than the mode's, `build()` returns a `Configuration` error. This keeps a live client's requests from going to the paper server, and the reverse.

### `build()`

- **KIS-CLIENT-20**: `build()` returns the client after obtaining a usable token (TRANSPORT-AUTH-22). It looks in memory, then in the store, then issues one (TRANSPORT-AUTH-20).
- **KIS-CLIENT-21**: If no token can be obtained, `build()` returns that error. Wrong credentials are `Auth`, the issuance limit is `RateLimited` (KIS-AUTH-26), and a transport failure is `Transport`.
- **KIS-CLIENT-22**: Clients created in the same process with the same credentials, the same environment and the same base URL share the token issuance state and the rate limiter (ADR-0009). The second `build()` sends no issuance request.
- **KIS-CLIENT-23**: When a `LiveTrading` client is created, `build()` records a `tracing` warning (ADR-0006). In other modes it does not.
- **KIS-CLIENT-24**: `build()` must be called inside a tokio runtime. Calling it outside one is a `Configuration` error.

### Client

- **KIS-CLIENT-30**: The client can be cloned. A clone shares the connections, the token and the rate limiter with the original.
- **KIS-CLIENT-31**: When the client and all of its clones are dropped, the connections are closed and a token refresh in progress ends (TRANSPORT-HTTP-13, TRANSPORT-AUTH-39). There is no separate cleanup function to call.
- **KIS-CLIENT-32**: The client is `Send` and `Sync`.
- **KIS-CLIENT-33**: hoga does not read the mode from an environment variable or a configuration file (ADR-0006).

## Errors

| Situation | Kind |
|---|---|
| An environment variable is missing or malformed | `Configuration` (`credentials_from_env`) |
| The permissions of the token directory are too broad | `Configuration` (`token_cache_dir`) |
| The base URL, a timeout or the refresh margin is invalid; the official URL of another environment | `Configuration` (`build`) |
| The permissions of the token file are too broad | `Configuration` (`build`) |
| A client exists that uses the same app key with a different app secret (KIS-AUTH-58) | `Configuration` (`build`) |
| The credentials are wrong | `Auth` (`build`) |
| Token issuance limit | `RateLimited` (`build`) |
| Connection failure, timeout | `Transport` (`build`) |

## Edge cases

- **In-memory storage and restarts**: Restarting a program that chose `token_in_memory()` within 1 minute makes `build()` fail with `RateLimited` (KIS-AUTH-26). Every issuance also sends a KakaoTalk notification ([kis](../brokers/kis.md)).
- **Same key, different settings**: When two clients created with the same key set different request intervals, both use the longer one (CORE-RATE-25). When they choose different token storage options, an issued token is saved only to the store of the client that performed the issuance.
- **Dropping `build()` partway**: The task that obtains the token continues, and is then aborted because no client uses its state (TRANSPORT-AUTH-39). If the issuance request has already gone out, the next `build()` can hit the 61-second limit.
- **A changed base URL**: A different URL is treated as a different server, and the token issuance state and the rate limiter are not shared. The name used in the token store does not include the URL, so using the same store with only the URL changed loads another server's token. Tests use separate stores as well.

## Verification

Requirements verified by code review: KIS-CLIENT-4, 8, 33. KIS-CLIENT-4 is checked by the `compile_fail` example of CORE-MODE-1, and the other two require that a method or code does not exist, which a test cannot show.

What must not compile (KIS-CLIENT-2, 3, 6, 7, 9, 10~12) is checked with `compile_fail` examples in the public documentation. Each is paired with an example that compiles, to show that the example does not fail for an unrelated reason. The rest is checked with a fake server on loopback.

That `credentials_from_env` reads the variables that match the mode is checked in two parts: the part that derives the environment from the mode, and the part that reads the variables for an environment (the test of KIS-AUTH-2). Tests that change the environment variables of the process are not written, because they need `unsafe`.

## Open questions

- Whether `build()` behaves the same way in the live environment. To be verified with a live key.
