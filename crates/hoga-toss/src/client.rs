//! The client and its builder (`docs/spec/toss-client.md`, ADR-0006, ADR-0022).

use std::fmt;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hoga_core::broker::SharedKey;
use hoga_core::{
    Error, ErrorKind, FileTokenStore, LiveMode, LiveReadOnly, LiveTrading, MemoryTokenStore,
    OrdersAllowed, RateLimiter, Result, RetryPolicy, TokenKey, TokenStore, WhenLimited,
};
use hoga_transport::tokens::{Clock, DEFAULT_REFRESH_MARGIN, Sources, SystemClock, Tokens};

use crate::credentials::{Credentials, Keys};
use crate::http::{
    BaseUrl, Group, GroupLimiters, HttpConfig, Mutation, Query, Raw, Request, Transport,
};
use crate::issue::{HttpIssuer, ISSUE_GROUP};

/// The upper bound of the refresh margin (TOSS-CLIENT-14). A token lives for 24 hours, and
/// issuing a new one invalidates the one in use, so a margin that is a large part of the
/// lifetime would only cut requests off more often.
const MAX_REFRESH_MARGIN: Duration = Duration::from_secs(6 * 60 * 60);

/// The Toss Securities client.
///
/// The type parameter `M` is the mode. [`LiveReadOnly`] is live with queries only, and
/// [`LiveTrading`] is live with orders allowed. Toss Securities has no paper trading server,
/// so there is no paper mode: every client reaches real accounts. The mode is chosen in the
/// [`builder`](Toss::builder) and cannot be raised once the client exists.
///
/// `Toss` without a mode is `Toss<LiveReadOnly>`. Code that works in either mode takes the mode as
/// a type parameter bound by [`LiveMode`].
///
/// ```
/// use hoga_toss::{LiveMode, Toss};
///
/// fn describe<M: LiveMode>(toss: &Toss<M>) -> String {
///     format!("{toss:?}")
/// }
/// ```
///
/// Clones share the connections, token and rate limiters with the original. When every clone
/// has been dropped, the connections close and any token refresh in progress ends.
///
/// ```no_run
/// use hoga_toss::Toss;
///
/// # async fn run() -> hoga_toss::Result<()> {
/// // The type is Toss<LiveReadOnly>: it can look, and cannot place orders.
/// let toss = Toss::builder()
///     .live()
///     .credentials_from_env()?
///     .token_cache_dir(".hoga")?
///     .build()
///     .await?;
/// # Ok(())
/// # }
/// ```
///
/// A paper trading client cannot be named (TOSS-CLIENT-4).
///
/// ```compile_fail
/// fn paper(toss: &hoga_toss::Toss<hoga_core::Paper>) {}
/// ```
///
/// ```
/// fn live(toss: &hoga_toss::Toss<hoga_toss::LiveReadOnly>) {}
/// ```
pub struct Toss<M: LiveMode = LiveReadOnly> {
    inner: Arc<Inner>,
    mode: PhantomData<fn() -> M>,
}

struct Inner {
    transport: Transport,
    tokens: Tokens,
    token_key: TokenKey,
    base_url: BaseUrl,
    /// What the realtime connection needs from this client.
    realtime: Arc<crate::realtime::Seed>,
}

impl Toss<LiveReadOnly> {
    /// Creates a builder. It has no mode yet.
    ///
    /// `build()` can be called only after the mode (TOSS-CLIENT-1), the credentials
    /// (TOSS-CLIENT-10) and the way the token is stored (TOSS-CLIENT-11, TOSS-AUTH-48) have
    /// been set. A program cannot reach the live server without the word `live` in its code.
    ///
    /// ```compile_fail
    /// # use hoga_toss::{Credentials, Toss};
    /// # async fn run() -> hoga_toss::Result<()> {
    /// // No mode was chosen, so there is nothing to give credentials to.
    /// let credentials = Credentials::live("id", "secret")?;
    /// let toss = Toss::builder().credentials(credentials).token_in_memory().build().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use hoga_toss::{Credentials, Toss};
    /// # async fn run() -> hoga_toss::Result<()> {
    /// // No token store was chosen.
    /// let credentials = Credentials::live("id", "secret")?;
    /// let toss = Toss::builder().live().credentials(credentials).build().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use hoga_toss::Toss;
    /// # async fn run() -> hoga_toss::Result<()> {
    /// // No credentials were given.
    /// let toss = Toss::builder().live().token_in_memory().build().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// With all three set, it compiles.
    ///
    /// ```no_run
    /// # use hoga_toss::{Credentials, Toss};
    /// # async fn run() -> hoga_toss::Result<()> {
    /// let credentials = Credentials::live("id", "secret")?;
    /// let toss = Toss::builder().live().credentials(credentials).token_in_memory().build().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn builder() -> TossBuilder<NoMode, NoCredentials, NoTokenStore> {
        TossBuilder {
            settings: Settings::default(),
            credentials: NoCredentials,
            store: NoTokenStore,
            mode: PhantomData,
        }
    }
}

impl Toss<LiveTrading> {
    /// Lowers this to a client without order permission. The connections, token and rate
    /// limiters are shared, and no request is sent.
    ///
    /// Pass it to code that has no need to place orders, such as collecting quotes or
    /// rendering a display, so that the type narrows which code can place orders. There is no
    /// conversion in the other direction.
    ///
    /// ```no_run
    /// use hoga_toss::{LiveReadOnly, LiveTrading, Toss};
    ///
    /// fn viewer(trader: &Toss<LiveTrading>) -> Toss<LiveReadOnly> {
    ///     trader.read_only()
    /// }
    /// ```
    ///
    /// A read-only client has no such method (TOSS-CLIENT-7).
    ///
    /// ```compile_fail
    /// use hoga_toss::{LiveReadOnly, Toss};
    ///
    /// fn viewer(viewer: &Toss<LiveReadOnly>) -> Toss<LiveReadOnly> {
    ///     viewer.read_only()
    /// }
    /// ```
    #[must_use]
    pub fn read_only(&self) -> Toss<LiveReadOnly> {
        Toss {
            inner: Arc::clone(&self.inner),
            mode: PhantomData,
        }
    }
}

impl<M: LiveMode> Toss<M> {
    /// What the realtime connection needs from this client.
    pub(crate) fn realtime_seed(&self) -> Arc<crate::realtime::Seed> {
        Arc::clone(&self.inner.realtime)
    }

    /// Sends a query. The modules that implement features use it.
    pub(crate) async fn query(&self, request: Request<Query>) -> Result<Raw> {
        self.inner.transport.query(request).await
    }
}

impl<M: OrdersAllowed + LiveMode> Toss<M> {
    /// Sends an order, amend or cancel request. It exists only in the mode that allows
    /// orders, so code that calls it on a read-only client does not compile (TOSS-CLIENT-6).
    pub(crate) async fn mutate(&self, request: Request<Mutation>) -> Result<Raw> {
        self.inner.transport.mutate(request).await
    }
}

impl<M: LiveMode> Clone for Toss<M> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            mode: PhantomData,
        }
    }
}

impl<M: LiveMode> fmt::Debug for Toss<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Toss")
            .field("mode", &M::NAME)
            .field("base_url", &self.inner.base_url.as_str())
            .field("tokens", &self.inner.tokens)
            .finish()
    }
}

/// Marker for a builder whose mode has not been chosen yet.
#[derive(Debug, Clone, Copy)]
pub struct NoMode;

/// Marker for a builder that has no credentials yet.
#[derive(Debug, Clone, Copy)]
pub struct NoCredentials;

/// Marker for a builder that has credentials.
pub struct HasCredentials(Keys);

/// Marker for a builder whose token store has not been chosen yet.
#[derive(Debug, Clone, Copy)]
pub struct NoTokenStore;

/// Marker for a builder whose token store has been chosen.
pub struct HasTokenStore(Arc<dyn TokenStore>);

impl fmt::Debug for HasCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HasCredentials")
    }
}

impl fmt::Debug for HasTokenStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HasTokenStore")
    }
}

/// Settings taken without checking their values. `build()` checks them (TOSS-CLIENT-14).
#[derive(Clone, Default)]
struct Settings {
    base_url: Option<String>,
    connect_timeout: Option<Duration>,
    request_timeout: Option<Duration>,
    retry: Option<RetryPolicy>,
    when_limited: WhenLimited,
    rate_limiter: Option<RateLimiter>,
    token_refresh_margin: Option<Duration>,
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // An address given by the user may contain user information (a password). Only an
        // address that passed validation is shown (TOSS-CLIENT-17).
        let base_url = self
            .base_url
            .as_deref()
            .map(|text| match BaseUrl::parse(text) {
                Ok(url) => url.as_str().to_owned(),
                Err(_) => "<invalid address>".to_owned(),
            });
        f.debug_struct("Settings")
            .field("base_url", &base_url)
            .field("connect_timeout", &self.connect_timeout)
            .field("request_timeout", &self.request_timeout)
            .field("retry", &self.retry)
            .field("when_limited", &self.when_limited)
            .field("rate_limiter", &self.rate_limiter)
            .field("token_refresh_margin", &self.token_refresh_margin)
            .finish()
    }
}

/// The builder that creates a [`Toss`].
///
/// `M` is the mode, or [`NoMode`] before one is chosen. `C` records whether credentials were
/// given, and `S` records whether a token store was chosen. Only a builder with a mode,
/// credentials and a token store has `build()`.
///
/// Choose the mode before giving the credentials.
///
/// ```no_run
/// use hoga_toss::Toss;
///
/// # async fn run() -> hoga_toss::Result<()> {
/// // The type is Toss<LiveTrading>. Orders go out with real money.
/// let toss = Toss::builder()
///     .live()
///     .allow_live_orders()
///     .credentials_from_env()?
///     .token_cache_dir(".hoga")?
///     .build()
///     .await?;
/// # Ok(())
/// # }
/// ```
#[must_use = "a builder becomes a client only when build() is called"]
pub struct TossBuilder<M, C, S> {
    settings: Settings,
    credentials: C,
    store: S,
    mode: PhantomData<fn() -> M>,
}

impl<S> TossBuilder<NoMode, NoCredentials, S> {
    /// Chooses the live environment, the only one Toss Securities has. There is no order
    /// permission.
    ///
    /// The mode can be chosen only once (TOSS-CLIENT-12).
    ///
    /// ```compile_fail
    /// # use hoga_toss::Toss;
    /// let builder = Toss::builder().live().live();
    /// ```
    ///
    /// ```
    /// # use hoga_toss::Toss;
    /// let builder = Toss::builder().live();
    /// ```
    pub fn live(self) -> TossBuilder<LiveReadOnly, NoCredentials, S> {
        self.with_mode()
    }
}

impl<S> TossBuilder<LiveReadOnly, NoCredentials, S> {
    /// Allows live orders. Without this call, placing, amending and cancelling orders do not
    /// compile.
    ///
    /// It exists only on a builder that chose the live environment (TOSS-CLIENT-2).
    ///
    /// ```compile_fail
    /// # use hoga_toss::Toss;
    /// let builder = Toss::builder().allow_live_orders();
    /// ```
    ///
    /// ```
    /// # use hoga_toss::Toss;
    /// let builder = Toss::builder().live().allow_live_orders();
    /// ```
    ///
    /// The mode cannot be changed after the credentials have been given (TOSS-CLIENT-3).
    ///
    /// ```compile_fail
    /// # use hoga_toss::Toss;
    /// # fn run() -> hoga_toss::Result<()> {
    /// let builder = Toss::builder().live().credentials_from_env()?.allow_live_orders();
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// In the other order, it compiles.
    ///
    /// ```no_run
    /// # use hoga_toss::Toss;
    /// # fn run() -> hoga_toss::Result<()> {
    /// let builder = Toss::builder().live().allow_live_orders().credentials_from_env()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn allow_live_orders(self) -> TossBuilder<LiveTrading, NoCredentials, S> {
        self.with_mode()
    }
}

impl<M, S> TossBuilder<M, NoCredentials, S> {
    fn with_mode<N>(self) -> TossBuilder<N, NoCredentials, S> {
        TossBuilder {
            settings: self.settings,
            credentials: self.credentials,
            store: self.store,
            mode: PhantomData,
        }
    }
}

impl<M: LiveMode, S> TossBuilder<M, NoCredentials, S> {
    /// Sets the credentials.
    ///
    /// Credentials can be set only once (TOSS-CLIENT-12).
    ///
    /// ```compile_fail
    /// # use hoga_toss::{Credentials, Toss};
    /// # fn run() -> hoga_toss::Result<()> {
    /// let one = Credentials::live("id", "secret")?;
    /// let builder = Toss::builder().live().credentials(one.clone()).credentials(one);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// ```
    /// # use hoga_toss::{Credentials, Toss};
    /// # fn run() -> hoga_toss::Result<()> {
    /// let one = Credentials::live("id", "secret")?;
    /// let builder = Toss::builder().live().credentials(one);
    /// # Ok(())
    /// # }
    /// ```
    pub fn credentials(self, credentials: Credentials) -> TossBuilder<M, HasCredentials, S> {
        TossBuilder {
            settings: self.settings,
            credentials: HasCredentials(credentials.into_keys()),
            store: self.store,
            mode: PhantomData,
        }
    }

    /// Reads the credentials from the environment variables `HOGA_TOSS_LIVE_CLIENT_ID` and
    /// `HOGA_TOSS_LIVE_CLIENT_SECRET`, whatever the mode (TOSS-AUTH-2).
    ///
    /// `.env` files are not read. Load one into the process environment first if you keep
    /// the values in one (TOSS-AUTH-4).
    ///
    /// ```no_run
    /// # use hoga_toss::Toss;
    /// # fn run() -> hoga_toss::Result<()> {
    /// let builder = Toss::builder().live().credentials_from_env()?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Configuration`] when a variable is missing or its value is not a
    /// usable credential. The message names the variable and never holds its value
    /// (TOSS-AUTH-3).
    pub fn credentials_from_env(self) -> Result<TossBuilder<M, HasCredentials, S>> {
        let credentials = Credentials::from_env()?;
        Ok(self.credentials(credentials))
    }
}

impl<M, C> TossBuilder<M, C, NoTokenStore> {
    /// Keeps the token in memory only. It is lost when the process ends, and the next run
    /// issues a new one.
    ///
    /// Toss Securities keeps one token valid for each client ID: issuing a token invalidates
    /// the one before it at once. Two programs that use the same client ID and each keep
    /// their token in memory cut each other off. Give them the same
    /// [`token_cache_dir`](Self::token_cache_dir) instead.
    ///
    /// The token store can be chosen only once (TOSS-CLIENT-12).
    ///
    /// ```compile_fail
    /// # use hoga_toss::Toss;
    /// let builder = Toss::builder().token_in_memory().token_in_memory();
    /// ```
    ///
    /// ```
    /// # use hoga_toss::Toss;
    /// let builder = Toss::builder().token_in_memory();
    /// ```
    pub fn token_in_memory(self) -> TossBuilder<M, C, HasTokenStore> {
        self.token_store(MemoryTokenStore::new())
    }

    /// Keeps the token in a file under `dir`, so that the next run, and other programs given
    /// the same directory, use the same token.
    ///
    /// Programs that use the same client ID must share this directory: issuing a token
    /// invalidates the one before it at once, so a program with its own store cuts the
    /// others off.
    ///
    /// ```no_run
    /// # use hoga_toss::Toss;
    /// # fn run() -> hoga_toss::Result<()> {
    /// let builder = Toss::builder().live().token_cache_dir(".hoga")?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the errors of [`FileTokenStore::new`] (TOSS-CLIENT-13).
    pub fn token_cache_dir(
        self,
        dir: impl Into<PathBuf>,
    ) -> Result<TossBuilder<M, C, HasTokenStore>> {
        Ok(self.token_store(FileTokenStore::new(dir)?))
    }

    /// Keeps the token in a store of your own.
    ///
    /// ```
    /// # use hoga_toss::{MemoryTokenStore, Toss};
    /// let builder = Toss::builder().live().token_store(MemoryTokenStore::new());
    /// ```
    pub fn token_store(self, store: impl TokenStore) -> TossBuilder<M, C, HasTokenStore> {
        TossBuilder {
            settings: self.settings,
            credentials: self.credentials,
            store: HasTokenStore(Arc::new(store)),
            mode: PhantomData,
        }
    }
}

impl<M, C, S> TossBuilder<M, C, S> {
    /// Sets the address requests go to, in place of the official one. Tests point it at a
    /// server of their own. The value is checked in `build()` (TOSS-CLIENT-14).
    ///
    /// ```
    /// # use hoga_toss::Toss;
    /// let builder = Toss::builder().live().base_url("http://127.0.0.1:8080");
    /// ```
    pub fn base_url(mut self, url: impl Into<String>) -> Self {
        self.settings.base_url = Some(url.into());
        self
    }

    /// Sets the time allowed for establishing a connection.
    ///
    /// ```
    /// # use hoga_toss::Toss;
    /// # use std::time::Duration;
    /// let builder = Toss::builder().live().connect_timeout(Duration::from_secs(3));
    /// ```
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.settings.connect_timeout = Some(timeout);
        self
    }

    /// Sets the time allowed for one request.
    ///
    /// ```
    /// # use hoga_toss::Toss;
    /// # use std::time::Duration;
    /// let builder = Toss::builder().live().request_timeout(Duration::from_secs(5));
    /// ```
    pub fn request_timeout(mut self, timeout: Duration) -> Self {
        self.settings.request_timeout = Some(timeout);
        self
    }

    /// Sets how queries are retried. Orders, amends and cancels are never sent again
    /// (ADR-0007).
    ///
    /// ```
    /// # use hoga_toss::{RetryPolicy, Toss};
    /// let builder = Toss::builder().live().retry(RetryPolicy::none());
    /// ```
    pub fn retry(mut self, policy: RetryPolicy) -> Self {
        self.settings.retry = Some(policy);
        self
    }

    /// Sets what a request does when it would exceed the rate limit: wait for its turn (the
    /// default) or be turned away at once.
    ///
    /// ```
    /// # use hoga_toss::{Toss, WhenLimited};
    /// let builder = Toss::builder().live().when_limited(WhenLimited::Reject);
    /// ```
    pub fn when_limited(mut self, mode: WhenLimited) -> Self {
        self.settings.when_limited = mode;
        self
    }

    /// Uses this one rate limiter for every API, in place of the limiters hoga keeps for each
    /// group of APIs (TOSS-CLIENT-16). Toss Securities limits some address ranges to one call
    /// a second; a limiter with a longer interval follows such a limit.
    ///
    /// ```
    /// # use hoga_toss::{RateLimit, RateLimiter, Toss};
    /// # use std::time::Duration;
    /// # fn run() -> hoga_toss::Result<()> {
    /// let limiter = RateLimiter::isolated(RateLimit::every(Duration::from_secs(1))?);
    /// let builder = Toss::builder().live().rate_limiter(limiter);
    /// # Ok(())
    /// # }
    /// ```
    pub fn rate_limiter(mut self, limiter: RateLimiter) -> Self {
        self.settings.rate_limiter = Some(limiter);
        self
    }

    /// Sets how long before expiry a refresh is first attempted. The default is 10 minutes.
    /// It must be shorter than 6 hours.
    ///
    /// ```
    /// # use hoga_toss::Toss;
    /// # use std::time::Duration;
    /// let builder = Toss::builder().live().token_refresh_margin(Duration::from_secs(300));
    /// ```
    pub fn token_refresh_margin(mut self, margin: Duration) -> Self {
        self.settings.token_refresh_margin = Some(margin);
        self
    }
}

impl<M: LiveMode> TossBuilder<M, HasCredentials, HasTokenStore> {
    /// Creates the client. It returns once a usable token is in hand: the one in memory,
    /// then the one in the store, and only then a newly issued one (TOSS-CLIENT-20).
    ///
    /// Issuing a token invalidates the token of every other program that uses the same
    /// client ID without sharing the token store.
    ///
    /// ```no_run
    /// # use hoga_toss::Toss;
    /// # async fn run() -> hoga_toss::Result<()> {
    /// let toss = Toss::builder()
    ///     .live()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Configuration`]: a setting is invalid, another client uses the same
    ///   client ID with a different client secret, or this is called outside a tokio runtime.
    /// - [`ErrorKind::Auth`]: the credentials are wrong, or this address is not an allowed IP
    ///   address. Allowed addresses are registered in the Toss Securities WTS.
    /// - [`ErrorKind::RateLimited`]: the limit on token issuance was reached.
    /// - [`ErrorKind::Transport`]: the server could not be reached.
    pub async fn build(self) -> Result<Toss<M>> {
        let toss = self.assemble(Arc::new(SystemClock))?;
        toss.inner.tokens.authorization().await?;
        if M::ALLOWS_ORDERS {
            tracing::warn!(
                token_key = %toss.inner.token_key,
                "created a client that is allowed to place live orders"
            );
        }
        Ok(toss)
    }

    fn assemble(self, clock: Arc<dyn Clock>) -> Result<Toss<M>> {
        let Self {
            settings,
            credentials: HasCredentials(keys),
            store: HasTokenStore(store),
            mode: _,
        } = self;

        let base_url = match &settings.base_url {
            Some(url) => BaseUrl::parse(url)?,
            None => crate::http::official()?,
        };
        let mut config = HttpConfig::new(base_url.clone());
        if let Some(timeout) = settings.connect_timeout {
            config.connect_timeout = timeout;
        }
        if let Some(timeout) = settings.request_timeout {
            config.request_timeout = timeout;
        }
        if let Some(retry) = settings.retry {
            config.retry = retry;
        }
        config.validate()?;

        let refresh_margin = settings
            .token_refresh_margin
            .unwrap_or(DEFAULT_REFRESH_MARGIN);
        if refresh_margin >= MAX_REFRESH_MARGIN {
            return Err(Error::new(
                ErrorKind::Configuration,
                "the token refresh margin must be shorter than 6 hours",
            ));
        }

        let token_key = keys.token_key()?;
        let shared_key = SharedKey::new(&token_key, base_url.as_str());
        // Toss Securities counts calls per group of APIs, so each group gets its own limiter
        // (TOSS-HTTP-64). A limiter the caller supplies is used for every group as it is.
        // Issuance waits for its turn whatever the [`WhenLimited`] setting is, because no
        // request can go out without a token.
        let when_limited = settings.when_limited;
        let (limiter, issue_limiter) = match settings.rate_limiter {
            Some(limiter) => (
                GroupLimiters::new(|_| Ok(limiter.clone()))?,
                GroupLimiters::new(|_| Ok(limiter.clone().when_limited(WhenLimited::Wait)))?,
            ),
            None => {
                // Clients of the same client ID and address share the limiter of each group.
                let of_group = |group: Group| -> Result<RateLimiter> {
                    let name = format!("{}#{}", base_url.as_str(), group.name());
                    Ok(RateLimiter::shared(
                        SharedKey::new(&token_key, &name),
                        group.default_limit()?,
                    ))
                };
                (
                    GroupLimiters::new(|group| Ok(of_group(group)?.when_limited(when_limited)))?,
                    GroupLimiters::new(|group| {
                        Ok(of_group(group)?.when_limited(WhenLimited::Wait))
                    })?,
                )
            }
        };

        let issuer = HttpIssuer::new(&config, keys.clone(), Arc::clone(&clock))?;
        let tokens = Tokens::shared(
            &shared_key,
            keys.client_secret(),
            Sources {
                key: token_key.clone(),
                store,
                issuer: Arc::new(issuer),
                limiter: Arc::new(issue_limiter),
                issue_api: ISSUE_GROUP.name(),
                clock,
                refresh_margin,
            },
        )?;
        let transport = Transport::new(&config, Arc::new(tokens.clone()), Arc::new(limiter))?;
        let realtime = Arc::new(crate::realtime::Seed {
            connect_timeout: config.connect_timeout,
            tokens: Arc::new(tokens.clone()),
        });

        Ok(Toss {
            inner: Arc::new(Inner {
                transport,
                tokens,
                token_key,
                base_url,
                realtime,
            }),
            mode: PhantomData,
        })
    }
}

impl<M, C, S> fmt::Debug for TossBuilder<M, C, S>
where
    C: fmt::Debug,
    S: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The last segment of the mode's type name: `NoMode`, `LiveReadOnly` or `LiveTrading`.
        let mode = std::any::type_name::<M>();
        let mode = mode.rsplit("::").next().unwrap_or(mode);
        f.debug_struct("TossBuilder")
            .field("mode", &mode)
            .field("credentials", &self.credentials)
            .field("token_store", &self.store)
            .field("settings", &self.settings)
            .finish()
    }
}

#[cfg(test)]
pub(crate) mod tests;
