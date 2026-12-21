//! The retry policy for queries (`docs/spec/core-retry.md`).

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::num::NonZeroU32;
use std::time::Duration;

/// The retry policy for queries.
///
/// It does not apply to order, amend and cancel requests. Those are never resent under any
/// circumstances (ADR-0007).
///
/// A query is retried only on a retryable error
/// ([`Error::is_retryable`](crate::Error::is_retryable)). The delay between attempts starts
/// at `base_delay`, doubles with each attempt and never exceeds `max_delay`; a random 0–50%
/// is then added to each delay. If `base_delay` is longer than `max_delay`, the delay is
/// always `max_delay`.
///
/// ```
/// use std::num::NonZeroU32;
/// use std::time::Duration;
///
/// use hoga_core::RetryPolicy;
///
/// // At most 5 attempts including the first, starting at 200 ms and capped at 2 seconds.
/// let policy = RetryPolicy::default()
///     .with_max_attempts(NonZeroU32::new(5).ok_or("zero is not allowed")?)
///     .with_base_delay(Duration::from_millis(200))
///     .with_max_delay(Duration::from_secs(2));
/// assert_eq!(policy.max_attempts().get(), 5);
/// assert_eq!(policy.backoff(2), Duration::from_millis(400));
/// assert_eq!(RetryPolicy::none().max_attempts().get(), 1);
/// # Ok::<(), &str>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RetryPolicy {
    max_attempts: NonZeroU32,
    base_delay: Duration,
    max_delay: Duration,
}

impl RetryPolicy {
    /// Returns a policy that never retries.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            max_attempts: NonZeroU32::MIN,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        }
    }

    /// Sets the maximum number of attempts, including the first.
    #[must_use]
    pub const fn with_max_attempts(mut self, max_attempts: NonZeroU32) -> Self {
        self.max_attempts = max_attempts;
        self
    }

    /// Sets the time to wait before the first retry.
    #[must_use]
    pub const fn with_base_delay(mut self, base_delay: Duration) -> Self {
        self.base_delay = base_delay;
        self
    }

    /// Sets the upper bound on the delay between attempts. The bound applies before the
    /// random part is added.
    #[must_use]
    pub const fn with_max_delay(mut self, max_delay: Duration) -> Self {
        self.max_delay = max_delay;
        self
    }

    /// Returns the maximum number of attempts, including the first.
    #[must_use]
    pub const fn max_attempts(&self) -> NonZeroU32 {
        self.max_attempts
    }

    /// Returns the time to wait before the first retry.
    #[must_use]
    pub const fn base_delay(&self) -> Duration {
        self.base_delay
    }

    /// Returns the upper bound on the delay between attempts.
    #[must_use]
    pub const fn max_delay(&self) -> Duration {
        self.max_delay
    }

    /// Returns the time to wait before the next attempt after `failed_attempts` failures,
    /// before the random part is added (CORE-RETRY-2).
    #[must_use]
    pub fn backoff(&self, failed_attempts: u32) -> Duration {
        let doublings = failed_attempts.saturating_sub(1).min(31);
        self.base_delay
            .saturating_mul(1_u32 << doublings)
            .min(self.max_delay)
    }

    /// Returns [`backoff`](Self::backoff) plus a random 0–50% of it (CORE-RETRY-3).
    #[must_use]
    pub fn delay(&self, failed_attempts: u32) -> Duration {
        let backoff = self.backoff(failed_attempts);
        // The standard library's hash seed serves as the random number. Cryptographic quality
        // is not needed: the point is to spread out retries from many clients so that they do
        // not all land at the same moment.
        let random = RandomState::new().build_hasher().finish();
        let permille = u32::try_from(random % 501).unwrap_or(0);
        backoff.saturating_add(backoff.saturating_mul(permille) / 1000)
    }
}

impl Default for RetryPolicy {
    /// At most 3 attempts (2 retries), from 500 ms up to 4 seconds (CORE-RETRY-1).
    fn default() -> Self {
        Self {
            max_attempts: NonZeroU32::MIN.saturating_add(2),
            base_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(4),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_retry_1_default_policy_is_three_attempts_from_500ms_to_4s() {
        let policy = RetryPolicy::default();

        assert_eq!(policy.max_attempts().get(), 3);
        assert_eq!(policy.base_delay(), Duration::from_millis(500));
        assert_eq!(policy.max_delay(), Duration::from_secs(4));
        assert_eq!(RetryPolicy::none().max_attempts().get(), 1);
    }

    #[test]
    fn core_retry_2_backoff_doubles_up_to_the_maximum() {
        let policy = RetryPolicy::default().with_max_attempts(NonZeroU32::new(10).unwrap());

        let backoffs: Vec<_> = (1..=6).map(|n| policy.backoff(n).as_millis()).collect();

        assert_eq!(backoffs, [500, 1000, 2000, 4000, 4000, 4000]);
        assert_eq!(policy.backoff(u32::MAX), Duration::from_secs(4));
    }

    #[test]
    fn core_retry_2_a_base_longer_than_the_maximum_is_capped() {
        let policy = RetryPolicy::default()
            .with_base_delay(Duration::from_secs(10))
            .with_max_delay(Duration::from_secs(1));

        assert_eq!(policy.backoff(1), Duration::from_secs(1));
        assert_eq!(policy.backoff(5), Duration::from_secs(1));
    }

    #[test]
    fn core_retry_3_jitter_adds_between_0_and_50_percent() {
        let policy = RetryPolicy::default();

        for _ in 0..200 {
            let delay = policy.delay(1);
            assert!(delay >= Duration::from_millis(500), "{delay:?}");
            assert!(delay <= Duration::from_millis(750), "{delay:?}");
        }
    }
}
