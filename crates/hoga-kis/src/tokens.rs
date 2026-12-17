//! 토큰을 얻고 갱신하는 곳 (KIS-AUTH-15, 20 ~ 26, 30 ~ 39, ADR-0008).
//!
//! 토큰은 메모리, 저장소, 발급의 순서로 찾는다. 저장소를 읽고 발급을 요청하는 일은
//! 별도 작업에서 하므로, 그 일을 시작하게 만든 요청이 버려져도 끝까지 진행된다. 같은
//! 키를 쓰는 클라이언트는 상태를 공유해서, 진행 중인 일은 한 프로세스에 하나뿐이다.

use std::fmt;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use hoga_core::{
    BoxFuture, Error, ErrorKind, Result, Secret, SharedKey, SharedRegistry, StoredToken, TokenKey,
    TokenStore,
};
use jiff::Timestamp;
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::http::TokenSource;

/// 발급 요청 사이에 두는 간격 (KIS-AUTH-15). 한국투자증권의 제한은 1분에 한 번이다.
pub(crate) const ISSUE_INTERVAL: Duration = Duration::from_secs(61);

/// 갱신 여유의 기본값 (KIS-AUTH-21).
pub(crate) const DEFAULT_REFRESH_MARGIN: Duration = Duration::from_secs(10 * 60);

/// 한국투자증권이 발급 제한으로 거부할 때의 코드.
const ISSUE_LIMITED: &str = "EGW00133";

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
    state: Arc<IssueState>,
    sources: Arc<Sources>,
}

impl Tokens {
    /// 같은 이름으로 만든 것과 발급 상태를 공유한다 (KIS-AUTH-15, KIS-AUTH-32).
    pub(crate) fn shared(key: SharedKey, sources: Sources) -> Self {
        let state = REGISTRY.get_or_insert_with(&key, || IssueState::new(Some(key.clone())));
        Self {
            state,
            sources: Arc::new(sources),
        }
    }

    /// 누구와도 상태를 공유하지 않는다. 테스트에 쓴다.
    pub(crate) fn isolated(sources: Sources) -> Self {
        Self {
            state: Arc::new(IssueState::new(None)),
            sources: Arc::new(sources),
        }
    }

    /// 지금 쓸 수 있는 토큰을 돌려준다. 없으면 얻을 때까지 기다린다 (KIS-AUTH-20, 31).
    ///
    /// 토큰이 곧 만료되면 갱신을 시작하되 기다리지 않고 기존 토큰을 돌려준다
    /// (KIS-AUTH-30).
    pub(crate) async fn token(&self) -> Result<Secret> {
        let mut done = match self.look()? {
            Look::Usable(token) => return Ok(token),
            Look::Wait(done) => done,
        };
        wait(&mut done).await?;

        let now = self.sources.clock.now();
        let state = self.state.lock();
        state
            .usable(now)
            .map(secret_of)
            .ok_or_else(|| Error::new(ErrorKind::Auth, "토큰을 얻었으나 쓰기 전에 만료되었습니다"))
    }

    /// 메모리의 토큰을 보고 할 일을 정한다. 기다리지 않는다.
    fn look(&self) -> Result<Look> {
        let now = self.sources.clock.now();
        let mut state = self.state.lock();
        if let Some(token) = state.usable(now) {
            let secret = secret_of(token);
            let due = needs_refresh(token, now, self.sources.refresh_margin);
            if due && state.refresh.is_none() && state.issue_blocked().is_none() {
                // 갱신을 시작하지 못해도 기존 토큰으로 요청은 나간다.
                if let Err(error) = self.start_refresh(&mut state) {
                    tracing::warn!(kind = ?error.kind(), "토큰 갱신을 시작하지 못했습니다");
                }
            }
            return Ok(Look::Usable(secret));
        }
        let done = match &state.refresh {
            Some(running) => running.done.clone(),
            None => self.start_refresh(&mut state)?,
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
        let task = runtime.spawn(run(
            Arc::downgrade(&self.state),
            Arc::clone(&self.sources),
            sender,
            id,
        ));
        state.refresh = Some(Running {
            id,
            done: receiver.clone(),
            abort: task.abort_handle(),
        });
        Ok(receiver)
    }
}

impl TokenSource for Tokens {
    fn token(&self) -> BoxFuture<'_, Result<Secret>> {
        Box::pin(Tokens::token(self))
    }
}

impl fmt::Debug for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.state.lock();
        f.debug_struct("Tokens")
            .field("key", &format_args!("{}", self.sources.key))
            .field(
                "expires_at",
                &state.token.as_ref().map(StoredToken::expires_at),
            )
            .field("refreshing", &state.refresh.is_some())
            .finish()
    }
}

/// 토큰을 얻는 작업의 결과. 끝나기 전에는 `None`이다.
type Outcome = Option<Result<()>>;

enum Look {
    Usable(Secret),
    Wait(watch::Receiver<Outcome>),
}

/// 이름과 발급 상태를 잇는 등록부 (ADR-0009).
static REGISTRY: LazyLock<SharedRegistry<IssueState>> = LazyLock::new(SharedRegistry::new);

/// 같은 키를 쓰는 클라이언트가 함께 쓰는 상태.
struct IssueState {
    state: Mutex<State>,
    /// 등록부에 들어 있으면 그 이름.
    key: Option<SharedKey>,
}

struct State {
    /// 메모리의 토큰.
    token: Option<StoredToken>,
    /// 직전 발급 요청.
    last_issue: Option<LastIssue>,
    /// 진행 중인 작업.
    refresh: Option<Running>,
    next_id: u64,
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
    fn new(key: Option<SharedKey>) -> Self {
        Self {
            state: Mutex::new(State {
                token: None,
                last_issue: None,
                refresh: None,
                next_id: 0,
            }),
            key,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // 상태의 갱신은 매번 한 번에 끝나므로, 잠근 채 패닉한 스레드가 있었어도 그대로
        // 쓸 수 있다.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for IssueState {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(PoisonError::into_inner);
        if let Some(running) = state.refresh.take() {
            running.abort.abort();
        }
        if let Some(key) = &self.key {
            REGISTRY.forget(key);
        }
    }
}

impl State {
    /// 메모리의 토큰이 쓸 수 있는 토큰이면 그것 (KIS-AUTH-21).
    fn usable(&self, now: Timestamp) -> Option<&StoredToken> {
        self.token.as_ref().filter(|token| is_usable(token, now))
    }

    /// 지금 발급 요청을 보낼 수 없으면 그 이유 (KIS-AUTH-15, KIS-AUTH-37).
    fn issue_blocked(&self) -> Option<Error> {
        let last = self.last_issue.as_ref()?;
        if last.at.elapsed() >= ISSUE_INTERVAL {
            return None;
        }
        Some(last.error.clone().unwrap_or_else(|| {
            Error::new(
                ErrorKind::RateLimited,
                "토큰 발급은 1분에 한 번으로 제한됩니다. 직전 발급 요청 뒤 1분이 지나지 않았습니다",
            )
        }))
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

fn secret_of(token: &StoredToken) -> Secret {
    Secret::new(token.expose_token())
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
async fn run(
    state: Weak<IssueState>,
    sources: Arc<Sources>,
    sender: watch::Sender<Outcome>,
    id: u64,
) {
    let result = refresh(&state, &sources).await;
    if let Some(shared) = state.upgrade() {
        let mut state = shared.lock();
        if state
            .refresh
            .as_ref()
            .is_some_and(|running| running.id == id)
        {
            state.refresh = None;
        }
        if let Err(error) = &result
            && state.usable(sources.clock.now()).is_some()
        {
            // 기존 토큰으로 요청은 계속 나간다 (KIS-AUTH-36).
            tracing::warn!(
                key = %sources.key,
                kind = ?error.kind(),
                "토큰 갱신에 실패했습니다. 기존 토큰을 계속 씁니다"
            );
        }
    }
    // 기다리는 쪽이 없어도 된다.
    let _ = sender.send(Some(result));
}

/// 저장소를 읽고, 거기서 얻지 못하면 발급을 요청한다 (KIS-AUTH-20, KIS-AUTH-33).
async fn refresh(state: &Weak<IssueState>, sources: &Sources) -> Result<()> {
    match sources.store.load(&sources.key).await {
        Ok(Some(stored)) => {
            if adopt(state, sources, stored)? {
                return Ok(());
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

    {
        let shared = upgrade(state)?;
        let mut state = shared.lock();
        if let Some(error) = state.issue_blocked() {
            return Err(error);
        }
        // 성공 여부와 무관하게 보낸 시각을 남긴다 (KIS-AUTH-15).
        state.last_issue = Some(LastIssue {
            at: Instant::now(),
            error: None,
        });
    }

    match sources.issuer.issue().await {
        Ok(issued) => {
            let changed = {
                let shared = upgrade(state)?;
                let mut state = shared.lock();
                let same_or_older = state
                    .usable(sources.clock.now())
                    .is_some_and(|current| issued.expires_at() <= current.expires_at());
                if !same_or_older {
                    state.token = Some(issued.clone());
                }
                !same_or_older
            };
            // 같은 토큰을 다시 받았으면 저장소도 그대로 둔다 (KIS-AUTH-35).
            if changed && let Err(error) = sources.store.save(&sources.key, &issued).await {
                tracing::warn!(
                    key = %sources.key,
                    kind = ?error.kind(),
                    "토큰을 저장하지 못했습니다. 메모리의 토큰으로 계속합니다"
                );
            }
            Ok(())
        }
        Err(error) => {
            {
                let shared = upgrade(state)?;
                let mut state = shared.lock();
                if let Some(last) = state.last_issue.as_mut() {
                    last.error = Some(error.clone());
                }
            }
            // 같은 키를 쓰는 다른 프로세스가 방금 발급받았을 수 있다 (KIS-AUTH-38).
            if is_issue_limited(&error)
                && let Ok(Some(stored)) = sources.store.load(&sources.key).await
                && adopt(state, sources, stored)?
            {
                return Ok(());
            }
            Err(error)
        }
    }
}

/// 저장소에서 읽은 토큰을 메모리에 둘지 정하고, 두었으면 참을 돌려준다.
///
/// 메모리에 쓸 수 있는 토큰이 없으면 쓸 수 있는 토큰은 무엇이든 받는다. 있으면 만료가
/// 더 늦고 갱신 여유보다 많이 남은 토큰만 받는다 (KIS-AUTH-33).
fn adopt(state: &Weak<IssueState>, sources: &Sources, stored: StoredToken) -> Result<bool> {
    let now = sources.clock.now();
    if !is_usable(&stored, now) {
        return Ok(false);
    }
    let shared = upgrade(state)?;
    let mut state = shared.lock();
    let take = match state.usable(now) {
        None => true,
        Some(current) => {
            stored.expires_at() > current.expires_at()
                && !needs_refresh(&stored, now, sources.refresh_margin)
        }
    };
    if take {
        state.token = Some(stored);
    }
    Ok(take)
}

fn upgrade(state: &Weak<IssueState>) -> Result<Arc<IssueState>> {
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
