//! The rate limiter (ADR-0009, `docs/spec/core-rate-limiter.md`).
//!
//! Requests are spaced evenly. The limiter does not send a burst up to the limit and then
//! pause. Waiting requests form a queue, and only the head of the queue sleeps until the time
//! of the next turn. There is no background task.

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;

use crate::error::{Error, ErrorKind, Result};
use crate::shared::{Registered, SharedKey, SharedRegistry};

/// The upper bound on the interval. A longer interval is treated as a configuration mistake,
/// not a rate limit.
const MAX_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// The minimum interval between requests. It is longer than zero and at most 1 hour.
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
    /// Creates a limit that leaves `interval` between requests.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Configuration`] if the interval is zero or longer than 1 hour
    /// (CORE-RATE-6).
    pub fn every(interval: Duration) -> Result<Self> {
        if interval.is_zero() || interval > MAX_INTERVAL {
            return Err(Error::new(
                ErrorKind::Configuration,
                "rate limit interval must be longer than zero and at most 1 hour",
            ));
        }
        Ok(Self { interval })
    }

    /// Creates a limit whose interval lets `count` requests go out per second.
    #[must_use]
    pub fn per_second(count: NonZeroU32) -> Self {
        let interval = Duration::from_secs(1) / count.get();
        Self {
            // Above one billion per second the division yields zero. The interval must not be
            // zero.
            interval: interval.max(Duration::from_nanos(1)),
        }
    }

    /// Returns the interval between requests.
    #[must_use]
    pub fn interval(&self) -> Duration {
        self.interval
    }
}

/// The order among waiting requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Priority {
    /// Queries.
    Normal,
    /// Order, amend and cancel requests. They go out before any waiting
    /// [`Normal`](Self::Normal) request.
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

/// What to do when a turn is not available immediately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum WhenLimited {
    /// Wait until the turn comes.
    #[default]
    Wait,
    /// Do not wait; return an [`ErrorKind::RateLimited`] error.
    Reject,
}

/// A rate limiter that spaces requests evenly.
///
/// A clone shares its state with the original. A limiter created with
/// [`shared`](Self::shared) also shares its state with every other limiter created under the
/// same name, so several clients created with the same key stay within the limit together.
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

/// Whether the limiter limits at all and, if it does, its state.
#[derive(Debug, Clone)]
enum Spacing {
    Unlimited,
    Spaced(Arc<Registered<Shared>>),
}

impl RateLimiter {
    /// Creates a limiter that shares its state with the limiters created under the same name
    /// (CORE-RATE-20).
    ///
    /// If a limiter with that name already exists and its interval differs, both use the
    /// longer of the two intervals (CORE-RATE-25).
    #[must_use]
    pub fn shared(key: SharedKey, limit: RateLimit) -> Self {
        let shared = REGISTRY.get_or_insert_with(&key, || Shared::new(limit));
        // If the state was just created the intervals are equal, so this does nothing.
        shared.join(limit);
        Self {
            spacing: Spacing::Spaced(shared),
            mode: WhenLimited::Wait,
        }
    }

    /// Creates a limiter that shares its state with no one. Intended for tests
    /// (CORE-RATE-26).
    #[must_use]
    pub fn isolated(limit: RateLimit) -> Self {
        Self {
            spacing: Spacing::Spaced(Registered::unregistered(Shared::new(limit))),
            mode: WhenLimited::Wait,
        }
    }

    /// Creates a limiter that does not limit. Intended for tests (CORE-RATE-7).
    #[must_use]
    pub fn unlimited() -> Self {
        Self {
            spacing: Spacing::Unlimited,
            mode: WhenLimited::Wait,
        }
    }

    /// Sets what to do when a turn is not available immediately.
    ///
    /// This applies only to this handle and its clones. Other handles that share the state
    /// are not affected.
    #[must_use]
    pub fn when_limited(mut self, mode: WhenLimited) -> Self {
        self.mode = mode;
        self
    }

    /// Returns the interval currently in use, or `None` if the limiter does not limit.
    #[must_use]
    pub fn limit(&self) -> Option<RateLimit> {
        match &self.spacing {
            Spacing::Unlimited => None,
            Spacing::Spaced(shared) => Some(RateLimit {
                interval: lock(&shared.state).interval,
            }),
        }
    }

    /// Waits for a turn and returns how long the wait was.
    ///
    /// If this future is dropped before it completes, the request leaves the queue and does
    /// not use up a turn (CORE-RATE-12).
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::RateLimited`] if the limiter is set to [`WhenLimited::Reject`]
    /// and a turn is not available immediately (CORE-RATE-13).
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
                            "rate limit reached (interval {} ms); the request was not sent",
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
            "waited for a turn in the rate limiter"
        );
        Ok(waited)
    }
}

/// The registry that maps names to limiter state.
static REGISTRY: LazyLock<SharedRegistry<Shared>> = LazyLock::new(SharedRegistry::new);

/// The instant `interval` after `at`. The interval is at most 1 hour, so this does not
/// overflow, and if it did it would not panic.
fn later(at: Instant, interval: Duration) -> Instant {
    at.checked_add(interval).unwrap_or(at)
}

/// Acquires the lock. Every update to the state completes in one step, so the state is still
/// usable even if a thread panicked while holding the lock.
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

    /// Reconciles the interval when another client joins under the same name (CORE-RATE-25).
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
            "limiters for the same key were given different intervals; using the longer one"
        );
        state.interval = longer;
    }
}

#[derive(Debug)]
struct State {
    interval: Duration,
    /// The earliest time at which the next turn can be granted.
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

    /// The request that gets the next turn (CORE-RATE-10, CORE-RATE-11).
    fn head(&self) -> Option<&Waiter> {
        self.urgent.front().or_else(|| self.normal.front())
    }

    /// Grants the turn to the request at the head: removes it from the queue and wakes the
    /// new head.
    fn grant_head(&mut self, priority: Priority, now: Instant) {
        self.next = later(now, self.interval);
        self.queue(priority).pop_front();
        self.wake_head();
    }

    /// Removes a dropped request from the queue. If that changed the head, wakes the new
    /// head.
    ///
    /// Ids enter each queue in increasing order, so the request is found by binary search.
    fn cancel(&mut self, priority: Priority, id: u64) {
        let was_head = self.head().is_some_and(|head| head.id == id);
        let queue = self.queue(priority);
        let index = queue
            .binary_search_by_key(&id, |waiter| waiter.id)
            .ok()
            // Reached only when the ids have wrapped around and the order is broken.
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

/// One request waiting in the queue. When dropped, it leaves the queue.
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
                // If a more urgent request moves ahead during the sleep, wake up and decide
                // again.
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
