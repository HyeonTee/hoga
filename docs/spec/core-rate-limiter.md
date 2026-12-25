# Rate limiter

- Status: Draft
- Related ADRs: ADR-0002, ADR-0007, ADR-0009
- Broker facts: "Rate limits" in [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | CORE-RATE-1~8, 10~13, 20~27, 30~32 |
| Not implemented | Exposing waits as metrics (ADR-0009). How metrics are exported has not been decided. For now waits are visible only through `tracing` and the return value of `acquire` |

## Scope

Covers:

- How the interval between requests is kept
- The order in which waiting requests go out
- Sharing between clients that use the same key

Does not cover:

- The default interval per broker and environment. The broker specs and `docs/brokers/` define it.
- The warning when an interval shorter than the default is chosen. The builder of the broker crate, which knows the default, issues it.
- Retrying after the broker rejects a request for exceeding its rate limit. The layer that sends requests handles it ([kis-http](kis-http.md)).
- Coordination between processes (ADR-0009).
- Subscription limits of realtime connections.

## Public API

Lives in `hoga-core`.

```rust
/// The minimum interval between requests.
pub struct RateLimit { /* an interval longer than 0 and at most 1 hour */ }

impl RateLimit {
    pub fn every(interval: Duration) -> Result<Self>;
    pub fn per_second(count: NonZeroU32) -> Self;
    pub fn interval(&self) -> Duration;
}

/// The order among waiting requests.
#[non_exhaustive]
pub enum Priority { Normal, Urgent }

/// What to do when a request cannot go out immediately.
#[non_exhaustive]
pub enum WhenLimited { Wait, Reject }

// hoga_core::broker. Used when implementing a broker crate.
/// The name of one limiter: broker, environment, fingerprint of the app key, base URL.
pub struct SharedKey { /* broker, environment, fingerprint of the app key, base URL */ }

impl SharedKey {
    pub fn new(token_key: &TokenKey, base_url: &str) -> Self;
}

#[derive(Clone)]
pub struct RateLimiter { /* ... */ }

impl RateLimiter {
    /// Shares state with limiters created under the same name.
    pub fn shared(key: SharedKey, limit: RateLimit) -> Self;
    /// Shares state with no one. For tests.
    pub fn isolated(limit: RateLimit) -> Self;
    /// Does not limit. For tests.
    pub fn unlimited() -> Self;
    pub fn when_limited(self, mode: WhenLimited) -> Self;
    pub fn limit(&self) -> Option<RateLimit>;
    /// Waits for a turn. Returns the time spent waiting.
    pub async fn acquire(&self, priority: Priority) -> Result<Duration>;
}
```

`SharedKey` and the registry (`SharedRegistry<T>`) do not belong to the limiter alone. Other state that clients using the same key must share (the token issuance state, [kis-auth](kis-auth.md)) is shared under the same name and in the same way (ADR-0009). Both are used only when implementing a broker crate, so they live in the `hoga_core::broker` module and the broker crates do not re-export them.

```rust
// hoga_core::broker
pub struct SharedRegistry<T> { /* weak references from name to state */ }

impl<T> SharedRegistry<T> {
    pub fn new() -> Self;
    /// Returns the live state if there is one; otherwise creates, registers and returns a new one.
    /// Can be called only on a registry held in a process-wide `static`.
    pub fn get_or_insert_with(&'static self, key: &SharedKey, make: impl FnOnce() -> T) -> Arc<Registered<T>>;
    pub fn contains(&self, key: &SharedKey) -> bool;
}

/// State held in a registry. Derefs to the inner value. Removes its own entry when dropped.
pub struct Registered<T> { /* ... */ }

impl<T> Registered<T> {
    /// State that is in no registry.
    pub fn unregistered(value: T) -> Arc<Self>;
}
```

The entry is removed automatically when the state is dropped, so whoever creates the state does not call a separate cleanup function.

`Priority::Urgent` is used for order, amend and cancel requests. The broker crate maps the kind of request to a priority.

## Requirements

A "turn" means an `acquire` that completes successfully.

### Interval

- **CORE-RATE-1**: The first `acquire` on an idle limiter gets a turn without waiting.
- **CORE-RATE-2**: The times of two consecutive turns on one limiter are at least the interval apart, regardless of priority.
- **CORE-RATE-3**: Unused time does not accumulate. Even after a long idle period, turns go out one at a time, the interval apart.
- **CORE-RATE-4**: `acquire` returns the time spent waiting. It is 0 when there was no wait.
- **CORE-RATE-5**: When `acquire` waited, it records the time waited and the priority as a `tracing` `debug` event.
- **CORE-RATE-6**: `RateLimit::every` returns a `Configuration` error when the interval is 0 or longer than 1 hour. This keeps the calculation of the next turn's time from overflowing. A calculation that would overflow anyway does not panic; it saturates to the far future.
- **CORE-RATE-7**: `acquire` on `RateLimiter::unlimited()` always gets a turn without waiting.
- **CORE-RATE-8**: The limiter knows nothing about what happens after a turn is given. However long the request takes, and whether or not it fails, the time of the next turn does not change.

### Order

- **CORE-RATE-10**: Among waiting requests, `Urgent` gets a turn before `Normal`. An `Urgent` that arrives later still goes ahead of a `Normal` that was already waiting.
- **CORE-RATE-11**: Within the same priority, the caller that called `acquire` first gets a turn first.
- **CORE-RATE-12**: When the future of a waiting `acquire` is dropped, that request leaves the queue. It does not use a turn, and the requests waiting behind it get their turns at the same times as if it had never existed.
- **CORE-RATE-13**: `acquire` on a limiter set to `WhenLimited::Reject` returns a `RateLimited` error without waiting when it cannot get a turn immediately. It does not join the queue and does not delay any other request's turn. This setting is per handle and does not affect other handles that share the state.

### Sharing

- **CORE-RATE-20**: Calling `shared` with the same `SharedKey` returns a limiter that uses the same state. A turn taken by one delays the other's next turn by the interval.
- **CORE-RATE-21**: Two `SharedKey`s are different names if any of the broker, the environment, the fingerprint of the app key or the base URL differs. Limiters with different names do not affect each other.
- **CORE-RATE-22**: A cloned limiter shares state with the original.
- **CORE-RATE-23**: When the limiter for a name and all of its clones are dropped, the state is dropped too. A limiter created under the same name afterwards starts from a new, idle state.
- **CORE-RATE-24**: The registry does not keep entries for dropped state. Repeatedly creating and dropping different names does not make the registry grow.
- **CORE-RATE-25**: When `shared` is called for an existing name with a different interval, the shared state uses the longer of the two. The fact that the intervals differed is recorded as a `tracing` warning. The interval never gets shorter while the state is alive.
- **CORE-RATE-26**: Limiters created with `isolated` and `unlimited` are not entered in the registry and do not share state with a `shared` limiter of the same name.
- **CORE-RATE-27**: The `Debug` output of `SharedKey` does not contain the app key.

### Concurrency

- **CORE-RATE-30**: `RateLimiter` is `Send` and `Sync`, and the future of `acquire` is `Send`.
- **CORE-RATE-31**: CORE-RATE-2 holds when several tasks call `acquire` concurrently.
- **CORE-RATE-32**: The limiter spawns no background task. When no request is waiting it does nothing.

## Errors

| Situation | Kind |
|---|---|
| An interval of 0 or longer than 1 hour passed to `RateLimit::every` | `Configuration` |
| A turn is not available immediately under the `Reject` setting | `RateLimited` |

`acquire` under the `Wait` setting returns no error. Errors from `acquire` do not carry the "order definitely not placed" mark. The layer that sends requests attaches it (TRANSPORT-HTTP-44).

## Edge cases

- **Starvation of queries**: If an `Urgent` request arrives every interval without end, `Normal` requests never get a turn (a consequence of ADR-0009). The time waited is visible through CORE-RATE-4 and CORE-RATE-5.
- **Clock**: The interval is measured with tokio's monotonic clock. Changes to the system time have no effect. The time feature of the tokio runtime must be enabled (ADR-0012); on a runtime without it, tokio panics in an `acquire` that has to wait.
- **Different runtimes**: When several runtimes in one process use a limiter with the same name, there is still one state.
- **Queue length**: The number of waiting requests is unbounded. Each request waits for the number of requests ahead of it multiplied by the interval.
- **Leaving the queue**: A waiting request that is dropped removes its own slot. Queue numbers only increase, so the slot is found by binary search, and the next request is woken only if the dropped one was at the front of the queue.
- **A stalled request at the front**: A turn goes out only when the request at the front of the queue wakes up and takes it. If the task waiting on the front request does not run for a long time (for example on a busy runtime), the requests behind it are delayed by as much. A dropped request leaves at once, so this delay occurs only when execution is backed up.
- **Two clients with different intervals**: The longer one applies, per CORE-RATE-25. The client that asked for the shorter interval runs slower than it chose. This is a choice to err on the safe side.
- **Processing delay at the broker**: The limiter keeps only the interval between send times. If the broker processes a request late and counts it together with a later one, a rejection is possible ([kis](../brokers/kis.md)). Retrying in that case is done by the layer that sends requests.

## Verification

Requirements about time are tested with tokio's paused clock (`start_paused`). Nothing actually waits, so times can be compared exactly. Tests that use the registry use a different name in each test so that they do not affect each other.

## Open questions

- Whether "a 1-second interval between send times" is enough when processing delays are large during market hours. Outside market hours all 30 requests succeeded, but this was not measured during market hours. If it is not enough, a setting that limits the number of requests in flight will be added.
- Whether the limiter should lengthen its own interval when the broker rejects a request for exceeding the rate limit. For now this is left entirely to the retry delay of queries.
- How to express a broker that sets different limits per feature (an open question of ADR-0009).
