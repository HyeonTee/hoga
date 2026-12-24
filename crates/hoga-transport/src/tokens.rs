//! Obtains and refreshes tokens (TRANSPORT-AUTH-15, 20 to 26, 30 to 39, 50, 53 to 58, ADR-0008).
//!
//! A token is looked for in memory, then in the token store, then by issuance. Reading the
//! store and requesting issuance happen in a separate task, so they run to completion even if
//! the request that started them is dropped. Clients that use the same key share state, so a
//! process has only one such task in progress.

use std::collections::HashMap;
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

use crate::limit::{Limiter, RequestClass};

/// The interval kept between issuance requests (TRANSPORT-AUTH-15). Some brokers refuse a
/// second request within a minute; others return the same token again while it is valid, so
/// asking sooner gains nothing. Either way a request that keeps failing (wrong keys, say) is
/// not repeated every time a caller needs a token.
pub const ISSUE_INTERVAL: Duration = Duration::from_secs(61);

/// The default refresh margin (TRANSPORT-AUTH-21).
pub const DEFAULT_REFRESH_MARGIN: Duration = Duration::from_secs(10 * 60);

/// The time allowed for one read or write of the token store (TRANSPORT-AUTH-53).
pub const STORE_TIMEOUT: Duration = Duration::from_secs(10);

/// The furthest expiry that is trusted for a token: the 24 hours brokers issue tokens for, and
/// one more hour for clock differences (TRANSPORT-AUTH-55).
pub const MAX_TOKEN_LIFETIME: Duration = Duration::from_secs(25 * 60 * 60);

/// The furthest expiry that is trusted for a token received now.
#[must_use]
pub fn latest_expiry(now: Timestamp) -> Timestamp {
    jiff::SignedDuration::try_from(MAX_TOKEN_LIFETIME)
        .ok()
        .and_then(|lifetime| now.checked_add(lifetime).ok())
        .unwrap_or(Timestamp::MAX)
}

/// Supplies the access token to attach to a request.
///
/// It is called for every request, so it accepts dynamic dispatch and the allocation of one
/// future. That lets tests replace the source of tokens, and the cost is negligible next to
/// the round trip of one request (tens of milliseconds).
pub trait TokenSource: Send + Sync + 'static {
    /// The `Authorization` header value built from a token that is usable now. It is redacted
    /// in debug output.
    fn authorization(&self) -> BoxFuture<'_, Result<HeaderValue>>;

    /// Reports that the broker rejected the token in this header value (TRANSPORT-AUTH-50), so
    /// that the token is not handed out again.
    fn rejected<'a>(&'a self, authorization: &'a HeaderValue) -> BoxFuture<'a, ()>;
}

/// Builds the `Authorization` header value from an access token. It is redacted in debug
/// output.
///
/// # Errors
///
/// Returns [`ErrorKind::Decode`] if the token has a character that an HTTP header cannot carry.
pub fn bearer(token: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::try_from(format!("Bearer {token}")).map_err(|_| {
        Error::new(
            ErrorKind::Decode,
            "the access token has a character that is not allowed in an HTTP header",
        )
    })?;
    value.set_sensitive(true);
    Ok(value)
}

/// Issues tokens. It sends one issuance request.
pub trait Issuer: Send + Sync + 'static {
    /// Has a new token issued. A failed request is not resent (TRANSPORT-AUTH-14).
    fn issue(&self) -> BoxFuture<'_, Result<StoredToken>>;
}

/// The clock used to judge expiry. Tests inject the time through it (ADR-0015).
pub trait Clock: Send + Sync + 'static {
    /// The current time.
    fn now(&self) -> Timestamp;
}

/// The system clock.
#[derive(Debug, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// What is needed to obtain a token. Each client has its own.
pub struct Sources {
    /// The key the token is stored under.
    pub key: TokenKey,
    /// Where the token is kept between runs.
    pub store: Arc<dyn TokenStore>,
    /// Sends the issuance request.
    pub issuer: Arc<dyn Issuer>,
    /// The rate limiter issuance requests go through. It must be a handle that waits for its
    /// turn.
    pub limiter: Arc<dyn Limiter>,
    /// The name of the issuance API, as the rate limiter knows it.
    pub issue_api: &'static str,
    /// The clock that expiry is judged by.
    pub clock: Arc<dyn Clock>,
    /// A refresh starts when less than this remains until expiry.
    pub refresh_margin: Duration,
}

/// Hands out a token that is usable now.
///
/// Clones share state. One created with [`shared`](Self::shared) also shares state with others
/// created under the same name.
#[derive(Clone)]
pub struct Tokens {
    state: Arc<Registered<IssueState>>,
    sources: Arc<Sources>,
}

impl Tokens {
    /// Shares issuance state with others created under the same name (TRANSPORT-AUTH-15,
    /// TRANSPORT-AUTH-32).
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Configuration`] if a client that created the state of the same name
    /// with a different app secret is still alive (TRANSPORT-AUTH-58). If the two were mixed, every
    /// request of one side would be rejected, and that side's issuance failures would block the
    /// other side's issuance for a minute.
    pub fn shared(key: &SharedKey, app_secret: &str, sources: Sources) -> Result<Self> {
        let state = REGISTRY.get_or_insert_with(key, || IssueState::resumed(key, app_secret));
        if state.app_secret.expose() != app_secret {
            return Err(Error::new(
                ErrorKind::Configuration,
                "a client already uses the same app key with a different app secret; check the app secret",
            ));
        }
        Ok(Self {
            state,
            sources: Arc::new(sources),
        })
    }

    /// Shares state with nobody. Tests use it to stay apart from each other.
    #[must_use]
    pub fn isolated(sources: Sources) -> Self {
        Self {
            state: Registered::unregistered(IssueState::new("")),
            sources: Arc::new(sources),
        }
    }

    /// The `Authorization` header value of a token that is usable now. If there is none, waits
    /// until one is obtained (TRANSPORT-AUTH-20, 31).
    ///
    /// If the token expires soon, a refresh is started, but the existing token is returned
    /// without waiting (TRANSPORT-AUTH-30).
    pub async fn authorization(&self) -> Result<HeaderValue> {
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
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Auth,
                    "a token was obtained but expired before it could be used",
                )
            })
    }

    /// Removes a token the broker rejected from memory and from the token store (TRANSPORT-AUTH-50).
    ///
    /// Only the very token that was rejected is removed. If another token has arrived in the
    /// meantime, it is left alone.
    pub async fn rejected(&self, authorization: &HeaderValue) {
        {
            let mut state = self.state.lock();
            if state
                .token
                .as_ref()
                .is_some_and(|current| current.header == *authorization)
            {
                state.token = None;
            }
            // A refresh that reads the store before the removal below lands must not take the
            // token back (TRANSPORT-AUTH-60).
            state.rejected = Some(authorization.clone());
        }
        // If it stayed in the store, the next request would read that token back.
        let sources = &self.sources;
        match load(sources).await {
            Ok(Some(stored)) => {
                let same =
                    bearer(stored.expose_token()).is_ok_and(|header| header == *authorization);
                if same {
                    remove(sources).await;
                }
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(
                    key = %sources.key,
                    kind = ?error.kind(),
                    "could not check whether the rejected token is in the token store"
                );
            }
        }
    }

    /// Looks at the token in memory and decides what to do. It does not wait.
    fn look(&self) -> Result<Look> {
        let now = self.sources.clock.now();
        let mut state = self.state.lock();
        if let Some(current) = state.usable(now) {
            let header = current.header.clone();
            let due = needs_refresh(&current.stored, now, self.sources.refresh_margin);
            if due && !state.refreshing() && state.issue_allowed() && state.retry_allowed() {
                // Even if the refresh cannot start, the request goes out with the existing token.
                if let Err(error) = self.start_refresh(&mut state) {
                    tracing::warn!(kind = ?error.kind(), "could not start the token refresh");
                }
            }
            return Ok(Look::Usable(header));
        }
        let done = match &state.refresh {
            Some(running) if !running.abort.is_finished() => running.done.clone(),
            // There is no task, or it vanished without reporting a result (TRANSPORT-AUTH-56).
            Some(_) | None => self.start_refresh(&mut state)?,
        };
        Ok(Look::Wait(done))
    }

    /// Spawns the task that obtains a token. The task continues even if its spawner is dropped
    /// (TRANSPORT-AUTH-34).
    fn start_refresh(&self, state: &mut State) -> Result<watch::Receiver<Outcome>> {
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| {
            Error::new(
                ErrorKind::Configuration,
                "must be called from within a tokio runtime",
            )
        })?;
        let (sender, receiver) = watch::channel(None);
        let id = state.next_id;
        state.next_id = state.next_id.wrapping_add(1);
        // The task holds the state only weakly. When every client has been dropped the state is
        // dropped, and dropping the state aborts this task (TRANSPORT-AUTH-39).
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

/// The result of the task that obtains a token. It is `None` until the task finishes.
type Outcome = Option<Result<()>>;

enum Look {
    Usable(HeaderValue),
    Wait(watch::Receiver<Outcome>),
}

/// The registry that maps names to issuance state (ADR-0009).
static REGISTRY: LazyLock<SharedRegistry<IssueState>> = LazyLock::new(SharedRegistry::new);

/// The most recent issuance request of each name whose state has been dropped (TRANSPORT-AUTH-59).
///
/// The issuance interval belongs to the key, not to the clients that happen to be alive. Without
/// this, a `build()` that fails and is called again would send an issuance request every time.
/// An entry is taken back by the next state of the same name. Entries whose interval has passed
/// are discarded once the map holds [`RECENT_ISSUES_KEPT`] names.
static RECENT_ISSUES: LazyLock<Mutex<HashMap<SharedKey, LastIssue>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The number of names [`RECENT_ISSUES`] holds before it discards the entries whose interval has
/// passed. A program uses a handful of keys, so this is not reached in practice.
const RECENT_ISSUES_KEPT: usize = 1024;

fn recent_issues() -> MutexGuard<'static, HashMap<SharedKey, LastIssue>> {
    // Inserting and removing an entry each complete in one step, so the contents are still
    // usable even if a thread panicked while holding the lock.
    RECENT_ISSUES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The state shared by clients that use the same key.
struct IssueState {
    state: Mutex<State>,
    /// The app secret of the client that first created this state (TRANSPORT-AUTH-58).
    app_secret: Secret,
    /// The name this state is shared under. `None` for a state shared with nobody.
    name: Option<SharedKey>,
}

struct State {
    /// The token in memory.
    token: Option<Current>,
    /// The most recent issuance request.
    last_issue: Option<LastIssue>,
    /// When the last refresh failed, for whatever reason. Cleared by a refresh that succeeds
    /// (TRANSPORT-AUTH-61).
    refresh_failed: Option<Instant>,
    /// The header of the token the broker rejected most recently (TRANSPORT-AUTH-60).
    rejected: Option<HeaderValue>,
    /// The task in progress.
    refresh: Option<Running>,
    next_id: u64,
}

/// The token in memory, with the header value built from it in advance.
///
/// It exists so that the header value is not rebuilt for every request. The header value is
/// marked sensitive and does not appear in debug output (ADR-0011).
struct Current {
    stored: StoredToken,
    header: HeaderValue,
}

impl Current {
    fn new(stored: StoredToken) -> Result<Self> {
        let header = bearer(stored.expose_token())?;
        Ok(Self { stored, header })
    }
}

struct LastIssue {
    /// When the request was sent.
    at: Instant,
    /// The error, if that request failed.
    error: Option<Error>,
}

struct Running {
    id: u64,
    done: watch::Receiver<Outcome>,
    abort: AbortHandle,
}

impl LastIssue {
    /// Whether the issuance interval has not passed yet (TRANSPORT-AUTH-15).
    fn blocks(&self) -> bool {
        self.at.elapsed() < ISSUE_INTERVAL
    }
}

impl IssueState {
    fn new(app_secret: &str) -> Self {
        Self {
            state: Mutex::new(State {
                token: None,
                last_issue: None,
                refresh_failed: None,
                rejected: None,
                refresh: None,
                next_id: 0,
            }),
            app_secret: Secret::new(app_secret),
            name: None,
        }
    }

    /// The state of a name, continuing the issuance interval of the state that had this name
    /// before (TRANSPORT-AUTH-59).
    fn resumed(name: &SharedKey, app_secret: &str) -> Self {
        let mut fresh = Self::new(app_secret);
        let last_issue = {
            let mut recent = recent_issues();
            recent.remove(name).filter(LastIssue::blocks)
        };
        fresh
            .state
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .last_issue = last_issue;
        fresh.name = Some(name.clone());
        fresh
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // Every update of the state completes in one step, so the state is still usable even if
        // a thread panicked while holding the lock.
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
        // The issuance interval outlives the clients (TRANSPORT-AUTH-59).
        if let Some(name) = self.name.take()
            && let Some(last) = state.last_issue.take()
            && last.blocks()
        {
            let mut recent = recent_issues();
            // Names that never come back would otherwise stay forever.
            if recent.len() >= RECENT_ISSUES_KEPT {
                recent.retain(|_, last| last.blocks());
            }
            recent.insert(name, last);
        }
    }
}

impl State {
    /// The token in memory, if it is usable (TRANSPORT-AUTH-21).
    fn usable(&self, now: Timestamp) -> Option<&Current> {
        self.token
            .as_ref()
            .filter(|current| is_usable(&current.stored, now))
    }

    /// Whether the task that obtains a token is running.
    fn refreshing(&self) -> bool {
        self.refresh
            .as_ref()
            .is_some_and(|running| !running.abort.is_finished())
    }

    /// Whether an issuance request may be sent now (TRANSPORT-AUTH-15).
    fn issue_allowed(&self) -> bool {
        self.last_issue.as_ref().is_none_or(|last| !last.blocks())
    }

    /// Whether enough time has passed since a failed refresh to try one in the background
    /// again (TRANSPORT-AUTH-61).
    fn retry_allowed(&self) -> bool {
        self.refresh_failed
            .is_none_or(|at| at.elapsed() >= ISSUE_INTERVAL)
    }

    /// The reason, if an issuance request may not be sent now (TRANSPORT-AUTH-15, TRANSPORT-AUTH-37).
    fn issue_blocked(&self) -> Option<Error> {
        if self.issue_allowed() {
            return None;
        }
        let last = self.last_issue.as_ref()?;
        Some(last.error.clone().unwrap_or_else(|| {
            Error::new(
                ErrorKind::RateLimited,
                "a token issuance request was sent under a minute ago; the next one waits for the interval",
            )
        }))
    }
}

/// The slot of the task in progress. However the task ends (including a panic or runtime
/// shutdown), the slot is vacated when this value is dropped (TRANSPORT-AUTH-56).
///
/// It is passed to the task as an argument, so it is dropped with the task even if the task is
/// discarded without ever running.
struct Slot {
    state: Weak<Registered<IssueState>>,
    id: u64,
    released: bool,
}

impl Slot {
    /// Vacates the slot.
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
        // The spawner may drop this value while holding the state lock, so do not wait for it.
        // A slot left behind because the lock was unavailable is reused by `look`, which sees
        // that the task has finished.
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

/// Whether the time left until expiry is shorter than the refresh margin (TRANSPORT-AUTH-21).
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
                "the task obtaining a token was aborted before it finished",
            ));
        }
    }
}

/// The body of the task that obtains a token.
async fn run(slot: Slot, sources: Arc<Sources>, sender: watch::Sender<Outcome>) {
    let result = refresh(&slot.state, &sources).await;
    if let Some(shared) = slot.state.upgrade() {
        shared.lock().refresh_failed = result.is_err().then(Instant::now);
    }
    if let Err(error) = &result
        && let Some(shared) = slot.state.upgrade()
        && shared.lock().usable(sources.clock.now()).is_some()
    {
        // Requests keep going out with the existing token (TRANSPORT-AUTH-36).
        tracing::warn!(
            key = %sources.key,
            kind = ?error.kind(),
            "token refresh failed; still using the existing token"
        );
    }
    let outcome = match result {
        Ok(to_save) => {
            // Report only after saving, so that the token survives even if the process exits
            // right after the report. A slow save is waited for only up to the timeout
            // (TRANSPORT-AUTH-53).
            if let Some(token) = to_save {
                save(&sources, &token).await;
            }
            Ok(())
        }
        Err(error) => Err(error),
    };
    slot.release();
    // It is fine if nobody is waiting.
    let _ = sender.send(Some(outcome));
}

/// Reads the token store and, if that yields no token, requests issuance (TRANSPORT-AUTH-20,
/// TRANSPORT-AUTH-33).
///
/// Returns the token if one was newly issued and put in memory. That is the token to save to
/// the store.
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
        // A token file with permissions that are too broad is not skipped over (TRANSPORT-AUTH-24).
        Err(error) if error.kind() == ErrorKind::Configuration => return Err(error),
        Err(error) => {
            tracing::warn!(
                key = %sources.key,
                kind = ?error.kind(),
                "could not read the token store; treating it as having no token"
            );
        }
    }

    // When issuance is blocked, do not use up a turn of the rate limiter.
    if let Some(error) = upgrade(state)?.lock().issue_blocked() {
        return Err(error);
    }
    // Issuance requests go through the rate limiter too (ADR-0009, TRANSPORT-AUTH-16).
    sources
        .limiter
        .acquire(RequestClass::Issue, sources.issue_api)
        .await?;
    {
        let shared = upgrade(state)?;
        let mut state = shared.lock();
        if let Some(error) = state.issue_blocked() {
            return Err(error);
        }
        // Record the time after getting a turn, right before sending, whether or not the
        // request succeeds (TRANSPORT-AUTH-15, TRANSPORT-AUTH-16).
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
            // If the same token came back, the store is left alone too (TRANSPORT-AUTH-35).
            if same_or_older {
                return Ok(None);
            }
            let issued = current.stored.clone();
            state.token = Some(current);
            Ok(Some(issued))
        }
        Err(error) => {
            {
                let shared = upgrade(state)?;
                let mut state = shared.lock();
                if error.is_connect() {
                    // No connection was made, so nothing was sent and the interval does not
                    // start (TRANSPORT-AUTH-62).
                    state.last_issue = None;
                } else if let Some(last) = state.last_issue.as_mut() {
                    last.error = Some(error.clone());
                }
            }
            // Another process using the same key may have just had one issued (TRANSPORT-AUTH-38).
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

/// Reads from the token store. Exceeding the timeout is a `Storage` error (TRANSPORT-AUTH-53).
async fn load(sources: &Sources) -> Result<Option<StoredToken>> {
    tokio::time::timeout(STORE_TIMEOUT, sources.store.load(&sources.key))
        .await
        .unwrap_or_else(|_| Err(store_timed_out()))
}

/// Writes to the token store. On failure, work continues with the token in memory
/// (TRANSPORT-AUTH-26, TRANSPORT-AUTH-53).
async fn save(sources: &Sources, token: &StoredToken) {
    let result = tokio::time::timeout(STORE_TIMEOUT, sources.store.save(&sources.key, token))
        .await
        .unwrap_or_else(|_| Err(store_timed_out()));
    if let Err(error) = result {
        tracing::warn!(
            key = %sources.key,
            kind = ?error.kind(),
            "could not save the token; continuing with the token in memory"
        );
    }
}

/// Removes from the token store. On failure, work continues (TRANSPORT-AUTH-50, TRANSPORT-AUTH-53).
async fn remove(sources: &Sources) {
    let result = tokio::time::timeout(STORE_TIMEOUT, sources.store.remove(&sources.key))
        .await
        .unwrap_or_else(|_| Err(store_timed_out()));
    if let Err(error) = result {
        tracing::warn!(
            key = %sources.key,
            kind = ?error.kind(),
            "could not remove the rejected token from the token store"
        );
    }
}

fn store_timed_out() -> Error {
    Error::new(
        ErrorKind::Storage,
        "the token store did not respond within the timeout",
    )
}

/// Decides whether to put a token read from the store into memory, and returns true if it did.
///
/// If memory has no usable token, any usable token is taken. If it has one, only a token that
/// expires later and has more than the refresh margin left is taken (TRANSPORT-AUTH-33). A token
/// with an absurdly distant expiry is not taken (TRANSPORT-AUTH-55), and neither is the token the
/// broker rejected most recently (TRANSPORT-AUTH-60).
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
            "the token in the store expires too far in the future; not using it"
        );
        return Ok(false);
    }
    let Ok(current) = Current::new(stored) else {
        return Ok(false);
    };
    let shared = upgrade(state)?;
    let mut state = shared.lock();
    // The store may still hold a token the broker has rejected (TRANSPORT-AUTH-60).
    if state.rejected.as_ref() == Some(&current.header) {
        return Ok(false);
    }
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
            "every client that uses the token has been dropped",
        )
    })
}

/// Whether the broker refused issuance because of its rate limit (TRANSPORT-AUTH-38).
fn is_issue_limited(error: &Error) -> bool {
    error.kind() == ErrorKind::RateLimited && error.broker().is_some()
}

#[cfg(test)]
mod tests;
