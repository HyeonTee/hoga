# Retry policy for queries

- Status: Implemented
- Related ADRs: ADR-0007, ADR-0010

## Scope

Covers `RetryPolicy`, which sets how many times and at what intervals a query is resent. Which errors are retried is decided by `Error::is_retryable` (CORE-ERROR-2), and the resending itself is covered by each broker's HTTP spec (for example [kis-http](kis-http.md)). Order, amend and cancel requests are never resent, whatever this policy says (ADR-0007).

These requirements were moved here from KIS-HTTP-51 and 52.

## Public API

```rust
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct RetryPolicy { /* private */ }

impl RetryPolicy {
    pub const fn none() -> Self;
    pub const fn with_max_attempts(self, max_attempts: NonZeroU32) -> Self;
    pub const fn with_base_delay(self, base_delay: Duration) -> Self;
    pub const fn with_max_delay(self, max_delay: Duration) -> Self;
    pub const fn max_attempts(&self) -> NonZeroU32;
    pub const fn base_delay(&self) -> Duration;
    pub const fn max_delay(&self) -> Duration;
    /// The delay before the random amount is added.
    pub fn backoff(&self, failed_attempts: u32) -> Duration;
    /// The delay with the random amount added.
    pub fn delay(&self, failed_attempts: u32) -> Duration;
}

impl Default for RetryPolicy { /* CORE-RETRY-1 */ }
```

## Requirements

- **CORE-RETRY-1**: The default policy makes at most 3 attempts, counting the first, with delays from 500ms up to 4 seconds. `none()` sends once only.
- **CORE-RETRY-2**: The delay after `n` failures (`backoff(n)`) is `base_delay × 2^(n-1)` and never exceeds `max_delay`. When `base_delay` is longer than `max_delay`, the delay is always `max_delay`. The calculation does not overflow.
- **CORE-RETRY-3**: `delay(n)` is `backoff(n)` plus a random amount of 0–50%. This keeps the retries of several clients from landing at the same instant; cryptographic quality is not needed.

## Open questions

- The defaults were chosen without evidence. They will be adjusted after measuring how often rate-limit rejections occur during market hours.
