//! Tests for the rate limiter. `core_rate_N` in a name points at `CORE-RATE-N` in the spec.
//!
//! Time is measured with tokio's paused clock. Nothing actually waits, and times can be
//! compared exactly.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::Instant;

use super::*;
use crate::secret::Secret;
use crate::test_log::capture_log;
use crate::token::TokenKey;

const INTERVAL: Duration = Duration::from_millis(100);

type Turns = Arc<Mutex<Vec<(&'static str, Duration)>>>;

fn limit() -> RateLimit {
    RateLimit::every(INTERVAL).unwrap()
}

fn isolated() -> RateLimiter {
    RateLimiter::isolated(limit())
}

/// Creates a different name for each test. The registry is process-wide, so tests with the
/// same name would affect each other.
fn key(label: &str) -> SharedKey {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = NEXT.fetch_add(1, Ordering::SeqCst);
    let token_key =
        TokenKey::new("kis", "paper", &Secret::new(format!("{label}-{unique}"))).unwrap();
    SharedKey::new(&token_key, "https://example.invalid")
}

fn registered(key: &SharedKey) -> bool {
    REGISTRY.contains(key)
}

fn is_idle(limiter: &RateLimiter) -> bool {
    match &limiter.spacing {
        Spacing::Spaced(shared) => lock(&shared.state).is_idle(),
        Spacing::Unlimited => true,
    }
}

/// Runs the other tasks until they can make no more progress. The clock does not advance.
async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

/// Waits for a task to finish. If it does not finish, this fails instead of hanging, because
/// a bug where a queued request is never woken shows up as waiting forever.
async fn finish(task: tokio::task::JoinHandle<()>) {
    tokio::time::timeout(INTERVAL * 1000, task)
        .await
        .expect("the task is still waiting and never got a turn")
        .unwrap();
}

/// Spawns a task that calls `acquire`. When it gets a turn, it records `label` and the time
/// in `turns`.
fn spawn_acquire(
    limiter: &RateLimiter,
    priority: Priority,
    label: &'static str,
    turns: &Turns,
    origin: Instant,
) -> tokio::task::JoinHandle<()> {
    let limiter = limiter.clone();
    let turns = Arc::clone(turns);
    tokio::spawn(async move {
        limiter.acquire(priority).await.unwrap();
        turns.lock().unwrap().push((label, origin.elapsed()));
    })
}

// ---- Spacing ----

#[tokio::test(start_paused = true)]
async fn core_rate_1_first_turn_is_immediate() {
    let limiter = isolated();
    let before = Instant::now();

    let waited = limiter.acquire(Priority::Normal).await.unwrap();

    assert_eq!(waited, Duration::ZERO);
    assert_eq!(before.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn core_rate_2_turns_are_at_least_one_interval_apart() {
    let limiter = isolated();
    let origin = Instant::now();
    let mut turns = Vec::new();

    for priority in [
        Priority::Normal,
        Priority::Urgent,
        Priority::Normal,
        Priority::Urgent,
    ] {
        limiter.acquire(priority).await.unwrap();
        turns.push(origin.elapsed());
    }

    assert_eq!(
        turns,
        [Duration::ZERO, INTERVAL, INTERVAL * 2, INTERVAL * 3]
    );
}

#[tokio::test(start_paused = true)]
async fn core_rate_3_idle_time_does_not_accumulate() {
    let limiter = isolated();
    limiter.acquire(Priority::Normal).await.unwrap();
    tokio::time::sleep(INTERVAL * 50).await;
    let origin = Instant::now();
    let mut turns = Vec::new();

    for _ in 0..3 {
        limiter.acquire(Priority::Normal).await.unwrap();
        turns.push(origin.elapsed());
    }

    assert_eq!(turns, [Duration::ZERO, INTERVAL, INTERVAL * 2]);
}

#[tokio::test(start_paused = true)]
async fn core_rate_4_acquire_reports_how_long_it_waited() {
    let limiter = isolated();

    let first = limiter.acquire(Priority::Normal).await.unwrap();
    tokio::time::sleep(INTERVAL / 4).await;
    let second = limiter.acquire(Priority::Normal).await.unwrap();

    assert_eq!(first, Duration::ZERO);
    assert_eq!(second, INTERVAL - INTERVAL / 4);
}

#[tokio::test(start_paused = true)]
async fn core_rate_5_waiting_is_traced_and_not_waiting_is_silent() {
    let limiter = isolated();
    let (log, _guard) = capture_log();

    limiter.acquire(Priority::Normal).await.unwrap();
    assert_eq!(log.text(), "");

    limiter.acquire(Priority::Urgent).await.unwrap();
    let text = log.text();
    assert!(text.contains("DEBUG"), "{text}");
    assert!(text.contains("waited_ms=100"), "{text}");
    assert!(text.contains("priority=\"urgent\""), "{text}");
}

#[test]
fn core_rate_6_zero_interval_is_rejected() {
    let error = RateLimit::every(Duration::ZERO).unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Configuration);
    let shortest = RateLimit::every(Duration::from_nanos(1)).unwrap();
    assert_eq!(shortest.interval(), Duration::from_nanos(1));
}

#[test]
fn core_rate_6_per_second_never_yields_a_zero_interval() {
    let twenty = NonZeroU32::new(20).unwrap();

    assert_eq!(
        RateLimit::per_second(twenty).interval(),
        Duration::from_millis(50)
    );
    assert_eq!(
        RateLimit::per_second(NonZeroU32::MIN).interval(),
        Duration::from_secs(1)
    );
    assert!(!RateLimit::per_second(NonZeroU32::MAX).interval().is_zero());
}

#[tokio::test(start_paused = true)]
async fn core_rate_7_unlimited_never_waits() {
    let limiter = RateLimiter::unlimited().when_limited(WhenLimited::Reject);
    let before = Instant::now();

    for _ in 0..100 {
        let waited = limiter.acquire(Priority::Normal).await.unwrap();
        assert_eq!(waited, Duration::ZERO);
    }

    assert_eq!(before.elapsed(), Duration::ZERO);
    assert_eq!(limiter.limit(), None);
}

#[tokio::test(start_paused = true)]
async fn core_rate_8_what_happens_after_a_turn_does_not_move_the_next_one() {
    let limiter = isolated();
    let origin = Instant::now();

    limiter.acquire(Priority::Normal).await.unwrap();
    // Suppose the request took half the interval.
    tokio::time::sleep(INTERVAL / 2).await;
    limiter.acquire(Priority::Normal).await.unwrap();

    assert_eq!(origin.elapsed(), INTERVAL);
}

// ---- Ordering ----

#[tokio::test(start_paused = true)]
async fn core_rate_10_urgent_goes_before_waiting_normal() {
    let limiter = isolated();
    let origin = Instant::now();
    let turns = Turns::default();
    limiter.acquire(Priority::Normal).await.unwrap();

    let mut tasks = Vec::new();
    for label in ["normal-1", "normal-2"] {
        tasks.push(spawn_acquire(
            &limiter,
            Priority::Normal,
            label,
            &turns,
            origin,
        ));
        settle().await;
    }
    // An order that arrives after a query has already gone to sleep still goes first.
    tokio::time::sleep(INTERVAL / 2).await;
    tasks.push(spawn_acquire(
        &limiter,
        Priority::Urgent,
        "urgent",
        &turns,
        origin,
    ));
    for task in tasks {
        task.await.unwrap();
    }

    assert_eq!(
        *turns.lock().unwrap(),
        [
            ("urgent", INTERVAL),
            ("normal-1", INTERVAL * 2),
            ("normal-2", INTERVAL * 3)
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn core_rate_11_same_priority_is_first_come_first_served() {
    for priority in [Priority::Normal, Priority::Urgent] {
        let limiter = isolated();
        let origin = Instant::now();
        let turns = Turns::default();
        limiter.acquire(priority).await.unwrap();

        let mut tasks = Vec::new();
        for label in ["a", "b", "c", "d"] {
            tasks.push(spawn_acquire(&limiter, priority, label, &turns, origin));
            settle().await;
        }
        for task in tasks {
            task.await.unwrap();
        }

        assert_eq!(
            *turns.lock().unwrap(),
            [
                ("a", INTERVAL),
                ("b", INTERVAL * 2),
                ("c", INTERVAL * 3),
                ("d", INTERVAL * 4)
            ]
        );
    }
}

#[tokio::test(start_paused = true)]
async fn core_rate_12_dropped_head_gives_its_place_to_the_next() {
    let limiter = isolated();
    let origin = Instant::now();
    let turns = Turns::default();
    limiter.acquire(Priority::Normal).await.unwrap();

    let dropped = spawn_acquire(&limiter, Priority::Normal, "dropped", &turns, origin);
    settle().await;
    let kept = spawn_acquire(&limiter, Priority::Normal, "kept", &turns, origin);
    settle().await;
    tokio::time::sleep(INTERVAL / 2).await;
    dropped.abort();
    assert!(dropped.await.unwrap_err().is_cancelled());
    finish(kept).await;

    // The time is the same as if the dropped request had never existed.
    assert_eq!(*turns.lock().unwrap(), [("kept", INTERVAL)]);
    // The dropped request did not use up a turn.
    limiter.acquire(Priority::Normal).await.unwrap();
    assert_eq!(origin.elapsed(), INTERVAL * 2);
}

#[tokio::test(start_paused = true)]
async fn core_rate_12_dropped_waiter_in_the_middle_leaves_no_gap() {
    let limiter = isolated();
    let origin = Instant::now();
    let turns = Turns::default();
    limiter.acquire(Priority::Normal).await.unwrap();

    let first = spawn_acquire(&limiter, Priority::Normal, "first", &turns, origin);
    settle().await;
    let dropped = spawn_acquire(&limiter, Priority::Normal, "dropped", &turns, origin);
    settle().await;
    let last = spawn_acquire(&limiter, Priority::Normal, "last", &turns, origin);
    settle().await;
    dropped.abort();
    finish(first).await;
    finish(last).await;

    assert_eq!(
        *turns.lock().unwrap(),
        [("first", INTERVAL), ("last", INTERVAL * 2)]
    );
}

#[tokio::test(start_paused = true)]
async fn core_rate_12_queue_is_empty_after_every_waiter_is_dropped() {
    let limiter = isolated();
    let origin = Instant::now();
    let turns = Turns::default();
    limiter.acquire(Priority::Normal).await.unwrap();

    let tasks: Vec<_> = [Priority::Normal, Priority::Urgent, Priority::Normal]
        .into_iter()
        .map(|priority| spawn_acquire(&limiter, priority, "dropped", &turns, origin))
        .collect();
    settle().await;
    assert!(!is_idle(&limiter));
    for task in tasks {
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
    }

    assert!(is_idle(&limiter));
    assert!(turns.lock().unwrap().is_empty());
}

/// Sets up the moment at which the interval has passed but the head of the queue has not yet
/// woken. It uses the real clock and puts the thread to sleep, so that the runtime cannot run
/// the waiting task in the meantime.
async fn queue_whose_head_is_due(
    limiter: &RateLimiter,
    turns: &Turns,
) -> tokio::task::JoinHandle<()> {
    let interval = limiter.limit().unwrap().interval();
    limiter.acquire(Priority::Normal).await.unwrap();
    let queued = spawn_acquire(limiter, Priority::Normal, "queued", turns, Instant::now());
    settle().await;
    std::thread::sleep(interval * 2);
    queued
}

#[tokio::test]
async fn core_rate_11_a_newcomer_does_not_overtake_a_waiter_whose_turn_is_due() {
    let limiter = RateLimiter::isolated(RateLimit::every(Duration::from_millis(20)).unwrap());
    let turns = Turns::default();
    let queued = queue_whose_head_is_due(&limiter, &turns).await;

    let waited = limiter.acquire(Priority::Normal).await.unwrap();

    // The new request joined the back of the queue and got its turn after the request that
    // was already waiting.
    assert!(waited >= Duration::from_millis(20), "{waited:?}");
    assert_eq!(turns.lock().unwrap().len(), 1);
    finish(queued).await;
}

#[tokio::test]
async fn core_rate_13_reject_mode_does_not_take_the_turn_of_a_due_waiter() {
    let limiter = RateLimiter::isolated(RateLimit::every(Duration::from_millis(20)).unwrap());
    let rejecting = limiter.clone().when_limited(WhenLimited::Reject);
    let turns = Turns::default();
    let queued = queue_whose_head_is_due(&limiter, &turns).await;

    let error = rejecting.acquire(Priority::Urgent).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    finish(queued).await;
}

#[tokio::test(start_paused = true)]
async fn core_rate_13_reject_mode_fails_at_once_and_takes_no_turn() {
    let waiting = isolated();
    let rejecting = waiting.clone().when_limited(WhenLimited::Reject);
    let origin = Instant::now();

    let first = rejecting.acquire(Priority::Urgent).await.unwrap();
    assert_eq!(first, Duration::ZERO);
    for _ in 0..5 {
        let error = rejecting.acquire(Priority::Urgent).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::RateLimited);
        assert!(!error.order_definitely_not_placed());
    }
    assert_eq!(origin.elapsed(), Duration::ZERO);
    assert!(is_idle(&waiting));

    // The rejected request did not delay the turn of any other request.
    waiting.acquire(Priority::Normal).await.unwrap();
    assert_eq!(origin.elapsed(), INTERVAL);
}

#[tokio::test(start_paused = true)]
async fn core_rate_13_reject_mode_does_not_jump_a_waiting_queue() {
    let waiting = isolated();
    let rejecting = waiting.clone().when_limited(WhenLimited::Reject);
    let origin = Instant::now();
    let turns = Turns::default();
    waiting.acquire(Priority::Normal).await.unwrap();
    let queued = spawn_acquire(&waiting, Priority::Normal, "queued", &turns, origin);
    settle().await;

    let error = rejecting.acquire(Priority::Urgent).await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    finish(queued).await;
    assert_eq!(*turns.lock().unwrap(), [("queued", INTERVAL)]);
}

#[tokio::test(start_paused = true)]
async fn core_rate_13_reject_mode_succeeds_once_the_interval_has_passed() {
    let limiter = isolated().when_limited(WhenLimited::Reject);

    limiter.acquire(Priority::Normal).await.unwrap();
    tokio::time::sleep(INTERVAL).await;
    let waited = limiter.acquire(Priority::Normal).await.unwrap();

    assert_eq!(waited, Duration::ZERO);
}

// ---- Sharing ----

#[tokio::test(start_paused = true)]
async fn core_rate_20_same_key_shares_one_state() {
    let key = key("shared");
    let one = RateLimiter::shared(key.clone(), limit());
    let two = RateLimiter::shared(key, limit());
    let origin = Instant::now();

    one.acquire(Priority::Normal).await.unwrap();
    two.acquire(Priority::Normal).await.unwrap();
    one.acquire(Priority::Normal).await.unwrap();

    assert_eq!(origin.elapsed(), INTERVAL * 2);
}

#[tokio::test(start_paused = true)]
async fn core_rate_21_any_differing_part_makes_an_independent_limiter() {
    let token_key = |broker, environment, app_key: &str| {
        TokenKey::new(broker, environment, &Secret::new(app_key))
    };
    let base = token_key("kis", "paper", "core-rate-21").unwrap();
    let url = "https://one.invalid";
    let keys = [
        SharedKey::new(&base, url),
        SharedKey::new(&token_key("other", "paper", "core-rate-21").unwrap(), url),
        SharedKey::new(&token_key("kis", "live", "core-rate-21").unwrap(), url),
        SharedKey::new(&token_key("kis", "paper", "core-rate-21-b").unwrap(), url),
        SharedKey::new(&base, "https://two.invalid"),
    ];
    let limiters: Vec<_> = keys
        .iter()
        .map(|key| RateLimiter::shared(key.clone(), limit()))
        .collect();
    let origin = Instant::now();

    for limiter in &limiters {
        limiter.acquire(Priority::Normal).await.unwrap();
    }

    assert_eq!(origin.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn core_rate_22_clones_share_state() {
    let limiter = isolated();
    let clone = limiter.clone();
    let origin = Instant::now();

    limiter.acquire(Priority::Normal).await.unwrap();
    clone.acquire(Priority::Normal).await.unwrap();

    assert_eq!(origin.elapsed(), INTERVAL);
}

#[tokio::test(start_paused = true)]
async fn core_rate_23_state_is_released_with_the_last_handle() {
    let key = key("released");
    let first = RateLimiter::shared(key.clone(), limit());
    let clone = first.clone();
    first.acquire(Priority::Normal).await.unwrap();
    drop(first);
    assert!(registered(&key), "the entry stays while a clone is alive");
    drop(clone);
    let origin = Instant::now();

    let fresh = RateLimiter::shared(key, limit());
    fresh.acquire(Priority::Normal).await.unwrap();

    assert_eq!(origin.elapsed(), Duration::ZERO);
}

#[test]
fn core_rate_24_registry_drops_entries_of_released_states() {
    let keys: Vec<_> = (0..50).map(|_| key("registry")).collect();

    for key in &keys {
        let limiter = RateLimiter::shared(key.clone(), limit());
        assert!(registered(key));
        drop(limiter);
        assert!(!registered(key));
    }
}

#[tokio::test(start_paused = true)]
async fn core_rate_25_differing_limits_settle_on_the_longer_interval() {
    let key = key("limits");
    let slow = RateLimiter::shared(key.clone(), limit());
    let (log, _guard) = capture_log();

    let fast = RateLimiter::shared(key.clone(), RateLimit::every(INTERVAL / 10).unwrap());
    assert_eq!(fast.limit(), Some(limit()));
    assert!(log.text().contains("WARN"), "{}", log.text());

    let slower = RateLimiter::shared(key.clone(), RateLimit::every(INTERVAL * 3).unwrap());
    for limiter in [&slow, &fast, &slower] {
        assert_eq!(limiter.limit().unwrap().interval(), INTERVAL * 3);
    }

    // The interval does not get shorter again while the state is alive.
    drop(slower);
    let again = RateLimiter::shared(key, limit());
    assert_eq!(again.limit().unwrap().interval(), INTERVAL * 3);
    let origin = Instant::now();
    slow.acquire(Priority::Normal).await.unwrap();
    fast.acquire(Priority::Normal).await.unwrap();
    assert_eq!(origin.elapsed(), INTERVAL * 3);
}

#[test]
fn core_rate_25_same_limit_joins_silently() {
    let key = key("silent");
    let _first = RateLimiter::shared(key.clone(), limit());
    let (log, _guard) = capture_log();

    let _second = RateLimiter::shared(key, limit());

    assert_eq!(log.text(), "");
}

#[tokio::test(start_paused = true)]
async fn core_rate_26_isolated_limiters_stay_out_of_the_registry() {
    let key = key("isolated");
    let shared = RateLimiter::shared(key.clone(), limit());
    let alone = isolated();
    let other = isolated();
    let origin = Instant::now();

    shared.acquire(Priority::Normal).await.unwrap();
    alone.acquire(Priority::Normal).await.unwrap();
    other.acquire(Priority::Normal).await.unwrap();

    assert_eq!(origin.elapsed(), Duration::ZERO);
    drop(alone);
    drop(other);
    assert!(registered(&key));
}

#[test]
fn core_rate_27_key_debug_output_has_no_app_key() {
    let app_key = "PSabcdefghijklmnopqrstuvwxyz012345";
    let token_key = TokenKey::new("kis", "paper", &Secret::new(app_key)).unwrap();

    let text = format!(
        "{:?}",
        SharedKey::new(&token_key, "https://example.invalid")
    );

    assert!(!text.contains(app_key), "{text}");
    assert!(text.contains("example.invalid"), "{text}");
}

// ---- Concurrency ----

#[test]
fn core_rate_30_limiter_and_its_future_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    fn assert_send<T: Send>(_: &T) {}

    assert_send_sync::<RateLimiter>();
    assert_send_sync::<SharedKey>();
    let limiter = RateLimiter::unlimited();
    assert_send(&limiter.acquire(Priority::Normal));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn core_rate_31_concurrent_callers_on_real_threads_keep_the_interval() {
    let interval = Duration::from_millis(5);
    let limiter = RateLimiter::isolated(RateLimit::every(interval).unwrap());
    let started = Instant::now();

    let tasks: Vec<_> = (0..40)
        .map(|index| {
            let limiter = limiter.clone();
            let priority = if index % 4 == 0 {
                Priority::Urgent
            } else {
                Priority::Normal
            };
            tokio::spawn(async move { limiter.acquire(priority).await.map(|_| ()) })
        })
        .collect();
    for task in tasks {
        task.await.unwrap().unwrap();
    }

    // There are 39 intervals between 40 turns.
    assert!(
        started.elapsed() >= interval * 39,
        "{:?}",
        started.elapsed()
    );
    assert!(is_idle(&limiter));
}

#[tokio::test(start_paused = true)]
async fn core_rate_31_concurrent_callers_get_evenly_spaced_turns() {
    let limiter = isolated();
    let origin = Instant::now();
    let turns = Turns::default();

    let tasks: Vec<_> = (0..30)
        .map(|index| {
            let priority = if index % 3 == 0 {
                Priority::Urgent
            } else {
                Priority::Normal
            };
            spawn_acquire(&limiter, priority, "turn", &turns, origin)
        })
        .collect();
    for task in tasks {
        task.await.unwrap();
    }

    let mut at: Vec<_> = turns.lock().unwrap().iter().map(|(_, at)| *at).collect();
    at.sort();
    let expected: Vec<_> = (0..30).map(|index| INTERVAL * index).collect();
    assert_eq!(at, expected);
}

#[tokio::test(start_paused = true)]
async fn core_rate_32_limiter_spawns_no_tasks() {
    let metrics = tokio::runtime::Handle::current().metrics();
    let before = metrics.num_alive_tasks();
    let limiter = RateLimiter::shared(key("tasks"), limit());

    for _ in 0..3 {
        limiter.acquire(Priority::Normal).await.unwrap();
    }

    assert_eq!(metrics.num_alive_tasks(), before);
}
