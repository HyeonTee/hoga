//! Tests for token management. `transport_auth_N` in a name refers to `TRANSPORT-AUTH-N` in the spec.
//!
//! Time is measured with tokio's paused clock. The clock that judges expiry follows it too, so
//! expiry and the 61-second limit are tested without actually waiting.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use hoga_core::{BrokerError, RateLimiter};

use super::*;
use crate::test_log::capture_log;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const MINUTE: Duration = Duration::from_secs(60);
const MARGIN: Duration = Duration::from_secs(10 * 60);

/// A clock that follows tokio's clock. It starts at 2026-12-17 14:35:06 KST.
struct TestClock {
    origin: Instant,
}

impl TestClock {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            origin: Instant::now(),
        })
    }

    fn after(&self, duration: Duration) -> Timestamp {
        self.now() + duration
    }
}

impl Clock for TestClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_second(1_797_485_706).unwrap() + self.origin.elapsed()
    }
}

/// The answer to one issuance request.
enum Plan {
    /// Issues a token with this name and this lifetime.
    Token(&'static str, Duration),
    Fail(Error),
    /// The task panics during issuance.
    Panic,
}

struct Step {
    delay: Duration,
    plan: Plan,
    /// What to do right before answering. It imitates another process cutting in.
    before_reply: Option<Box<dyn FnOnce() + Send>>,
}

fn token(name: &'static str, valid_for: Duration) -> Step {
    Step {
        delay: Duration::ZERO,
        plan: Plan::Token(name, valid_for),
        before_reply: None,
    }
}

fn fail(error: Error) -> Step {
    Step {
        delay: Duration::ZERO,
        plan: Plan::Fail(error),
        before_reply: None,
    }
}

impl Step {
    fn after(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    fn before_reply(mut self, action: impl FnOnce() + Send + 'static) -> Self {
        self.before_reply = Some(Box::new(action));
        self
    }
}

fn issue_limited() -> Error {
    Error::new(ErrorKind::RateLimited, "token issuance was rejected").with_broker(BrokerError::new(
        "acme",
        "1700",
        "허용된 요청 개수를 초과하였습니다[1700:허용된 API 요청 개수를 초과하였습니다]",
        Some(429),
    ))
}

fn bad_secret() -> Error {
    Error::new(ErrorKind::Auth, "token issuance was rejected").with_broker(BrokerError::new(
        "acme",
        "8001",
        "인증에 실패했습니다[8001:App Key와 Secret Key 검증에 실패했습니다]",
        Some(200),
    ))
}

struct FakeIssuer {
    clock: Arc<TestClock>,
    steps: Mutex<VecDeque<Step>>,
    calls: AtomicUsize,
    /// The number of issuance requests dropped before they were answered.
    abandoned: Arc<AtomicUsize>,
}

impl FakeIssuer {
    fn new(clock: &Arc<TestClock>, steps: impl IntoIterator<Item = Step>) -> Arc<Self> {
        Arc::new(Self {
            clock: Arc::clone(clock),
            steps: Mutex::new(steps.into_iter().collect()),
            calls: AtomicUsize::new(0),
            abandoned: Arc::new(AtomicUsize::new(0)),
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn abandoned(&self) -> usize {
        self.abandoned.load(Ordering::SeqCst)
    }
}

struct AbandonGuard {
    abandoned: Arc<AtomicUsize>,
    finished: bool,
}

impl Drop for AbandonGuard {
    fn drop(&mut self) {
        if !self.finished {
            self.abandoned.fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl Issuer for FakeIssuer {
    fn issue(&self) -> BoxFuture<'_, Result<StoredToken>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let step = self.steps.lock().unwrap().pop_front();
        let guard = AbandonGuard {
            abandoned: Arc::clone(&self.abandoned),
            finished: false,
        };
        Box::pin(async move {
            // Move the whole value into this future. Using only a field would copy just that
            // field in, and the value would be dropped when this function returns.
            let mut guard = guard;
            let step = step.expect("an issuance request that is not in the script was sent");
            tokio::time::sleep(step.delay).await;
            if let Some(action) = step.before_reply {
                action();
            }
            guard.finished = true;
            match step.plan {
                Plan::Token(name, valid_for) => Ok(stored(name, self.clock.after(valid_for))),
                Plan::Fail(error) => Err(error),
                Plan::Panic => panic!("the issuance task panics"),
            }
        })
    }
}

#[derive(Default)]
struct FakeStore {
    token: Mutex<Option<StoredToken>>,
    loads: AtomicUsize,
    saves: AtomicUsize,
    fail_load: Mutex<Option<ErrorKind>>,
    fail_save: AtomicBool,
    /// Reads and writes never finish.
    hang: AtomicBool,
}

impl FakeStore {
    fn holding(token: StoredToken) -> Arc<Self> {
        let store = Self::default();
        *store.token.lock().unwrap() = Some(token);
        Arc::new(store)
    }

    fn put(&self, token: StoredToken) {
        *self.token.lock().unwrap() = Some(token);
    }

    fn held(&self) -> Option<String> {
        let token = self.token.lock().unwrap();
        token.as_ref().map(|token| token.expose_token().to_owned())
    }

    fn loads(&self) -> usize {
        self.loads.load(Ordering::SeqCst)
    }

    fn saves(&self) -> usize {
        self.saves.load(Ordering::SeqCst)
    }
}

impl TokenStore for FakeStore {
    fn load<'a>(&'a self, _: &'a TokenKey) -> BoxFuture<'a, Result<Option<StoredToken>>> {
        Box::pin(async {
            self.loads.fetch_add(1, Ordering::SeqCst);
            if self.hang.load(Ordering::SeqCst) {
                std::future::pending::<()>().await;
            }
            if let Some(kind) = *self.fail_load.lock().unwrap() {
                return Err(Error::new(kind, "could not read"));
            }
            Ok(self.token.lock().unwrap().clone())
        })
    }

    fn save<'a>(&'a self, _: &'a TokenKey, token: &'a StoredToken) -> BoxFuture<'a, Result<()>> {
        Box::pin(async {
            self.saves.fetch_add(1, Ordering::SeqCst);
            if self.hang.load(Ordering::SeqCst) {
                std::future::pending::<()>().await;
            }
            if self.fail_save.load(Ordering::SeqCst) {
                return Err(Error::new(ErrorKind::Storage, "could not write"));
            }
            self.put(token.clone());
            Ok(())
        })
    }

    fn remove<'a>(&'a self, _: &'a TokenKey) -> BoxFuture<'a, Result<()>> {
        Box::pin(async {
            *self.token.lock().unwrap() = None;
            Ok(())
        })
    }
}

fn token_key() -> TokenKey {
    TokenKey::new("acme", "paper", &Secret::new("app-key")).unwrap()
}

fn stored(name: &str, expires_at: Timestamp) -> StoredToken {
    StoredToken::new(name, expires_at).unwrap()
}

fn shared(key: &SharedKey, sources: Sources) -> Tokens {
    Tokens::shared(key, "app-secret", sources).unwrap()
}

fn sources(clock: &Arc<TestClock>, store: &Arc<FakeStore>, issuer: &Arc<FakeIssuer>) -> Sources {
    Sources {
        key: token_key(),
        store: Arc::clone(store) as Arc<dyn TokenStore>,
        issuer: Arc::clone(issuer) as Arc<dyn Issuer>,
        limiter: Arc::new(RateLimiter::unlimited()),
        issue_api: "issue",
        clock: Arc::clone(clock) as Arc<dyn Clock>,
        refresh_margin: MARGIN,
    }
}

fn isolated(clock: &Arc<TestClock>, store: &Arc<FakeStore>, issuer: &Arc<FakeIssuer>) -> Tokens {
    Tokens::isolated(sources(clock, store, issuer))
}

/// Makes a different name for each test, because the registry is global to the process.
fn shared_key() -> SharedKey {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = NEXT.fetch_add(1, Ordering::SeqCst);
    let key = TokenKey::new("acme", "paper", &Secret::new(format!("tokens-{unique}"))).unwrap();
    SharedKey::new(&key, "https://example.invalid")
}

async fn expose(tokens: &Tokens) -> String {
    let header = tokens.authorization().await.unwrap();
    assert!(header.is_sensitive());
    header
        .to_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap()
        .to_owned()
}

/// Runs other tasks until they can make no more progress. The clock does not advance.
async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

// ---- The order in which a token is looked for ----

#[tokio::test(start_paused = true)]
async fn transport_auth_20_memory_comes_before_the_store_and_the_store_before_issuing() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);

    // With no token in memory or in the store, one is issued.
    assert_eq!(expose(&tokens).await, "issued");
    assert_eq!((store.loads(), issuer.calls()), (1, 1));

    // With a token in memory, the store is not even read.
    assert_eq!(expose(&tokens).await, "issued");
    assert_eq!((store.loads(), issuer.calls()), (1, 1));

    // With a token in the store, none is issued.
    let unused = FakeIssuer::new(&clock, []);
    let restarted = isolated(&clock, &store, &unused);
    assert_eq!(expose(&restarted).await, "issued");
    assert_eq!(unused.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_21_a_token_is_usable_until_the_instant_it_expires() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("stored", clock.after(MINUTE)));
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    // A zero refresh margin keeps a refresh from cutting in.
    let tokens = Tokens::isolated(Sources {
        refresh_margin: Duration::ZERO,
        ..sources(&clock, &store, &issuer)
    });

    tokio::time::advance(MINUTE - Duration::from_secs(1)).await;
    assert_eq!(expose(&tokens).await, "stored");
    assert_eq!(issuer.calls(), 0);

    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(expose(&tokens).await, "issued");
}

#[tokio::test(start_paused = true)]
async fn transport_auth_21_refresh_starts_when_less_than_the_margin_remains() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored(
        "stored",
        clock.after(MARGIN + Duration::from_secs(2)),
    ));
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);

    // More than the margin remains.
    assert_eq!(expose(&tokens).await, "stored");
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(expose(&tokens).await, "stored");
    settle().await;
    assert_eq!(
        issuer.calls(),
        0,
        "no refresh when the remaining time equals the margin"
    );

    // Less than the margin remains.
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(expose(&tokens).await, "stored");
    settle().await;
    assert_eq!(issuer.calls(), 1);
    assert_eq!(expose(&tokens).await, "issued");
}

#[tokio::test(start_paused = true)]
async fn transport_auth_22_ensuring_a_token_reports_bad_credentials() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [fail(bad_secret())]);
    let tokens = isolated(&clock, &store, &issuer);

    let error = tokens.authorization().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Auth);
    assert_eq!(error.broker().unwrap().code(), "8001");
}

#[tokio::test(start_paused = true)]
async fn transport_auth_23_an_issued_token_is_kept_in_memory_and_saved() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);

    assert_eq!(expose(&tokens).await, "issued");

    assert_eq!(store.held().as_deref(), Some("issued"));
    assert_eq!(store.saves(), 1);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_23_a_token_that_cannot_be_saved_is_still_used() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    store.fail_save.store(true, Ordering::SeqCst);
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    let (log, _guard) = capture_log();

    assert_eq!(expose(&tokens).await, "issued");
    assert_eq!(expose(&tokens).await, "issued");

    assert_eq!(issuer.calls(), 1);
    let text = log.text();
    assert!(
        text.contains("WARN") && text.contains("could not save the token"),
        "{text}"
    );
    assert!(!text.contains("issued"), "{text}");
}

#[tokio::test(start_paused = true)]
async fn transport_auth_24_an_unreadable_store_counts_as_empty() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("stored", clock.after(DAY)));
    *store.fail_load.lock().unwrap() = Some(ErrorKind::Storage);
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    let (log, _guard) = capture_log();

    assert_eq!(expose(&tokens).await, "issued");

    let text = log.text();
    assert!(
        text.contains("WARN") && text.contains("could not read the token store"),
        "{text}"
    );
}

#[tokio::test(start_paused = true)]
async fn transport_auth_24_a_permission_error_from_the_store_is_not_skipped() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    *store.fail_load.lock().unwrap() = Some(ErrorKind::Configuration);
    let issuer = FakeIssuer::new(&clock, []);
    let tokens = isolated(&clock, &store, &issuer);

    let error = tokens.authorization().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Configuration);
    assert_eq!(issuer.calls(), 0);
}

// ---- The issuance interval ----

#[tokio::test(start_paused = true)]
async fn transport_auth_15_a_failed_issue_blocks_the_next_one_for_61_seconds() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [fail(bad_secret()), token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);

    tokens.authorization().await.unwrap_err();
    tokio::time::advance(ISSUE_INTERVAL - Duration::from_millis(1)).await;
    tokens.authorization().await.unwrap_err();
    assert_eq!(issuer.calls(), 1);

    tokio::time::advance(Duration::from_millis(1)).await;
    assert_eq!(expose(&tokens).await, "issued");
    assert_eq!(issuer.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_15_a_successful_issue_blocks_the_next_one_too() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    // The lifetime is shorter than the refresh margin, so the token is due for refresh as soon
    // as it arrives.
    let issuer = FakeIssuer::new(
        &clock,
        [token("short-1", MARGIN / 2), token("short-2", MARGIN / 2)],
    );
    let tokens = isolated(&clock, &store, &issuer);

    assert_eq!(expose(&tokens).await, "short-1");
    for _ in 0..10 {
        tokio::time::advance(Duration::from_secs(6)).await;
        assert_eq!(expose(&tokens).await, "short-1");
        settle().await;
    }
    assert_eq!(issuer.calls(), 1, "no second issuance for 60 seconds");

    tokio::time::advance(Duration::from_secs(1)).await;
    expose(&tokens).await;
    settle().await;
    assert_eq!(issuer.calls(), 2);
    assert_eq!(expose(&tokens).await, "short-2");
}

#[tokio::test(start_paused = true)]
async fn transport_auth_15_clients_built_separately_share_the_issue_interval() {
    let clock = TestClock::new();
    let key = shared_key();
    let store = Arc::new(FakeStore::default());
    let first_issuer = FakeIssuer::new(&clock, [fail(bad_secret())]);
    let second_issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let first = shared(&key, sources(&clock, &store, &first_issuer));
    let second = shared(&key, sources(&clock, &store, &second_issuer));

    first.authorization().await.unwrap_err();
    let error = second.authorization().await.unwrap_err();
    assert_eq!(error.broker().unwrap().code(), "8001");
    assert_eq!(second_issuer.calls(), 0);

    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&second).await, "issued");
    // A token one side obtained is used by the other side too.
    assert_eq!(expose(&first).await, "issued");
    assert_eq!(first_issuer.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_26_an_issue_limit_error_is_returned_without_waiting() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let rejected = issue_limited();
    let issuer = FakeIssuer::new(&clock, [fail(rejected)]);
    let tokens = isolated(&clock, &store, &issuer);
    let started = Instant::now();

    let error = tokens.authorization().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert_eq!(error.broker().unwrap().code(), "1700");
    assert_eq!(started.elapsed(), Duration::ZERO);
    assert_eq!(
        store.loads(),
        2,
        "the store was read once more after the rejection"
    );
}

// ---- Refresh ----

#[tokio::test(start_paused = true)]
async fn transport_auth_30_requests_use_the_old_token_while_a_refresh_is_running() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("old", clock.after(MARGIN / 2)));
    let issuer = FakeIssuer::new(&clock, [token("new", DAY).after(Duration::from_secs(5))]);
    let tokens = isolated(&clock, &store, &issuer);
    let started = Instant::now();

    for _ in 0..3 {
        assert_eq!(expose(&tokens).await, "old");
        settle().await;
    }
    assert_eq!(started.elapsed(), Duration::ZERO);
    assert_eq!(issuer.calls(), 1);

    tokio::time::advance(Duration::from_secs(5)).await;
    settle().await;
    assert_eq!(expose(&tokens).await, "new");
    assert_eq!(store.held().as_deref(), Some("new"));
}

#[tokio::test(start_paused = true)]
async fn transport_auth_31_requests_wait_when_there_is_no_usable_token() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("expired", clock.after(MINUTE)));
    tokio::time::advance(MINUTE).await;
    let issuer = FakeIssuer::new(&clock, [token("new", DAY).after(Duration::from_secs(3))]);
    let tokens = isolated(&clock, &store, &issuer);
    let started = Instant::now();

    assert_eq!(expose(&tokens).await, "new");

    assert_eq!(started.elapsed(), Duration::from_secs(3));
}

#[tokio::test(start_paused = true)]
async fn transport_auth_32_concurrent_requests_share_one_issue_and_its_token() {
    let clock = TestClock::new();
    let key = shared_key();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY).after(Duration::from_secs(2))]);
    let other_issuer = FakeIssuer::new(&clock, []);
    let one = shared(&key, sources(&clock, &store, &issuer));
    let two = shared(&key, sources(&clock, &store, &other_issuer));

    let first = tokio::spawn({
        let one = one.clone();
        async move { expose(&one).await }
    });
    settle().await;
    let rest: Vec<_> = [one.clone(), two.clone(), two]
        .into_iter()
        .map(|tokens| tokio::spawn(async move { expose(&tokens).await }))
        .collect();

    assert_eq!(first.await.unwrap(), "issued");
    for task in rest {
        assert_eq!(task.await.unwrap(), "issued");
    }
    assert_eq!((issuer.calls(), other_issuer.calls()), (1, 0));
    assert_eq!(store.loads(), 1);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_32_concurrent_requests_share_one_failure() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [fail(bad_secret()).after(Duration::from_secs(2))]);
    let tokens = isolated(&clock, &store, &issuer);

    let tasks: Vec<_> = (0..4)
        .map(|_| {
            let tokens = tokens.clone();
            tokio::spawn(async move { tokens.authorization().await.unwrap_err() })
        })
        .collect();

    for task in tasks {
        let error = task.await.unwrap();
        assert_eq!(error.kind(), ErrorKind::Auth);
        assert_eq!(error.broker().unwrap().code(), "8001");
    }
    assert_eq!(issuer.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_32_requests_arriving_together_start_only_one_refresh() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("old", clock.after(MARGIN / 2)));
    let issuer = FakeIssuer::new(&clock, [token("new", DAY).after(Duration::from_secs(2))]);
    let tokens = isolated(&clock, &store, &issuer);
    assert_eq!(expose(&tokens).await, "old");
    assert_eq!(store.loads(), 1);

    // Requests arrive one after another before the refresh task starts running.
    for _ in 0..5 {
        assert_eq!(expose(&tokens).await, "old");
    }
    settle().await;

    assert_eq!(
        store.loads(),
        2,
        "the refresh read the store again only once"
    );
    assert_eq!(issuer.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_33_a_fresher_token_in_the_store_is_used_instead_of_issuing() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("old", clock.after(MARGIN / 2)));
    let issuer = FakeIssuer::new(&clock, []);
    let tokens = isolated(&clock, &store, &issuer);
    assert_eq!(expose(&tokens).await, "old");
    settle().await;

    // Another process using the same key saved a new token.
    store.put(stored("theirs", clock.after(DAY)));
    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&tokens).await, "old");
    settle().await;

    assert_eq!(expose(&tokens).await, "theirs");
    assert_eq!(issuer.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_33_a_stored_token_that_is_no_better_does_not_stop_the_issue() {
    let clock = TestClock::new();
    for stored_valid_for in [MARGIN / 2, MARGIN - Duration::from_secs(1)] {
        let store = FakeStore::holding(stored("old", clock.after(MARGIN / 2)));
        let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
        let tokens = isolated(&clock, &store, &issuer);
        assert_eq!(expose(&tokens).await, "old");
        store.put(stored("theirs", clock.after(stored_valid_for)));
        assert_eq!(expose(&tokens).await, "old");
        settle().await;

        assert_eq!(expose(&tokens).await, "issued");
        assert_eq!(issuer.calls(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn transport_auth_34_a_refresh_outlives_the_request_that_started_it() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY).after(Duration::from_secs(5))]);
    let tokens = isolated(&clock, &store, &issuer);

    let request = tokio::spawn({
        let tokens = tokens.clone();
        async move { expose(&tokens).await }
    });
    settle().await;
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    tokio::time::advance(Duration::from_secs(5)).await;
    settle().await;

    assert_eq!(issuer.abandoned(), 0);
    assert_eq!(store.held().as_deref(), Some("issued"));
    let started = Instant::now();
    assert_eq!(expose(&tokens).await, "issued");
    assert_eq!(started.elapsed(), Duration::ZERO);
    assert_eq!(issuer.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_35_the_same_token_received_again_changes_nothing() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("current", clock.after(MARGIN / 2)));
    // Some brokers return the same token with the same expiry.
    let issuer = FakeIssuer::new(&clock, [token("copy", MARGIN / 2)]);
    let tokens = isolated(&clock, &store, &issuer);

    assert_eq!(expose(&tokens).await, "current");
    assert_eq!(expose(&tokens).await, "current");
    settle().await;

    assert_eq!(issuer.calls(), 1);
    assert_eq!(expose(&tokens).await, "current");
    assert_eq!(store.saves(), 0);
    assert_eq!(store.held().as_deref(), Some("current"));
}

#[tokio::test(start_paused = true)]
async fn transport_auth_36_a_failed_refresh_leaves_the_old_token_in_use() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("old", clock.after(MARGIN / 2)));
    let issuer = FakeIssuer::new(
        &clock,
        [
            fail(Error::new(ErrorKind::Transport, "could not connect")),
            token("new", DAY),
        ],
    );
    let tokens = isolated(&clock, &store, &issuer);
    let (log, _guard) = capture_log();

    assert_eq!(expose(&tokens).await, "old");
    assert_eq!(expose(&tokens).await, "old");
    settle().await;
    assert_eq!(expose(&tokens).await, "old");
    let text = log.text();
    assert!(
        text.contains("WARN") && text.contains("still using the existing token"),
        "{text}"
    );

    // The next attempt is 61 seconds later.
    settle().await;
    assert_eq!(issuer.calls(), 1);
    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&tokens).await, "old");
    settle().await;
    assert_eq!(expose(&tokens).await, "new");
}

#[tokio::test(start_paused = true)]
async fn transport_auth_61_a_refresh_that_fails_before_issuing_is_not_retried_for_61_seconds() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("old", clock.after(MARGIN / 2)));
    let issuer = FakeIssuer::new(&clock, [token("new", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    assert_eq!(expose(&tokens).await, "old");
    settle().await;
    // From here on the store refuses to be read, so a refresh fails before any issuance.
    *store.fail_load.lock().unwrap() = Some(ErrorKind::Configuration);
    let loads = store.loads();

    for _ in 0..5 {
        assert_eq!(expose(&tokens).await, "old");
        settle().await;
    }
    assert_eq!(store.loads(), loads + 1);
    assert_eq!(issuer.calls(), 0);

    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&tokens).await, "old");
    settle().await;
    assert_eq!(store.loads(), loads + 2);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_62_an_issue_that_could_not_connect_does_not_start_the_interval() {
    use hoga_core::broker::ErrorExt;

    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let not_connected = Error::new(ErrorKind::Transport, "could not connect").not_connected();
    let issuer = FakeIssuer::new(&clock, [fail(not_connected), token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);

    let error = tokens.authorization().await.unwrap_err();
    assert!(error.is_connect());

    // No 61 seconds to wait: nothing reached the broker.
    assert_eq!(expose(&tokens).await, "issued");
    assert_eq!(issuer.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_37_without_a_token_the_last_issue_error_comes_back_at_once() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [fail(bad_secret())]);
    let tokens = isolated(&clock, &store, &issuer);
    tokens.authorization().await.unwrap_err();
    let started = Instant::now();

    for _ in 0..3 {
        let error = tokens.authorization().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Auth);
        assert_eq!(error.broker().unwrap().code(), "8001");
    }

    assert_eq!(started.elapsed(), Duration::ZERO);
    assert_eq!(issuer.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_37_a_token_saved_by_another_process_is_found_during_the_interval() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [fail(bad_secret())]);
    let tokens = isolated(&clock, &store, &issuer);
    tokens.authorization().await.unwrap_err();

    store.put(stored("theirs", clock.after(DAY)));

    assert_eq!(expose(&tokens).await, "theirs");
    assert_eq!(issuer.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_38_an_issue_limit_rejection_rereads_the_store_once() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let theirs = stored("theirs", clock.after(DAY));
    let issuer = FakeIssuer::new(
        &clock,
        [fail(issue_limited()).before_reply({
            let store = Arc::clone(&store);
            move || store.put(theirs)
        })],
    );
    let tokens = isolated(&clock, &store, &issuer);

    assert_eq!(expose(&tokens).await, "theirs");

    assert_eq!(store.loads(), 2);
    assert_eq!(issuer.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_38_other_rejections_do_not_reread_the_store() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [fail(bad_secret())]);
    let tokens = isolated(&clock, &store, &issuer);

    tokens.authorization().await.unwrap_err();

    assert_eq!(store.loads(), 1);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_39_dropping_every_client_stops_the_refresh_in_progress() {
    let clock = TestClock::new();
    let key = shared_key();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(
        &clock,
        [
            token("never", DAY).after(Duration::from_secs(30)),
            token("fresh", DAY),
        ],
    );
    let metrics = tokio::runtime::Handle::current().metrics();
    let idle_tasks = metrics.num_alive_tasks();
    let tokens = shared(&key, sources(&clock, &store, &issuer));
    let clone = tokens.clone();

    let request = tokio::spawn(async move { clone.authorization().await.map(|_| ()) });
    settle().await;
    assert_eq!(issuer.calls(), 1);
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    assert_eq!(
        issuer.abandoned(),
        0,
        "it continues while a client is still alive"
    );

    drop(tokens);
    settle().await;

    assert_eq!(issuer.abandoned(), 1);
    assert_eq!(metrics.num_alive_tasks(), idle_tasks);
    assert_eq!(store.held(), None);
    // The abandoned request was sent, so the issuance interval still applies (TRANSPORT-AUTH-59).
    let again = shared(&key, sources(&clock, &store, &issuer));
    assert_eq!(
        again.authorization().await.unwrap_err().kind(),
        ErrorKind::RateLimited
    );
    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&again).await, "fresh");
}

#[tokio::test(start_paused = true)]
async fn transport_auth_59_the_issue_interval_outlives_the_clients() {
    let clock = TestClock::new();
    let key = shared_key();
    let store = Arc::new(FakeStore::default());
    let failing = FakeIssuer::new(&clock, [fail(bad_secret())]);
    let working = FakeIssuer::new(&clock, [token("issued", DAY)]);

    // A `build()` that fails drops its only client.
    let first = shared(&key, sources(&clock, &store, &failing));
    first.authorization().await.unwrap_err();
    drop(first);
    assert!(!REGISTRY.contains(&key));

    let second = shared(&key, sources(&clock, &store, &working));
    let error = second.authorization().await.unwrap_err();
    assert_eq!(error.broker().unwrap().code(), "8001");
    tokio::time::advance(ISSUE_INTERVAL - Duration::from_millis(1)).await;
    second.authorization().await.unwrap_err();
    assert_eq!(working.calls(), 0);

    tokio::time::advance(Duration::from_millis(1)).await;
    assert_eq!(expose(&second).await, "issued");
}

#[tokio::test(start_paused = true)]
async fn transport_auth_59_an_interval_that_has_passed_is_not_carried_over() {
    let clock = TestClock::new();
    let key = shared_key();
    let store = Arc::new(FakeStore::default());
    let failing = FakeIssuer::new(&clock, [fail(bad_secret())]);
    let working = FakeIssuer::new(&clock, [token("issued", DAY)]);

    let first = shared(&key, sources(&clock, &store, &failing));
    first.authorization().await.unwrap_err();
    drop(first);
    tokio::time::advance(ISSUE_INTERVAL).await;

    let second = shared(&key, sources(&clock, &store, &working));
    assert_eq!(expose(&second).await, "issued");
}

// ---- The token store and the rate limiter ----

/// A rate limiter that refuses the first few turns and records the class of each request.
struct ScriptedLimiter {
    refusals: AtomicUsize,
    classes: Mutex<Vec<RequestClass>>,
}

impl Limiter for ScriptedLimiter {
    fn acquire(&self, class: RequestClass, _: &'static str) -> BoxFuture<'_, Result<()>> {
        self.classes.lock().unwrap().push(class);
        let refuse = self
            .refusals
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        Box::pin(async move {
            if refuse {
                Err(Error::new(ErrorKind::RateLimited, "no turn available"))
            } else {
                Ok(())
            }
        })
    }
}

#[tokio::test(start_paused = true)]
async fn transport_auth_16_an_issue_counts_as_sent_only_after_the_limiter_lets_it_go() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let limiter = Arc::new(ScriptedLimiter {
        refusals: AtomicUsize::new(1),
        classes: Mutex::new(Vec::new()),
    });
    let tokens = Tokens::isolated(Sources {
        limiter: Arc::clone(&limiter) as Arc<dyn Limiter>,
        issue_api: "issue",
        ..sources(&clock, &store, &issuer)
    });

    let refused = tokens.authorization().await.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::RateLimited);
    assert_eq!(issuer.calls(), 0);

    // A request that was never sent does not block the issuance interval.
    assert_eq!(expose(&tokens).await, "issued");
    assert_eq!(issuer.calls(), 1);
    assert_eq!(
        *limiter.classes.lock().unwrap(),
        [RequestClass::Issue, RequestClass::Issue]
    );
}

#[tokio::test(start_paused = true)]
async fn transport_auth_53_a_store_that_does_not_answer_is_given_up_on() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    store.hang.store(true, Ordering::SeqCst);
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    let started = Instant::now();

    assert_eq!(expose(&tokens).await, "issued");

    // The read and the write were each waited for up to the timeout.
    assert_eq!(started.elapsed(), STORE_TIMEOUT * 2);
    assert_eq!((store.loads(), store.saves()), (1, 1));
}

#[tokio::test(start_paused = true)]
async fn transport_auth_57_an_issued_token_is_saved_before_anyone_hears_of_it() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);

    assert_eq!(expose(&tokens).await, "issued");

    // By the time the waiter gets the token, the save has already finished.
    assert_eq!(store.held().as_deref(), Some("issued"));
}

#[tokio::test(start_paused = true)]
async fn transport_auth_55_a_stored_token_that_expires_too_far_ahead_is_not_used() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("forged", clock.after(DAY * 30)));
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);

    assert_eq!(expose(&tokens).await, "issued");
    assert_eq!(store.held().as_deref(), Some("issued"));
}

#[tokio::test(start_paused = true)]
async fn transport_auth_56_a_refresh_task_that_dies_does_not_block_later_requests() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(
        &clock,
        [
            Step {
                delay: Duration::ZERO,
                plan: Plan::Panic,
                before_reply: None,
            },
            token("issued", DAY),
        ],
    );
    let tokens = isolated(&clock, &store, &issuer);

    let error = tokens.authorization().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    assert!(!tokens.state.lock().refreshing());

    // The request that panicked may have gone out too, so the issuance interval is kept.
    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&tokens).await, "issued");
}

// ---- Other ----

#[tokio::test(start_paused = true)]
async fn transport_auth_5_debug_output_has_no_token() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("eyJ0-secret-token", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    expose(&tokens).await;

    let text = format!("{tokens:?}");

    assert!(!text.contains("eyJ0"), "{text}");
    assert!(!text.contains("app-key"), "{text}");
    assert!(text.contains("acme"), "{text}");
}

#[test]
fn the_system_clock_follows_the_system_time() {
    let before = Timestamp::now();

    let now = SystemClock.now();

    assert!(now >= before && now <= Timestamp::now());
}

#[test]
fn tokens_and_its_future_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    fn assert_send<T: Send>(_: &T) {}

    assert_send_sync::<Tokens>();
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, []);
    let tokens = isolated(&clock, &store, &issuer);
    assert_send(&tokens.authorization());
}

#[test]
fn outside_a_runtime_the_error_is_a_configuration_error() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, []);
    let tokens = isolated(&clock, &store, &issuer);

    let error = match tokens.look() {
        Err(error) => error,
        Ok(_) => panic!("a task was spawned without a runtime"),
    };

    assert_eq!(error.kind(), ErrorKind::Configuration);
}

async fn header(tokens: &Tokens) -> HeaderValue {
    tokens.authorization().await.unwrap()
}

#[tokio::test(start_paused = true)]
async fn transport_auth_50_a_rejected_token_is_removed_from_memory_and_the_store() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("first", DAY), token("second", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    let rejected = header(&tokens).await;
    assert_eq!(store.held().as_deref(), Some("first"));

    tokens.rejected(&rejected).await;

    assert_eq!(store.held(), None);
    // Once the issuance interval has passed, a new token is issued (TRANSPORT-AUTH-15).
    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&tokens).await, "second");
    assert_eq!(issuer.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_50_a_stored_token_rejected_by_the_broker_is_not_read_back() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("stale", clock.after(DAY / 2)));
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    let rejected = header(&tokens).await;
    assert_eq!(issuer.calls(), 0);

    tokens.rejected(&rejected).await;

    assert_eq!(expose(&tokens).await, "issued");
    assert_eq!(store.held().as_deref(), Some("issued"));
}

#[tokio::test(start_paused = true)]
async fn transport_auth_50_only_the_rejected_token_is_removed() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("first", DAY), token("second", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    let old = header(&tokens).await;
    tokens.rejected(&old).await;
    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&tokens).await, "second");

    // A rejection that arrives late does not touch the new token received in the meantime.
    tokens.rejected(&old).await;

    assert_eq!(expose(&tokens).await, "second");
    assert_eq!(store.held().as_deref(), Some("second"));
    assert_eq!(issuer.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn transport_auth_50_a_store_that_does_not_answer_does_not_keep_the_token_alive() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("first", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    let rejected = header(&tokens).await;
    store.hang.store(true, Ordering::SeqCst);

    let started = Instant::now();
    tokens.rejected(&rejected).await;

    assert_eq!(started.elapsed(), STORE_TIMEOUT);
    assert!(tokens.state.lock().token.is_none());
}

#[tokio::test(start_paused = true)]
async fn transport_auth_60_a_rejected_token_left_in_the_store_is_not_taken_back() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("first", DAY), token("second", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    let rejected = header(&tokens).await;
    // The removal from the store does not happen, as when the request that received the
    // rejection is dropped between clearing memory and clearing the store.
    store.hang.store(true, Ordering::SeqCst);
    tokens.rejected(&rejected).await;
    store.hang.store(false, Ordering::SeqCst);
    assert_eq!(store.held().as_deref(), Some("first"));

    tokio::time::advance(ISSUE_INTERVAL).await;

    assert_eq!(expose(&tokens).await, "second");
    assert_eq!(issuer.calls(), 2);
}
