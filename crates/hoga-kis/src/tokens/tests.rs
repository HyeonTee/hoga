//! 토큰 관리의 테스트. 이름의 `kis_auth_N`은 명세의 `KIS-AUTH-N`을 가리킨다.
//!
//! 시간은 tokio의 멈춘 시계로 잰다. 만료를 판단하는 시계도 그 시계를 따라가게 해서
//! 만료와 61초 제한을 실제로 기다리지 않고 시험한다.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use hoga_core::{BrokerError, RateLimiter};

use super::*;
use crate::test_log::capture_log;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const MINUTE: Duration = Duration::from_secs(60);
const MARGIN: Duration = Duration::from_secs(10 * 60);

/// tokio의 시계를 따라가는 시계. 2026-12-17 14:35:06 KST에서 시작한다.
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

/// 발급 요청 하나에 대한 응답.
enum Plan {
    /// 이 이름의 토큰을 이 유효 기간으로 발급한다.
    Token(&'static str, Duration),
    Fail(Error),
    /// 발급 도중 작업이 패닉한다.
    Panic,
}

struct Step {
    delay: Duration,
    plan: Plan,
    /// 응답하기 직전에 하는 일. 다른 프로세스가 끼어드는 상황을 흉내 낸다.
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
    Error::new(ErrorKind::RateLimited, "토큰 발급이 거부되었습니다").with_broker(BrokerError::new(
        "kis",
        "EGW00133",
        "잠시 후",
        Some(403),
    ))
}

fn bad_secret() -> Error {
    Error::new(ErrorKind::Auth, "토큰 발급이 거부되었습니다").with_broker(BrokerError::new(
        "kis",
        "EGW00105",
        "유효하지 않은 AppSecret입니다.",
        Some(403),
    ))
}

struct FakeIssuer {
    clock: Arc<TestClock>,
    steps: Mutex<VecDeque<Step>>,
    calls: AtomicUsize,
    /// 응답하기 전에 버려진 발급 요청의 수.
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
            // 값 전체를 이 future로 옮긴다. 필드만 쓰면 그 필드만 복사되어 들어오고
            // 값은 이 함수가 끝날 때 해제된다.
            let mut guard = guard;
            let step = step.expect("각본에 없는 발급 요청이 나갔다");
            tokio::time::sleep(step.delay).await;
            if let Some(action) = step.before_reply {
                action();
            }
            guard.finished = true;
            match step.plan {
                Plan::Token(name, valid_for) => Ok(stored(name, self.clock.after(valid_for))),
                Plan::Fail(error) => Err(error),
                Plan::Panic => panic!("발급 작업이 패닉한다"),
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
    /// 읽기와 쓰기가 끝나지 않는다.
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
                return Err(Error::new(kind, "읽지 못했습니다"));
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
                return Err(Error::new(ErrorKind::Storage, "쓰지 못했습니다"));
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
    TokenKey::new("kis", "paper", &Secret::new("app-key")).unwrap()
}

fn stored(name: &str, expires_at: Timestamp) -> StoredToken {
    StoredToken::new(name, expires_at).unwrap()
}

fn keys(app_secret: &str) -> Keys {
    crate::Credentials::paper("app-key", app_secret)
        .unwrap()
        .into_keys()
}

fn shared(key: &SharedKey, sources: Sources) -> Tokens {
    Tokens::shared(key, &keys("app-secret"), sources).unwrap()
}

fn sources(clock: &Arc<TestClock>, store: &Arc<FakeStore>, issuer: &Arc<FakeIssuer>) -> Sources {
    Sources {
        key: token_key(),
        store: Arc::clone(store) as Arc<dyn TokenStore>,
        issuer: Arc::clone(issuer) as Arc<dyn Issuer>,
        limiter: Arc::new(RateLimiter::unlimited()),
        clock: Arc::clone(clock) as Arc<dyn Clock>,
        refresh_margin: MARGIN,
    }
}

fn isolated(clock: &Arc<TestClock>, store: &Arc<FakeStore>, issuer: &Arc<FakeIssuer>) -> Tokens {
    Tokens::isolated(sources(clock, store, issuer))
}

/// 시험마다 다른 이름을 만든다. 등록부가 프로세스 전역이기 때문이다.
fn shared_key() -> SharedKey {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = NEXT.fetch_add(1, Ordering::SeqCst);
    let key = TokenKey::new("kis", "paper", &Secret::new(format!("tokens-{unique}"))).unwrap();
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

/// 다른 작업들이 더 나아갈 수 없을 때까지 돌린다. 시계는 흐르지 않는다.
async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

// ---- 토큰을 얻는 순서 ----

#[tokio::test(start_paused = true)]
async fn kis_auth_20_memory_comes_before_the_store_and_the_store_before_issuing() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);

    // 메모리에도 저장소에도 없으면 발급받는다.
    assert_eq!(expose(&tokens).await, "issued");
    assert_eq!((store.loads(), issuer.calls()), (1, 1));

    // 메모리에 있으면 저장소도 읽지 않는다.
    assert_eq!(expose(&tokens).await, "issued");
    assert_eq!((store.loads(), issuer.calls()), (1, 1));

    // 저장소에 있으면 발급받지 않는다.
    let unused = FakeIssuer::new(&clock, []);
    let restarted = isolated(&clock, &store, &unused);
    assert_eq!(expose(&restarted).await, "issued");
    assert_eq!(unused.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn kis_auth_21_a_token_is_usable_until_the_instant_it_expires() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("stored", clock.after(MINUTE)));
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    // 갱신 여유를 0으로 두어 갱신이 끼어들지 않게 한다.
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
async fn kis_auth_21_refresh_starts_when_less_than_the_margin_remains() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored(
        "stored",
        clock.after(MARGIN + Duration::from_secs(2)),
    ));
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);

    // 여유보다 많이 남았다.
    assert_eq!(expose(&tokens).await, "stored");
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(expose(&tokens).await, "stored");
    settle().await;
    assert_eq!(
        issuer.calls(),
        0,
        "남은 시간이 여유와 같으면 갱신하지 않는다"
    );

    // 여유보다 적게 남았다.
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(expose(&tokens).await, "stored");
    settle().await;
    assert_eq!(issuer.calls(), 1);
    assert_eq!(expose(&tokens).await, "issued");
}

#[tokio::test(start_paused = true)]
async fn kis_auth_22_ensuring_a_token_reports_bad_credentials() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [fail(bad_secret())]);
    let tokens = isolated(&clock, &store, &issuer);

    let error = tokens.authorization().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Auth);
    assert_eq!(error.broker().unwrap().code(), "EGW00105");
}

#[tokio::test(start_paused = true)]
async fn kis_auth_23_an_issued_token_is_kept_in_memory_and_saved() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);

    assert_eq!(expose(&tokens).await, "issued");

    assert_eq!(store.held().as_deref(), Some("issued"));
    assert_eq!(store.saves(), 1);
}

#[tokio::test(start_paused = true)]
async fn kis_auth_23_a_token_that_cannot_be_saved_is_still_used() {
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
        text.contains("WARN") && text.contains("저장하지 못했습니다"),
        "{text}"
    );
    assert!(!text.contains("issued"), "{text}");
}

#[tokio::test(start_paused = true)]
async fn kis_auth_24_an_unreadable_store_counts_as_empty() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("stored", clock.after(DAY)));
    *store.fail_load.lock().unwrap() = Some(ErrorKind::Storage);
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    let (log, _guard) = capture_log();

    assert_eq!(expose(&tokens).await, "issued");

    let text = log.text();
    assert!(
        text.contains("WARN") && text.contains("읽지 못해"),
        "{text}"
    );
}

#[tokio::test(start_paused = true)]
async fn kis_auth_24_a_permission_error_from_the_store_is_not_skipped() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    *store.fail_load.lock().unwrap() = Some(ErrorKind::Configuration);
    let issuer = FakeIssuer::new(&clock, []);
    let tokens = isolated(&clock, &store, &issuer);

    let error = tokens.authorization().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::Configuration);
    assert_eq!(issuer.calls(), 0);
}

// ---- 발급 간격 ----

#[tokio::test(start_paused = true)]
async fn kis_auth_15_a_failed_issue_blocks_the_next_one_for_61_seconds() {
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
async fn kis_auth_15_a_successful_issue_blocks_the_next_one_too() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    // 유효 기간이 갱신 여유보다 짧아서 받자마자 갱신할 토큰이 된다.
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
    assert_eq!(issuer.calls(), 1, "60초 동안은 다시 발급받지 않는다");

    tokio::time::advance(Duration::from_secs(1)).await;
    expose(&tokens).await;
    settle().await;
    assert_eq!(issuer.calls(), 2);
    assert_eq!(expose(&tokens).await, "short-2");
}

#[tokio::test(start_paused = true)]
async fn kis_auth_15_clients_built_separately_share_the_issue_interval() {
    let clock = TestClock::new();
    let key = shared_key();
    let store = Arc::new(FakeStore::default());
    let first_issuer = FakeIssuer::new(&clock, [fail(bad_secret())]);
    let second_issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let first = shared(&key, sources(&clock, &store, &first_issuer));
    let second = shared(&key, sources(&clock, &store, &second_issuer));

    first.authorization().await.unwrap_err();
    let error = second.authorization().await.unwrap_err();
    assert_eq!(error.broker().unwrap().code(), "EGW00105");
    assert_eq!(second_issuer.calls(), 0);

    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&second).await, "issued");
    // 한쪽이 얻은 토큰은 다른 쪽도 쓴다.
    assert_eq!(expose(&first).await, "issued");
    assert_eq!(first_issuer.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn kis_auth_26_an_issue_limit_error_says_once_a_minute_and_does_not_wait() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let rejected = crate::issue::rejection(
        403,
        r#"{"error_description":"접근토큰 발급 잠시 후 다시 시도하세요(1분당 1회)","error_code":"EGW00133"}"#
            .as_bytes(),
    );
    let issuer = FakeIssuer::new(&clock, [fail(rejected)]);
    let tokens = isolated(&clock, &store, &issuer);
    let started = Instant::now();

    let error = tokens.authorization().await.unwrap_err();

    assert_eq!(error.kind(), ErrorKind::RateLimited);
    assert!(error.to_string().contains("1분에 한 번"), "{error}");
    assert_eq!(started.elapsed(), Duration::ZERO);
    assert_eq!(store.loads(), 2, "거부된 뒤 저장소를 한 번 더 읽었다");
}

// ---- 갱신 ----

#[tokio::test(start_paused = true)]
async fn kis_auth_30_requests_use_the_old_token_while_a_refresh_is_running() {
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
async fn kis_auth_31_requests_wait_when_there_is_no_usable_token() {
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
async fn kis_auth_32_concurrent_requests_share_one_issue_and_its_token() {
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
async fn kis_auth_32_concurrent_requests_share_one_failure() {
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
        assert_eq!(error.broker().unwrap().code(), "EGW00105");
    }
    assert_eq!(issuer.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn kis_auth_32_requests_arriving_together_start_only_one_refresh() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("old", clock.after(MARGIN / 2)));
    let issuer = FakeIssuer::new(&clock, [token("new", DAY).after(Duration::from_secs(2))]);
    let tokens = isolated(&clock, &store, &issuer);
    assert_eq!(expose(&tokens).await, "old");
    assert_eq!(store.loads(), 1);

    // 갱신 작업이 돌기 시작하기 전에 요청이 연달아 온다.
    for _ in 0..5 {
        assert_eq!(expose(&tokens).await, "old");
    }
    settle().await;

    assert_eq!(store.loads(), 2, "갱신은 저장소를 한 번만 다시 읽었다");
    assert_eq!(issuer.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn kis_auth_33_a_fresher_token_in_the_store_is_used_instead_of_issuing() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("old", clock.after(MARGIN / 2)));
    let issuer = FakeIssuer::new(&clock, []);
    let tokens = isolated(&clock, &store, &issuer);
    assert_eq!(expose(&tokens).await, "old");
    settle().await;

    // 같은 키를 쓰는 다른 프로세스가 새 토큰을 저장했다.
    store.put(stored("theirs", clock.after(DAY)));
    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&tokens).await, "old");
    settle().await;

    assert_eq!(expose(&tokens).await, "theirs");
    assert_eq!(issuer.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn kis_auth_33_a_stored_token_that_is_no_better_does_not_stop_the_issue() {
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
async fn kis_auth_34_a_refresh_outlives_the_request_that_started_it() {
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
async fn kis_auth_35_the_same_token_received_again_changes_nothing() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("current", clock.after(MARGIN / 2)));
    // 한국투자증권은 발급 6시간 안에는 같은 토큰과 같은 만료 시각을 돌려준다.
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
async fn kis_auth_36_a_failed_refresh_leaves_the_old_token_in_use() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("old", clock.after(MARGIN / 2)));
    let issuer = FakeIssuer::new(
        &clock,
        [
            fail(Error::new(ErrorKind::Transport, "연결하지 못했습니다")),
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
        text.contains("WARN") && text.contains("기존 토큰을 계속"),
        "{text}"
    );

    // 다음 시도는 61초 뒤다.
    settle().await;
    assert_eq!(issuer.calls(), 1);
    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&tokens).await, "old");
    settle().await;
    assert_eq!(expose(&tokens).await, "new");
}

#[tokio::test(start_paused = true)]
async fn kis_auth_37_without_a_token_the_last_issue_error_comes_back_at_once() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [fail(bad_secret())]);
    let tokens = isolated(&clock, &store, &issuer);
    tokens.authorization().await.unwrap_err();
    let started = Instant::now();

    for _ in 0..3 {
        let error = tokens.authorization().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Auth);
        assert_eq!(error.broker().unwrap().code(), "EGW00105");
    }

    assert_eq!(started.elapsed(), Duration::ZERO);
    assert_eq!(issuer.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn kis_auth_37_a_token_saved_by_another_process_is_found_during_the_interval() {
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
async fn kis_auth_38_an_issue_limit_rejection_rereads_the_store_once() {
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
async fn kis_auth_38_other_rejections_do_not_reread_the_store() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [fail(bad_secret())]);
    let tokens = isolated(&clock, &store, &issuer);

    tokens.authorization().await.unwrap_err();

    assert_eq!(store.loads(), 1);
}

#[tokio::test(start_paused = true)]
async fn kis_auth_39_dropping_every_client_stops_the_refresh_in_progress() {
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
        "클라이언트가 남아 있는 동안은 계속된다"
    );

    drop(tokens);
    settle().await;

    assert_eq!(issuer.abandoned(), 1);
    assert_eq!(metrics.num_alive_tasks(), idle_tasks);
    assert_eq!(store.held(), None);
    // 상태가 해제됐으므로 같은 이름의 새 클라이언트는 61초를 기다리지 않는다.
    let again = shared(&key, sources(&clock, &store, &issuer));
    assert_eq!(expose(&again).await, "fresh");
}

// ---- 저장소와 제한기 ----

/// 처음 몇 번은 차례를 주지 않고, 받은 요청의 구분을 남기는 제한기.
struct ScriptedLimiter {
    refusals: AtomicUsize,
    classes: Mutex<Vec<RequestClass>>,
}

impl Limiter for ScriptedLimiter {
    fn acquire(&self, class: RequestClass) -> BoxFuture<'_, Result<()>> {
        self.classes.lock().unwrap().push(class);
        let refuse = self
            .refusals
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        Box::pin(async move {
            if refuse {
                Err(Error::new(ErrorKind::RateLimited, "차례가 없습니다"))
            } else {
                Ok(())
            }
        })
    }
}

#[tokio::test(start_paused = true)]
async fn kis_auth_16_an_issue_counts_as_sent_only_after_the_limiter_lets_it_go() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let limiter = Arc::new(ScriptedLimiter {
        refusals: AtomicUsize::new(1),
        classes: Mutex::new(Vec::new()),
    });
    let tokens = Tokens::isolated(Sources {
        limiter: Arc::clone(&limiter) as Arc<dyn Limiter>,
        ..sources(&clock, &store, &issuer)
    });

    let refused = tokens.authorization().await.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::RateLimited);
    assert_eq!(issuer.calls(), 0);

    // 보내지 않은 요청은 발급 간격을 막지 않는다.
    assert_eq!(expose(&tokens).await, "issued");
    assert_eq!(issuer.calls(), 1);
    assert_eq!(
        *limiter.classes.lock().unwrap(),
        [RequestClass::Issue, RequestClass::Issue]
    );
}

#[tokio::test(start_paused = true)]
async fn kis_auth_53_a_store_that_does_not_answer_is_given_up_on() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    store.hang.store(true, Ordering::SeqCst);
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    let started = Instant::now();

    assert_eq!(expose(&tokens).await, "issued");

    // 읽기와 쓰기에서 시간 제한만큼 기다렸다.
    assert_eq!(started.elapsed(), STORE_TIMEOUT * 2);
    assert_eq!((store.loads(), store.saves()), (1, 1));
}

#[tokio::test(start_paused = true)]
async fn kis_auth_57_an_issued_token_is_saved_before_anyone_hears_of_it() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);

    assert_eq!(expose(&tokens).await, "issued");

    // 기다린 쪽이 토큰을 받은 때에는 저장이 이미 끝나 있다.
    assert_eq!(store.held().as_deref(), Some("issued"));
}

#[tokio::test(start_paused = true)]
async fn kis_auth_55_a_stored_token_that_expires_too_far_ahead_is_not_used() {
    let clock = TestClock::new();
    let store = FakeStore::holding(stored("forged", clock.after(DAY * 30)));
    let issuer = FakeIssuer::new(&clock, [token("issued", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);

    assert_eq!(expose(&tokens).await, "issued");
    assert_eq!(store.held().as_deref(), Some("issued"));
}

#[tokio::test(start_paused = true)]
async fn kis_auth_56_a_refresh_task_that_dies_does_not_block_later_requests() {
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

    // 패닉한 요청도 나갔을 수 있으므로 발급 간격은 지킨다.
    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&tokens).await, "issued");
}

// ---- 그 밖 ----

#[tokio::test(start_paused = true)]
async fn kis_auth_5_debug_output_has_no_token() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("eyJ0-secret-token", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    expose(&tokens).await;

    let text = format!("{tokens:?}");

    assert!(!text.contains("eyJ0"), "{text}");
    assert!(!text.contains("app-key"), "{text}");
    assert!(text.contains("kis"), "{text}");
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
        Ok(_) => panic!("런타임 없이 작업을 띄웠다"),
    };

    assert_eq!(error.kind(), ErrorKind::Configuration);
}

async fn header(tokens: &Tokens) -> HeaderValue {
    tokens.authorization().await.unwrap()
}

#[tokio::test(start_paused = true)]
async fn kis_auth_50_a_rejected_token_is_removed_from_memory_and_the_store() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("first", DAY), token("second", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    let rejected = header(&tokens).await;
    assert_eq!(store.held().as_deref(), Some("first"));

    tokens.rejected(&rejected).await;

    assert_eq!(store.held(), None);
    // 발급 간격이 지나면 새 토큰을 발급받는다 (KIS-AUTH-15).
    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&tokens).await, "second");
    assert_eq!(issuer.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn kis_auth_50_a_stored_token_rejected_by_the_broker_is_not_read_back() {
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
async fn kis_auth_50_only_the_rejected_token_is_removed() {
    let clock = TestClock::new();
    let store = Arc::new(FakeStore::default());
    let issuer = FakeIssuer::new(&clock, [token("first", DAY), token("second", DAY)]);
    let tokens = isolated(&clock, &store, &issuer);
    let old = header(&tokens).await;
    tokens.rejected(&old).await;
    tokio::time::advance(ISSUE_INTERVAL).await;
    assert_eq!(expose(&tokens).await, "second");

    // 늦게 도착한 거부는 그사이 받은 새 토큰을 건드리지 않는다.
    tokens.rejected(&old).await;

    assert_eq!(expose(&tokens).await, "second");
    assert_eq!(store.held().as_deref(), Some("second"));
    assert_eq!(issuer.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn kis_auth_50_a_store_that_does_not_answer_does_not_keep_the_token_alive() {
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
