//! 호출 제한기 (ADR-0009, `docs/spec/core-rate-limiter.md`).
//!
//! 요청을 고르게 띄워 보낸다. 한도만큼 몰아서 보낸 뒤 쉬는 방식이 아니다. 기다리는
//! 요청은 줄을 서고, 줄의 맨 앞만 다음 차례의 시각까지 잠든다. 백그라운드 작업은 없다.

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;

use crate::error::{Error, ErrorKind, Result};
use crate::shared::{Registered, SharedKey, SharedRegistry};

/// 간격의 상한. 이보다 긴 간격은 호출 제한이라기보다 설정 실수로 본다.
const MAX_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// 요청 사이에 두는 최소 간격. 0보다 길고 1시간 이하다.
///
/// ```
/// use std::num::NonZeroU32;
/// use std::time::Duration;
///
/// use hoga_core::RateLimit;
///
/// let limit = RateLimit::per_second(NonZeroU32::MIN.saturating_add(19));
/// assert_eq!(limit.interval(), Duration::from_millis(50));
/// assert!(RateLimit::every(Duration::ZERO).is_err());
/// assert!(RateLimit::every(Duration::MAX).is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RateLimit {
    interval: Duration,
}

impl RateLimit {
    /// 요청 사이에 `interval`을 둔다.
    ///
    /// # Errors
    ///
    /// 간격이 0이거나 1시간보다 길면 [`ErrorKind::Configuration`] (CORE-RATE-6).
    pub fn every(interval: Duration) -> Result<Self> {
        if interval.is_zero() || interval > MAX_INTERVAL {
            return Err(Error::new(
                ErrorKind::Configuration,
                "호출 간격은 0보다 길고 1시간 이하여야 합니다",
            ));
        }
        Ok(Self { interval })
    }

    /// 1초에 `count`건이 나가도록 간격을 둔다.
    #[must_use]
    pub fn per_second(count: NonZeroU32) -> Self {
        let interval = Duration::from_secs(1) / count.get();
        Self {
            // 초당 10억 건을 넘으면 나눈 값이 0이 된다. 간격은 0이 될 수 없다.
            interval: interval.max(Duration::from_nanos(1)),
        }
    }

    /// 요청 사이의 간격.
    #[must_use]
    pub fn interval(&self) -> Duration {
        self.interval
    }
}

/// 기다리는 요청 사이의 순서.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Priority {
    /// 조회.
    Normal,
    /// 주문, 정정, 취소. 기다리는 [`Normal`](Self::Normal)보다 먼저 나간다.
    Urgent,
}

impl Priority {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Urgent => "urgent",
        }
    }
}

/// 바로 차례를 받을 수 없을 때의 동작.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum WhenLimited {
    /// 차례가 올 때까지 기다린다.
    #[default]
    Wait,
    /// 기다리지 않고 [`ErrorKind::RateLimited`] 오류를 돌려준다.
    Reject,
}

/// 요청을 고르게 띄워 보내는 제한기.
///
/// 복제본은 원본과 상태를 공유한다. [`shared`](Self::shared)로 만들면 같은 이름으로 만든
/// 다른 제한기와도 상태를 공유하므로, 같은 키로 클라이언트를 여러 개 만들어도 합쳐서
/// 한도를 넘지 않는다.
///
/// ```
/// use std::time::Duration;
///
/// use hoga_core::{Priority, RateLimit, RateLimiter};
///
/// # tokio::runtime::Builder::new_current_thread().enable_time().build()?.block_on(async {
/// let limiter = RateLimiter::isolated(RateLimit::every(Duration::from_millis(20))?);
///
/// let first = limiter.acquire(Priority::Normal).await?;
/// let second = limiter.acquire(Priority::Normal).await?;
///
/// assert!(first.is_zero());
/// assert!(second >= Duration::from_millis(15));
/// # Ok::<(), hoga_core::Error>(())
/// # })?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct RateLimiter {
    spacing: Spacing,
    mode: WhenLimited,
}

/// 제한하는지와, 제한한다면 그 상태.
#[derive(Debug, Clone)]
enum Spacing {
    Unlimited,
    Spaced(Arc<Registered<Shared>>),
}

impl RateLimiter {
    /// 같은 이름으로 만든 제한기와 상태를 공유하는 제한기 (CORE-RATE-20).
    ///
    /// 그 이름의 제한기가 이미 있고 간격이 다르면 둘 중 긴 간격을 함께 쓴다
    /// (CORE-RATE-25).
    #[must_use]
    pub fn shared(key: SharedKey, limit: RateLimit) -> Self {
        let shared = REGISTRY.get_or_insert_with(&key, || Shared::new(limit));
        // 방금 만든 상태라면 간격이 같으므로 아무 일도 하지 않는다.
        shared.join(limit);
        Self {
            spacing: Spacing::Spaced(shared),
            mode: WhenLimited::Wait,
        }
    }

    /// 누구와도 상태를 공유하지 않는 제한기. 테스트에 쓴다 (CORE-RATE-26).
    #[must_use]
    pub fn isolated(limit: RateLimit) -> Self {
        Self {
            spacing: Spacing::Spaced(Registered::unregistered(Shared::new(limit))),
            mode: WhenLimited::Wait,
        }
    }

    /// 제한하지 않는 제한기. 테스트에 쓴다 (CORE-RATE-7).
    #[must_use]
    pub fn unlimited() -> Self {
        Self {
            spacing: Spacing::Unlimited,
            mode: WhenLimited::Wait,
        }
    }

    /// 바로 차례를 받을 수 없을 때의 동작을 정한다.
    ///
    /// 이 핸들과 그 복제본에만 적용된다. 상태를 공유하는 다른 핸들은 바뀌지 않는다.
    #[must_use]
    pub fn when_limited(mut self, mode: WhenLimited) -> Self {
        self.mode = mode;
        self
    }

    /// 지금 쓰는 간격. 제한하지 않는 제한기면 `None`이다.
    #[must_use]
    pub fn limit(&self) -> Option<RateLimit> {
        match &self.spacing {
            Spacing::Unlimited => None,
            Spacing::Spaced(shared) => Some(RateLimit {
                interval: lock(&shared.state).interval,
            }),
        }
    }

    /// 차례를 기다리고, 기다린 시간을 돌려준다.
    ///
    /// 이 future를 중간에 버리면 줄에서 빠지며 차례를 쓰지 않는다 (CORE-RATE-12).
    ///
    /// # Errors
    ///
    /// [`WhenLimited::Reject`]로 설정했고 바로 차례를 받을 수 없으면
    /// [`ErrorKind::RateLimited`] (CORE-RATE-13).
    pub async fn acquire(&self, priority: Priority) -> Result<Duration> {
        let shared = match &self.spacing {
            Spacing::Unlimited => return Ok(Duration::ZERO),
            Spacing::Spaced(shared) => shared,
        };
        let started = Instant::now();
        let ticket = {
            let mut state = lock(&shared.state);
            if state.is_idle() && started >= state.next {
                state.next = later(started, state.interval);
                return Ok(Duration::ZERO);
            }
            match self.mode {
                WhenLimited::Wait => {}
                WhenLimited::Reject => {
                    return Err(Error::new(
                        ErrorKind::RateLimited,
                        format!(
                            "호출 제한에 도달했습니다 (간격 {}ms). 요청을 보내지 않았습니다",
                            state.interval.as_millis()
                        ),
                    ));
                }
            }
            let wake = Arc::new(Notify::new());
            let id = state.enqueue(priority, Arc::clone(&wake));
            Ticket {
                shared,
                id,
                priority,
                wake,
                granted: false,
            }
        };
        ticket.wait().await;
        let waited = started.elapsed();
        tracing::debug!(
            waited_ms = u64::try_from(waited.as_millis()).unwrap_or(u64::MAX),
            priority = priority.as_str(),
            "호출 제한기에서 차례를 기다렸습니다"
        );
        Ok(waited)
    }
}

/// 이름과 제한기의 상태를 잇는 등록부.
static REGISTRY: LazyLock<SharedRegistry<Shared>> = LazyLock::new(SharedRegistry::new);

/// `at`에서 `interval` 뒤. 간격은 1시간 이하라 넘치지 않지만, 넘쳐도 패닉하지 않는다.
fn later(at: Instant, interval: Duration) -> Instant {
    at.checked_add(interval).unwrap_or(at)
}

/// 잠금을 얻는다. 잠근 채 패닉한 스레드가 있었어도 상태는 매 갱신이 한 번에 끝나므로
/// 그대로 쓸 수 있다.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug)]
struct Shared {
    state: Mutex<State>,
}

impl Shared {
    fn new(limit: RateLimit) -> Self {
        Self {
            state: Mutex::new(State {
                interval: limit.interval,
                next: Instant::now(),
                urgent: VecDeque::new(),
                normal: VecDeque::new(),
                next_id: 0,
            }),
        }
    }

    /// 다른 클라이언트가 같은 이름으로 들어올 때 간격을 맞춘다 (CORE-RATE-25).
    fn join(&self, limit: RateLimit) {
        let mut state = lock(&self.state);
        if state.interval == limit.interval {
            return;
        }
        let longer = state.interval.max(limit.interval);
        tracing::warn!(
            current_ms = u64::try_from(state.interval.as_millis()).unwrap_or(u64::MAX),
            requested_ms = u64::try_from(limit.interval.as_millis()).unwrap_or(u64::MAX),
            used_ms = u64::try_from(longer.as_millis()).unwrap_or(u64::MAX),
            "같은 키의 제한기에 다른 호출 간격이 주어져 긴 쪽을 씁니다"
        );
        state.interval = longer;
    }
}

#[derive(Debug)]
struct State {
    interval: Duration,
    /// 다음 차례를 줄 수 있는 가장 이른 시각.
    next: Instant,
    urgent: VecDeque<Waiter>,
    normal: VecDeque<Waiter>,
    next_id: u64,
}

#[derive(Debug)]
struct Waiter {
    id: u64,
    wake: Arc<Notify>,
}

impl State {
    fn is_idle(&self) -> bool {
        self.urgent.is_empty() && self.normal.is_empty()
    }

    fn enqueue(&mut self, priority: Priority, wake: Arc<Notify>) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.queue(priority).push_back(Waiter { id, wake });
        id
    }

    fn queue(&mut self, priority: Priority) -> &mut VecDeque<Waiter> {
        match priority {
            Priority::Urgent => &mut self.urgent,
            Priority::Normal => &mut self.normal,
        }
    }

    /// 다음 차례를 받을 요청 (CORE-RATE-10, CORE-RATE-11).
    fn head(&self) -> Option<&Waiter> {
        self.urgent.front().or_else(|| self.normal.front())
    }

    /// 맨 앞의 요청에게 차례를 준다. 줄에서 빼고 다음 맨 앞을 깨운다.
    fn grant_head(&mut self, priority: Priority, now: Instant) {
        self.next = later(now, self.interval);
        self.queue(priority).pop_front();
        self.wake_head();
    }

    /// 버려진 요청을 줄에서 뺀다. 그 때문에 맨 앞이 바뀌었으면 새 맨 앞을 깨운다.
    ///
    /// 번호는 줄마다 늘어나는 순서로 들어가므로 이분 탐색으로 찾는다.
    fn cancel(&mut self, priority: Priority, id: u64) {
        let was_head = self.head().is_some_and(|head| head.id == id);
        let queue = self.queue(priority);
        let index = queue
            .binary_search_by_key(&id, |waiter| waiter.id)
            .ok()
            // 번호가 한 바퀴 돌아 순서가 깨진 경우에만 여기에 온다.
            .or_else(|| queue.iter().position(|waiter| waiter.id == id));
        if let Some(index) = index {
            queue.remove(index);
        }
        if was_head {
            self.wake_head();
        }
    }

    fn wake_head(&self) {
        if let Some(head) = self.head() {
            head.wake.notify_one();
        }
    }
}

/// 줄에 선 요청 하나. 해제되면 줄에서 빠진다.
struct Ticket<'a> {
    shared: &'a Shared,
    id: u64,
    priority: Priority,
    wake: Arc<Notify>,
    granted: bool,
}

enum Step {
    Granted,
    SleepUntil(Instant),
    Park,
}

impl Ticket<'_> {
    async fn wait(mut self) {
        loop {
            let step = {
                let mut state = lock(&self.shared.state);
                if state.head().is_some_and(|head| head.id == self.id) {
                    let now = Instant::now();
                    if now >= state.next {
                        state.grant_head(self.priority, now);
                        Step::Granted
                    } else {
                        Step::SleepUntil(state.next)
                    }
                } else {
                    Step::Park
                }
            };
            match step {
                Step::Granted => {
                    self.granted = true;
                    return;
                }
                // 잠든 사이 더 급한 요청이 앞에 서면 깨어나 다시 판단한다.
                Step::SleepUntil(deadline) => {
                    let _ = tokio::time::timeout_at(deadline, self.wake.notified()).await;
                }
                Step::Park => self.wake.notified().await,
            }
        }
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        if self.granted {
            return;
        }
        lock(&self.shared.state).cancel(self.priority, self.id);
    }
}

#[cfg(test)]
mod tests;
