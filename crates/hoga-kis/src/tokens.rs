//! 토큰을 얻고 갱신하는 곳 (KIS-AUTH-15, 20 ~ 26, 30 ~ 39, 50, 53 ~ 58, ADR-0008).
//!
//! 토큰은 메모리, 저장소, 발급의 순서로 찾는다. 저장소를 읽고 발급을 요청하는 일은
//! 별도 작업에서 하므로, 그 일을 시작하게 만든 요청이 버려져도 끝까지 진행된다. 같은
//! 키를 쓰는 클라이언트는 상태를 공유해서, 진행 중인 일은 한 프로세스에 하나뿐이다.

use std::fmt;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, TryLockError, Weak};
use std::time::Duration;

use hoga_core::broker::{Registered, SharedKey, SharedRegistry};
use hoga_core::{BoxFuture, Error, ErrorKind, Result, Secret, StoredToken, TokenKey, TokenStore};
use jiff::Timestamp;
use reqwest::header::HeaderValue;
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::credentials::Keys;
use crate::http::{self, Limiter, RequestClass, TokenSource};
use crate::issue::{ISSUE_LIMITED, latest_expiry};

/// 발급 요청 사이에 두는 간격 (KIS-AUTH-15). 한국투자증권의 제한은 1분에 한 번이다.
pub(crate) const ISSUE_INTERVAL: Duration = Duration::from_secs(61);

/// 갱신 여유의 기본값 (KIS-AUTH-21).
pub(crate) const DEFAULT_REFRESH_MARGIN: Duration = Duration::from_secs(10 * 60);

/// 저장소의 읽기와 쓰기 하나에 허용하는 시간 (KIS-AUTH-53).
pub(crate) const STORE_TIMEOUT: Duration = Duration::from_secs(10);

/// 토큰을 발급받는 곳. 발급 요청을 한 번 보낸다.
pub(crate) trait Issuer: Send + Sync + 'static {
    /// 새 토큰을 발급받는다. 실패해도 다시 보내지 않는다 (KIS-AUTH-14).
    fn issue(&self) -> BoxFuture<'_, Result<StoredToken>>;
}

/// 만료를 판단할 때 쓰는 시계. 테스트에서 시각을 주입한다 (ADR-0015).
pub(crate) trait Clock: Send + Sync + 'static {
    /// 지금 시각.
    fn now(&self) -> Timestamp;
}

/// 시스템 시계.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// 토큰을 얻는 데 필요한 것들. 클라이언트마다 따로 가진다.
pub(crate) struct Sources {
    pub(crate) key: TokenKey,
    pub(crate) store: Arc<dyn TokenStore>,
    pub(crate) issuer: Arc<dyn Issuer>,
    /// 발급 요청이 거치는 제한기. 차례가 올 때까지 기다리는 핸들이어야 한다.
    pub(crate) limiter: Arc<dyn Limiter>,
    pub(crate) clock: Arc<dyn Clock>,
    /// 만료까지 이보다 적게 남으면 갱신을 시작한다.
    pub(crate) refresh_margin: Duration,
}

/// 지금 쓸 수 있는 토큰을 내주는 곳.
///
/// 복제본은 상태를 공유한다. [`shared`](Self::shared)로 만들면 같은 이름으로 만든 다른
/// 것과도 상태를 공유한다.
#[derive(Clone)]
pub(crate) struct Tokens {
    state: Arc<Registered<IssueState>>,
    sources: Arc<Sources>,
}

impl Tokens {
    /// 같은 이름으로 만든 것과 발급 상태를 공유한다 (KIS-AUTH-15, KIS-AUTH-32).
    ///
    /// # Errors
    ///
    /// 같은 이름의 상태를 다른 시크릿으로 만든 클라이언트가 살아 있으면
    /// [`ErrorKind::Configuration`] (KIS-AUTH-58). 섞어 쓰면 한쪽의 요청이 모두
    /// 거부되고, 그쪽의 발급 실패가 다른 쪽의 발급을 1분 동안 막는다.
    pub(crate) fn shared(key: &SharedKey, keys: &Keys, sources: Sources) -> Result<Self> {
        let state = REGISTRY.get_or_insert_with(key, || IssueState::new(keys.app_secret()));
        if state.app_secret.expose() != keys.app_secret() {
            return Err(Error::new(
                ErrorKind::Configuration,
                "같은 앱 키를 다른 시크릿으로 쓰는 클라이언트가 이미 있습니다. 시크릿을 확인하세요",
            ));
        }
        Ok(Self {
            state,
            sources: Arc::new(sources),
        })
    }

    /// 누구와도 상태를 공유하지 않는다.
    #[cfg(test)]
    pub(crate) fn isolated(sources: Sources) -> Self {
        Self {
            state: Registered::unregistered(IssueState::new("")),
            sources: Arc::new(sources),
        }
    }

    /// 지금 쓸 수 있는 토큰의 `Authorization` 헤더 값. 없으면 얻을 때까지 기다린다
    /// (KIS-AUTH-20, 31).
    ///
    /// 토큰이 곧 만료되면 갱신을 시작하되 기다리지 않고 기존 토큰을 돌려준다
    /// (KIS-AUTH-30).
    pub(crate) async fn authorization(&self) -> Result<HeaderValue> {
        let mut done = match self.look()? {
            Look::Usable(header) => return Ok(header),
            Look::Wait(done) => done,
        };
        wait(&mut done).await?;

        let now = self.sources.clock.now();
        let state = self.state.lock();
        state
            .usable(now)
            .map(|current| current.header.clone())
            .ok_or_else(|| Error::new(ErrorKind::Auth, "토큰을 얻었으나 쓰기 전에 만료되었습니다"))
    }

    /// 증권사가 거부한 토큰을 메모리와 저장소에서 지운다 (KIS-AUTH-50).
    ///
    /// 거부된 바로 그 토큰만 지운다. 그사이 다른 토큰이 들어와 있으면 그대로 둔다.
    pub(crate) async fn rejected(&self, authorization: &HeaderValue) {
        {
            let mut state = self.state.lock();
            if state
                .token
                .as_ref()
                .is_some_and(|current| current.header == *authorization)
            {
                state.token = None;
            }
        }
        // 저장소에 남겨 두면 다음 요청이 그 토큰을 다시 읽어 온다.
        let sources = &self.sources;
        match load(sources).await {
            Ok(Some(stored)) => {
                let same = http::bearer(stored.expose_token())
                    .is_ok_and(|header| header == *authorization);
                if same {
                    remove(sources).await;
                }
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(
                    key = %sources.key,
                    kind = ?error.kind(),
                    "거부된 토큰이 저장소에 있는지 확인하지 못했습니다"
                );
            }
        }
    }

    /// 메모리의 토큰을 보고 할 일을 정한다. 기다리지 않는다.
    fn look(&self) -> Result<Look> {
        let now = self.sources.clock.now();
        let mut state = self.state.lock();
        if let Some(current) = state.usable(now) {
            let header = current.header.clone();
            let due = needs_refresh(&current.stored, now, self.sources.refresh_margin);
            if due && !state.refreshing() && state.issue_allowed() {
                // 갱신을 시작하지 못해도 기존 토큰으로 요청은 나간다.
                if let Err(error) = self.start_refresh(&mut state) {
                    tracing::warn!(kind = ?error.kind(), "토큰 갱신을 시작하지 못했습니다");
                }
            }
            return Ok(Look::Usable(header));
        }
        let done = match &state.refresh {
            Some(running) if !running.abort.is_finished() => running.done.clone(),
            // 작업이 없거나, 결과를 알리지 못하고 사라졌다 (KIS-AUTH-56).
            Some(_) | None => self.start_refresh(&mut state)?,
        };
        Ok(Look::Wait(done))
    }

    /// 토큰을 얻는 작업을 띄운다. 이 작업은 띄운 쪽이 버려져도 계속된다 (KIS-AUTH-34).
    fn start_refresh(&self, state: &mut State) -> Result<watch::Receiver<Outcome>> {
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| {
            Error::new(
                ErrorKind::Configuration,
                "tokio 런타임 안에서 호출해야 합니다",
            )
        })?;
        let (sender, receiver) = watch::channel(None);
        let id = state.next_id;
        state.next_id = state.next_id.wrapping_add(1);
        // 작업은 상태를 약한 참조로만 든다. 클라이언트가 모두 해제되면 상태가 해제되고,
        // 상태가 해제되면서 이 작업을 중단시킨다 (KIS-AUTH-39).
        let slot = Slot {
            state: Arc::downgrade(&self.state),
            id,
            released: false,
        };
        let task = runtime.spawn(run(slot, Arc::clone(&self.sources), sender));
        state.refresh = Some(Running {
            id,
            done: receiver.clone(),
            abort: task.abort_handle(),
        });
        Ok(receiver)
    }
}

impl TokenSource for Tokens {
    fn authorization(&self) -> BoxFuture<'_, Result<HeaderValue>> {
        Box::pin(Tokens::authorization(self))
    }

    fn rejected<'a>(&'a self, authorization: &'a HeaderValue) -> BoxFuture<'a, ()> {
        Box::pin(Tokens::rejected(self, authorization))
    }
}

impl fmt::Debug for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.state.lock();
        f.debug_struct("Tokens")
            .field("key", &format_args!("{}", self.sources.key))
            .field(
                "expires_at",
                &state
                    .token
                    .as_ref()
                    .map(|current| current.stored.expires_at()),
            )
            .field("refreshing", &state.refreshing())
            .finish()
    }
}

/// 토큰을 얻는 작업의 결과. 끝나기 전에는 `None`이다.
type Outcome = Option<Result<()>>;

enum Look {
    Usable(HeaderValue),
    Wait(watch::Receiver<Outcome>),
}

/// 이름과 발급 상태를 잇는 등록부 (ADR-0009).
static REGISTRY: LazyLock<SharedRegistry<IssueState>> = LazyLock::new(SharedRegistry::new);

/// 같은 키를 쓰는 클라이언트가 함께 쓰는 상태.
struct IssueState {
    state: Mutex<State>,
    /// 이 상태를 처음 만든 클라이언트의 시크릿 (KIS-AUTH-58).
    app_secret: Secret,
}

struct State {
    /// 메모리의 토큰.
    token: Option<Current>,
    /// 직전 발급 요청.
    last_issue: Option<LastIssue>,
    /// 진행 중인 작업.
    refresh: Option<Running>,
    next_id: u64,
}

/// 메모리의 토큰과, 그것으로 미리 만들어 둔 헤더 값.
///
/// 요청마다 헤더 값을 새로 만들지 않기 위해 둔다. 헤더 값은 가려진 값으로 표시되어
/// 디버그 출력에 나오지 않는다 (ADR-0011).
struct Current {
    stored: StoredToken,
    header: HeaderValue,
}

impl Current {
    fn new(stored: StoredToken) -> Result<Self> {
        let header = http::bearer(stored.expose_token())?;
        Ok(Self { stored, header })
    }
}

struct LastIssue {
    /// 요청을 보낸 때.
    at: Instant,
    /// 그 요청이 실패했다면 그 오류.
    error: Option<Error>,
}

struct Running {
    id: u64,
    done: watch::Receiver<Outcome>,
    abort: AbortHandle,
}

impl IssueState {
    fn new(app_secret: &str) -> Self {
        Self {
            state: Mutex::new(State {
                token: None,
                last_issue: None,
                refresh: None,
                next_id: 0,
            }),
            app_secret: Secret::new(app_secret),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // 상태의 갱신은 매번 한 번에 끝나므로, 잠근 채 패닉한 스레드가 있었어도 그대로
        // 쓸 수 있다.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn try_lock(&self) -> Option<MutexGuard<'_, State>> {
        match self.state.try_lock() {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }
}

impl Drop for IssueState {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        if let Some(running) = state.refresh.take() {
            running.abort.abort();
        }
    }
}

impl State {
    /// 메모리의 토큰이 쓸 수 있는 토큰이면 그것 (KIS-AUTH-21).
    fn usable(&self, now: Timestamp) -> Option<&Current> {
        self.token
            .as_ref()
            .filter(|current| is_usable(&current.stored, now))
    }

    /// 토큰을 얻는 작업이 돌고 있는지.
    fn refreshing(&self) -> bool {
        self.refresh
            .as_ref()
            .is_some_and(|running| !running.abort.is_finished())
    }

    /// 지금 발급 요청을 보낼 수 있는지 (KIS-AUTH-15).
    fn issue_allowed(&self) -> bool {
        self.last_issue
            .as_ref()
            .is_none_or(|last| last.at.elapsed() >= ISSUE_INTERVAL)
    }

    /// 지금 발급 요청을 보낼 수 없으면 그 이유 (KIS-AUTH-15, KIS-AUTH-37).
    fn issue_blocked(&self) -> Option<Error> {
        if self.issue_allowed() {
            return None;
        }
        let last = self.last_issue.as_ref()?;
        Some(last.error.clone().unwrap_or_else(|| {
            Error::new(
                ErrorKind::RateLimited,
                "토큰 발급은 1분에 한 번으로 제한됩니다. 직전 발급 요청 뒤 1분이 지나지 않았습니다",
            )
        }))
    }
}

/// 진행 중인 작업의 자리. 작업이 어떻게 끝나든(패닉, 런타임 종료 포함) 해제될 때 자리를
/// 비운다 (KIS-AUTH-56).
///
/// 작업의 인자로 넘기므로, 작업이 한 번도 실행되지 않고 버려져도 함께 해제된다.
struct Slot {
    state: Weak<Registered<IssueState>>,
    id: u64,
    released: bool,
}

impl Slot {
    /// 자리를 비운다.
    fn release(mut self) {
        if let Some(shared) = self.state.upgrade() {
            clear(&mut shared.lock(), self.id);
        }
        self.released = true;
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        // 작업을 띄우던 쪽이 상태를 잠근 채 이 값을 해제할 수 있으므로 기다리지 않는다.
        // 잠그지 못해 남은 자리는 `look`이 작업이 끝났음을 보고 다시 쓴다.
        if let Some(shared) = self.state.upgrade()
            && let Some(mut state) = shared.try_lock()
        {
            clear(&mut state, self.id);
        }
    }
}

fn clear(state: &mut State, id: u64) {
    if state
        .refresh
        .as_ref()
        .is_some_and(|running| running.id == id)
    {
        state.refresh = None;
    }
}

fn is_usable(token: &StoredToken, now: Timestamp) -> bool {
    token.expires_at() > now
}

/// 만료까지 남은 시간이 갱신 여유보다 짧은지 (KIS-AUTH-21).
fn needs_refresh(token: &StoredToken, now: Timestamp, margin: Duration) -> bool {
    let remaining = token
        .expires_at()
        .as_second()
        .saturating_sub(now.as_second());
    remaining < i64::try_from(margin.as_secs()).unwrap_or(i64::MAX)
}

async fn wait(done: &mut watch::Receiver<Outcome>) -> Result<()> {
    loop {
        if let Some(outcome) = done.borrow_and_update().clone() {
            return outcome;
        }
        if done.changed().await.is_err() {
            return Err(Error::new(
                ErrorKind::Other,
                "토큰을 얻던 작업이 끝나기 전에 중단되었습니다",
            ));
        }
    }
}

/// 토큰을 얻는 작업의 몸체.
async fn run(slot: Slot, sources: Arc<Sources>, sender: watch::Sender<Outcome>) {
    let result = refresh(&slot.state, &sources).await;
    if let Err(error) = &result
        && let Some(shared) = slot.state.upgrade()
        && shared.lock().usable(sources.clock.now()).is_some()
    {
        // 기존 토큰으로 요청은 계속 나간다 (KIS-AUTH-36).
        tracing::warn!(
            key = %sources.key,
            kind = ?error.kind(),
            "토큰 갱신에 실패했습니다. 기존 토큰을 계속 씁니다"
        );
    }
    let outcome = match result {
        Ok(to_save) => {
            // 저장을 마친 뒤에 알린다. 알린 뒤 곧바로 프로세스가 끝나도 토큰이 남게 하기
            // 위해서다. 저장이 느려도 시간 제한까지만 기다린다 (KIS-AUTH-53).
            if let Some(token) = to_save {
                save(&sources, &token).await;
            }
            Ok(())
        }
        Err(error) => Err(error),
    };
    slot.release();
    // 기다리는 쪽이 없어도 된다.
    let _ = sender.send(Some(outcome));
}

/// 저장소를 읽고, 거기서 얻지 못하면 발급을 요청한다 (KIS-AUTH-20, KIS-AUTH-33).
///
/// 새로 발급받아 메모리에 둔 토큰이 있으면 그것을 돌려준다. 저장소에 저장할 토큰이다.
async fn refresh(
    state: &Weak<Registered<IssueState>>,
    sources: &Sources,
) -> Result<Option<StoredToken>> {
    match load(sources).await {
        Ok(Some(stored)) => {
            if adopt(state, sources, stored)? {
                return Ok(None);
            }
        }
        Ok(None) => {}
        // 권한이 너무 넓은 토큰 파일은 무시하고 넘어가지 않는다 (KIS-AUTH-43).
        Err(error) if error.kind() == ErrorKind::Configuration => return Err(error),
        Err(error) => {
            tracing::warn!(
                key = %sources.key,
                kind = ?error.kind(),
                "토큰 저장소를 읽지 못해 토큰이 없는 것으로 봅니다"
            );
        }
    }

    // 막혀 있으면 제한기의 차례를 쓰지 않는다.
    if let Some(error) = upgrade(state)?.lock().issue_blocked() {
        return Err(error);
    }
    // 발급 요청도 호출 제한기를 거친다 (ADR-0009, KIS-AUTH-16).
    sources.limiter.acquire(RequestClass::Issue).await?;
    {
        let shared = upgrade(state)?;
        let mut state = shared.lock();
        if let Some(error) = state.issue_blocked() {
            return Err(error);
        }
        // 차례를 받은 뒤, 보내기 직전에 시각을 남긴다. 성공 여부와 무관하다
        // (KIS-AUTH-15, KIS-AUTH-16).
        state.last_issue = Some(LastIssue {
            at: Instant::now(),
            error: None,
        });
    }

    match sources.issuer.issue().await {
        Ok(issued) => {
            let current = Current::new(issued)?;
            let shared = upgrade(state)?;
            let mut state = shared.lock();
            let same_or_older = state
                .usable(sources.clock.now())
                .is_some_and(|held| current.stored.expires_at() <= held.stored.expires_at());
            // 같은 토큰을 다시 받았으면 저장소도 그대로 둔다 (KIS-AUTH-35).
            if same_or_older {
                return Ok(None);
            }
            let issued = current.stored.clone();
            state.token = Some(current);
            Ok(Some(issued))
        }
        Err(error) => {
            if let Some(last) = upgrade(state)?.lock().last_issue.as_mut() {
                last.error = Some(error.clone());
            }
            // 같은 키를 쓰는 다른 프로세스가 방금 발급받았을 수 있다 (KIS-AUTH-38).
            if is_issue_limited(&error)
                && let Ok(Some(stored)) = load(sources).await
                && adopt(state, sources, stored)?
            {
                return Ok(None);
            }
            Err(error)
        }
    }
}

/// 저장소에서 읽는다. 시간 제한을 넘으면 `Storage` 오류다 (KIS-AUTH-53).
async fn load(sources: &Sources) -> Result<Option<StoredToken>> {
    tokio::time::timeout(STORE_TIMEOUT, sources.store.load(&sources.key))
        .await
        .unwrap_or_else(|_| Err(store_timed_out()))
}

/// 저장소에 쓴다. 실패해도 메모리의 토큰으로 계속한다 (KIS-AUTH-26, KIS-AUTH-53).
async fn save(sources: &Sources, token: &StoredToken) {
    let result = tokio::time::timeout(STORE_TIMEOUT, sources.store.save(&sources.key, token))
        .await
        .unwrap_or_else(|_| Err(store_timed_out()));
    if let Err(error) = result {
        tracing::warn!(
            key = %sources.key,
            kind = ?error.kind(),
            "토큰을 저장하지 못했습니다. 메모리의 토큰으로 계속합니다"
        );
    }
}

/// 저장소에서 지운다. 실패해도 계속한다 (KIS-AUTH-50, KIS-AUTH-53).
async fn remove(sources: &Sources) {
    let result = tokio::time::timeout(STORE_TIMEOUT, sources.store.remove(&sources.key))
        .await
        .unwrap_or_else(|_| Err(store_timed_out()));
    if let Err(error) = result {
        tracing::warn!(
            key = %sources.key,
            kind = ?error.kind(),
            "거부된 토큰을 저장소에서 지우지 못했습니다"
        );
    }
}

fn store_timed_out() -> Error {
    Error::new(
        ErrorKind::Storage,
        "토큰 저장소가 시간 제한 안에 응답하지 않았습니다",
    )
}

/// 저장소에서 읽은 토큰을 메모리에 둘지 정하고, 두었으면 참을 돌려준다.
///
/// 메모리에 쓸 수 있는 토큰이 없으면 쓸 수 있는 토큰은 무엇이든 받는다. 있으면 만료가
/// 더 늦고 갱신 여유보다 많이 남은 토큰만 받는다 (KIS-AUTH-33). 만료 시각이 터무니없이
/// 먼 토큰은 받지 않는다 (KIS-AUTH-55).
fn adopt(
    state: &Weak<Registered<IssueState>>,
    sources: &Sources,
    stored: StoredToken,
) -> Result<bool> {
    let now = sources.clock.now();
    if !is_usable(&stored, now) {
        return Ok(false);
    }
    if stored.expires_at() > latest_expiry(now) {
        tracing::warn!(
            key = %sources.key,
            expires_at = %stored.expires_at(),
            "저장소의 토큰은 만료 시각이 너무 멀어 쓰지 않습니다"
        );
        return Ok(false);
    }
    let Ok(current) = Current::new(stored) else {
        return Ok(false);
    };
    let shared = upgrade(state)?;
    let mut state = shared.lock();
    let take = match state.usable(now) {
        None => true,
        Some(held) => {
            current.stored.expires_at() > held.stored.expires_at()
                && !needs_refresh(&current.stored, now, sources.refresh_margin)
        }
    };
    if take {
        state.token = Some(current);
    }
    Ok(take)
}

fn upgrade(state: &Weak<Registered<IssueState>>) -> Result<Arc<Registered<IssueState>>> {
    state.upgrade().ok_or_else(|| {
        Error::new(
            ErrorKind::Other,
            "토큰을 쓰는 클라이언트가 모두 해제되었습니다",
        )
    })
}

fn is_issue_limited(error: &Error) -> bool {
    error
        .broker()
        .is_some_and(|broker| broker.code() == ISSUE_LIMITED)
}

#[cfg(test)]
mod tests;
