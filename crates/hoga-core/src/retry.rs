//! 조회 요청의 재시도 정책 (`docs/spec/core-retry.md`).

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::num::NonZeroU32;
use std::time::Duration;

/// 조회 요청의 재시도 정책.
///
/// 주문, 정정, 취소에는 적용되지 않는다. 그 요청들은 어떤 경우에도 다시 보내지 않는다
/// (ADR-0007).
///
/// 재시도할 만한 오류([`Error::is_retryable`](crate::Error::is_retryable))에서만
/// 재시도한다. 재시도 사이의 간격은 `base_delay`에서 시작해 시도마다 두 배가 되고
/// `max_delay`를 넘지 않으며, 간격마다 0~50%의 무작위 값을 더한다. `base_delay`가
/// `max_delay`보다 길면 간격은 늘 `max_delay`다.
///
/// ```
/// use std::num::NonZeroU32;
/// use std::time::Duration;
///
/// use hoga_core::RetryPolicy;
///
/// // 처음 한 번을 포함해 최대 5번, 200ms에서 시작해 2초까지.
/// let policy = RetryPolicy::default()
///     .with_max_attempts(NonZeroU32::new(5).ok_or("0은 쓸 수 없다")?)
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
    /// 재시도하지 않는다.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            max_attempts: NonZeroU32::MIN,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        }
    }

    /// 처음 한 번을 포함한 최대 시도 횟수를 바꾼다.
    #[must_use]
    pub const fn with_max_attempts(mut self, max_attempts: NonZeroU32) -> Self {
        self.max_attempts = max_attempts;
        self
    }

    /// 첫 재시도 전에 기다리는 시간을 바꾼다.
    #[must_use]
    pub const fn with_base_delay(mut self, base_delay: Duration) -> Self {
        self.base_delay = base_delay;
        self
    }

    /// 재시도 사이 간격의 상한을 바꾼다. 무작위 값을 더하기 전의 상한이다.
    #[must_use]
    pub const fn with_max_delay(mut self, max_delay: Duration) -> Self {
        self.max_delay = max_delay;
        self
    }

    /// 처음 한 번을 포함한 최대 시도 횟수.
    #[must_use]
    pub const fn max_attempts(&self) -> NonZeroU32 {
        self.max_attempts
    }

    /// 첫 재시도 전에 기다리는 시간.
    #[must_use]
    pub const fn base_delay(&self) -> Duration {
        self.base_delay
    }

    /// 재시도 사이 간격의 상한.
    #[must_use]
    pub const fn max_delay(&self) -> Duration {
        self.max_delay
    }

    /// `failed_attempts`번 실패한 뒤 다음 시도까지 기다릴 시간. 무작위 값을 더하기
    /// 전이다 (CORE-RETRY-2).
    #[must_use]
    pub fn backoff(&self, failed_attempts: u32) -> Duration {
        let doublings = failed_attempts.saturating_sub(1).min(31);
        self.base_delay
            .saturating_mul(1_u32 << doublings)
            .min(self.max_delay)
    }

    /// [`backoff`](Self::backoff)에 0~50%의 무작위 값을 더한 시간 (CORE-RETRY-3).
    #[must_use]
    pub fn delay(&self, failed_attempts: u32) -> Duration {
        let backoff = self.backoff(failed_attempts);
        // 표준 라이브러리의 해시 시드를 난수로 쓴다. 암호학적 품질은 필요 없고, 여러
        // 클라이언트의 재시도가 같은 순간에 몰리지 않게 흩는 용도다.
        let random = RandomState::new().build_hasher().finish();
        let permille = u32::try_from(random % 501).unwrap_or(0);
        backoff.saturating_add(backoff.saturating_mul(permille) / 1000)
    }
}

impl Default for RetryPolicy {
    /// 최대 3번(재시도 2번), 500ms에서 4초까지 (CORE-RETRY-1).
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
