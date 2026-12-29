//! The client and its builder (`docs/spec/kiwoom-client.md`, ADR-0006).

use std::fmt;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hoga_core::broker::SharedKey;
use hoga_core::{
    Error, ErrorKind, FileTokenStore, LiveReadOnly, LiveTrading, MemoryTokenStore, Mode,
    OrdersAllowed, Paper, RateLimit, RateLimiter, Result, RetryPolicy, TokenKey, TokenStore,
    WhenLimited,
};
use serde::de::DeserializeOwned;

use crate::credentials::{Credentials, Keys};
use crate::environment::Site;
use crate::http::{
    ApiLimiters, BaseUrl, HttpConfig, Mutation, Query, Raw, Request, Response, Transport,
};
use crate::issue::HttpIssuer;
use hoga_transport::tokens::{Clock, DEFAULT_REFRESH_MARGIN, Sources, SystemClock, Tokens};

/// The upper bound of the refresh margin (KIWOOM-CLIENT-14). A token lives for 24 hours, and
/// while one is valid Kiwoom Securities was measured to return the same token again, so a
/// margin that is a large part of the lifetime would only produce issuance requests that
/// yield nothing new.
const MAX_REFRESH_MARGIN: Duration = Duration::from_secs(6 * 60 * 60);

/// The Kiwoom client.
///
/// The type parameter `M` is the mode. [`Paper`] is paper trading, [`LiveReadOnly`] is live
/// with queries only, and [`LiveTrading`] is live with orders allowed. The mode is chosen in
/// the [`builder`](Kiwoom::builder) and cannot be raised once the client exists.
///
/// `Kiwoom` without a mode is `Kiwoom<Paper>`. Code that works in any mode takes the mode as a type
/// parameter.
///
/// ```
/// use hoga_kiwoom::{Kiwoom, Mode, Symbol};
///
/// async fn price<M: Mode>(kiwoom: &Kiwoom<M>, symbol: Symbol) -> hoga_kiwoom::Result<String> {
///     Ok(kiwoom.quote(symbol).await?.price.to_string())
/// }
/// ```
///
/// Clones share the connections, token and rate limiter with the original. When every clone
/// has been dropped, the connections close and any token refresh in progress ends.
///
/// ```no_run
/// use hoga_kiwoom::Kiwoom;
///
/// # async fn run() -> hoga_kiwoom::Result<()> {
/// // The default is paper trading. The type is Kiwoom<Paper>.
/// let kiwoom = Kiwoom::builder()
///     .credentials_from_env()?
///     .token_cache_dir(".hoga")?
///     .build()
///     .await?;
/// # Ok(())
/// # }
/// ```
///
/// A client is a [`Broker`](hoga_core::Broker) when its mode may place orders. A live
/// read-only client does not implement [`Trading`](hoga_core::Trading) (KIWOOM-TRAIT-5):
///
/// ```compile_fail
/// fn trading<T: hoga_kiwoom::Trading>() {}
///
/// trading::<hoga_kiwoom::Kiwoom<hoga_kiwoom::LiveReadOnly>>();
/// ```
pub struct Kiwoom<M: Mode = Paper> {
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

impl Kiwoom<Paper> {
    /// Creates a builder. The initial mode is paper trading.
    ///
    /// `build()` can be called only after the credentials (KIWOOM-CLIENT-10) and the way the token
    /// is stored (KIWOOM-CLIENT-11, KIWOOM-AUTH-48) have been set.
    ///
    /// ```compile_fail
    /// # use hoga_kiwoom::{Credentials, Kiwoom};
    /// # async fn run() -> hoga_kiwoom::Result<()> {
    /// // No token store was chosen.
    /// let credentials = Credentials::paper("key", "secret")?;
    /// let kiwoom = Kiwoom::builder().credentials(credentials).build().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use hoga_kiwoom::Kiwoom;
    /// # async fn run() -> hoga_kiwoom::Result<()> {
    /// // No credentials were given.
    /// let kiwoom = Kiwoom::builder().token_in_memory().build().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// With both set, it compiles.
    ///
    /// ```no_run
    /// # use hoga_kiwoom::{Credentials, Kiwoom};
    /// # async fn run() -> hoga_kiwoom::Result<()> {
    /// let credentials = Credentials::paper("key", "secret")?;
    /// let kiwoom = Kiwoom::builder().credentials(credentials).token_in_memory().build().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn builder() -> KiwoomBuilder<Paper, NoCredentials, NoTokenStore> {
        KiwoomBuilder {
            settings: Settings::default(),
            credentials: NoCredentials,
            store: NoTokenStore,
            mode: PhantomData,
        }
    }
}

impl Kiwoom<LiveTrading> {
    /// Lowers this to a client without order permission. The connections, token and rate
    /// limiter are shared.
    ///
    /// Pass it to code that has no need to place orders, such as collecting quotes or
    /// rendering a display, so that the type narrows which code can place orders. There is no
    /// conversion in the other direction.
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, LiveReadOnly, LiveTrading};
    ///
    /// fn viewer(trader: &Kiwoom<LiveTrading>) -> Kiwoom<LiveReadOnly> {
    ///     trader.read_only()
    /// }
    /// ```
    ///
    /// A paper trading client has no such conversion.
    ///
    /// ```compile_fail
    /// use hoga_kiwoom::{Kiwoom, LiveReadOnly, Paper};
    ///
    /// fn viewer(paper: &Kiwoom<Paper>) -> Kiwoom<LiveReadOnly> {
    ///     paper.read_only()
    /// }
    /// ```
    #[must_use]
    pub fn read_only(&self) -> Kiwoom<LiveReadOnly> {
        Kiwoom {
            inner: Arc::clone(&self.inner),
            mode: PhantomData,
        }
    }
}

impl<M: Mode> Kiwoom<M> {
    /// What the realtime connection needs from this client.
    pub(crate) fn realtime_seed(&self) -> Arc<crate::realtime::Seed> {
        Arc::clone(&self.inner.realtime)
    }

    /// Sends a query. The modules that implement features use it.
    pub(crate) async fn query(&self, request: Request<Query>) -> Result<Raw> {
        self.inner.transport.query_raw(request).await
    }
}

impl<M: OrdersAllowed> Kiwoom<M> {
    /// Sends an order, amend or cancel request. It exists only in modes that allow orders, so
    /// code that calls it on a query-only client does not compile.
    pub(crate) async fn mutate<T: DeserializeOwned>(
        &self,
        request: Request<Mutation>,
    ) -> Result<Response<T>> {
        self.inner.transport.mutate(request).await
    }

    /// Sends a mutation and returns the accepted response undecoded.
    pub(crate) async fn mutate_raw(&self, request: Request<Mutation>) -> Result<Raw> {
        self.inner.transport.mutate_raw(request).await
    }
}

impl<M: Mode> Clone for Kiwoom<M> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            mode: PhantomData,
        }
    }
}

impl<M: Mode> fmt::Debug for Kiwoom<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Kiwoom")
            .field("mode", &M::NAME)
            .field("base_url", &self.inner.base_url.as_str())
            .field("tokens", &self.inner.tokens)
            .finish()
    }
}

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

/// Settings taken without checking their values. `build()` checks them (KIWOOM-CLIENT-14).
#[derive(Clone, Default)]
struct Settings {
    base_url: Option<String>,
    connect_timeout: Option<Duration>,
    request_timeout: Option<Duration>,
    retry: Option<RetryPolicy>,
    rate_limit: Option<RateLimit>,
    when_limited: WhenLimited,
    rate_limiter: Option<RateLimiter>,
    token_refresh_margin: Option<Duration>,
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // An address given by the user may contain user information (a password). Only an
        // address that passed validation is shown (KIWOOM-CLIENT-17).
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
            .field("rate_limit", &self.rate_limit)
            .field("when_limited", &self.when_limited)
            .field("rate_limiter", &self.rate_limiter)
            .field("token_refresh_margin", &self.token_refresh_margin)
            .finish()
    }
}

/// The builder that creates a [`Kiwoom`].
///
/// `M` is the mode, `C` records whether credentials were given, and `S` records whether a
/// token store was chosen. Only a builder with both credentials and a token store has
/// `build()`.
///
/// Choose the mode before giving the credentials.
///
/// ```no_run
/// use hoga_kiwoom::Kiwoom;
///
/// # async fn run() -> hoga_kiwoom::Result<()> {
/// // The type is Kiwoom<LiveTrading>. Orders go out with real money.
/// let kiwoom = Kiwoom::builder()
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
pub struct KiwoomBuilder<M, C, S> {
    settings: Settings,
    credentials: C,
    store: S,
    mode: PhantomData<fn() -> M>,
}

impl<S> KiwoomBuilder<Paper, NoCredentials, S> {
    /// Switches to the live environment. There is no order permission.
    ///
    /// The mode cannot be changed after the credentials have been given (KIWOOM-CLIENT-3). This
    /// prevents building a live client with credentials read from the paper trading
    /// environment variables.
    ///
    /// ```compile_fail
    /// # use hoga_kiwoom::Kiwoom;
    /// # fn run() -> hoga_kiwoom::Result<()> {
    /// let builder = Kiwoom::builder().credentials_from_env()?.live();
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// In the other order, it compiles.
    ///
    /// ```no_run
    /// # use hoga_kiwoom::Kiwoom;
    /// # fn run() -> hoga_kiwoom::Result<()> {
    /// let builder = Kiwoom::builder().live().credentials_from_env()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn live(self) -> KiwoomBuilder<LiveReadOnly, NoCredentials, S> {
        self.with_mode()
    }
}

impl<S> KiwoomBuilder<LiveReadOnly, NoCredentials, S> {
    /// Allows live orders. Without this call, placing, amending and cancelling orders do not
    /// compile.
    ///
    /// It exists only on a builder that chose the live environment (KIWOOM-CLIENT-2).
    ///
    /// ```compile_fail
    /// # use hoga_kiwoom::Kiwoom;
    /// let builder = Kiwoom::builder().allow_live_orders();
    /// ```
    ///
    /// ```no_run
    /// # use hoga_kiwoom::Kiwoom;
    /// let builder = Kiwoom::builder().live().allow_live_orders();
    /// ```
    pub fn allow_live_orders(self) -> KiwoomBuilder<LiveTrading, NoCredentials, S> {
        self.with_mode()
    }
}

impl<M, S> KiwoomBuilder<M, NoCredentials, S> {
    fn with_mode<N>(self) -> KiwoomBuilder<N, NoCredentials, S> {
        KiwoomBuilder {
            settings: self.settings,
            credentials: self.credentials,
            store: self.store,
            mode: PhantomData,
        }
    }
}

impl<M: Mode, S> KiwoomBuilder<M, NoCredentials, S> {
    /// Sets the credentials.
    ///
    /// Only credentials for the environment of the builder's mode are accepted. Code that puts
    /// paper trading keys into a live client does not compile (KIWOOM-CLIENT-9).
    ///
    /// ```compile_fail
    /// # use hoga_kiwoom::{Credentials, Kiwoom};
    /// # fn run() -> hoga_kiwoom::Result<()> {
    /// let paper_keys = Credentials::paper("key", "secret")?;
    /// let builder = Kiwoom::builder().live().credentials(paper_keys);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// ```no_run
    /// # use hoga_kiwoom::{Credentials, Kiwoom};
    /// # fn run() -> hoga_kiwoom::Result<()> {
    /// let live_keys = Credentials::live("key", "secret")?;
    /// let builder = Kiwoom::builder().live().credentials(live_keys);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Credentials can be set only once (KIWOOM-CLIENT-12).
    ///
    /// ```compile_fail
    /// # use hoga_kiwoom::{Credentials, Kiwoom};
    /// # fn run() -> hoga_kiwoom::Result<()> {
    /// let one = Credentials::paper("key", "secret")?;
    /// let builder = Kiwoom::builder().credentials(one.clone()).credentials(one);
    /// # Ok(())
    /// # }
    /// ```
    pub fn credentials(
        self,
        credentials: Credentials<M::Environment>,
    ) -> KiwoomBuilder<M, HasCredentials, S> {
        KiwoomBuilder {
            settings: self.settings,
            credentials: HasCredentials(credentials.into_keys()),
            store: self.store,
            mode: PhantomData,
        }
    }

    /// Reads the credentials from the environment variables for the builder's mode.
    ///
    /// Paper trading reads `HOGA_KIWOOM_PAPER_APP_KEY` and `HOGA_KIWOOM_PAPER_APP_SECRET`; live reads
    /// `HOGA_KIWOOM_LIVE_APP_KEY` and `HOGA_KIWOOM_LIVE_APP_SECRET`. The other environment's
    /// variables are not read, and neither are `.env` files.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Configuration`] if a variable is missing, or its value is empty or
    /// contains whitespace, a control character or a non-ASCII character. The error message
    /// contains only the variable name, never the value.
    pub fn credentials_from_env(self) -> Result<KiwoomBuilder<M, HasCredentials, S>> {
        let credentials = Credentials::<M::Environment>::from_env()?;
        Ok(self.credentials(credentials))
    }
}

impl<M, C> KiwoomBuilder<M, C, NoTokenStore> {
    /// Keeps the token in memory only.
    ///
    /// The token is gone when the process exits, so every start of the program sends an
    /// issuance request. Kiwoom Securities limits how often a token can be asked for: a second
    /// request right after the first was measured to fail with [`ErrorKind::RateLimited`]. A
    /// program that is restarted often should use [`token_cache_dir`](Self::token_cache_dir).
    pub fn token_in_memory(self) -> KiwoomBuilder<M, C, HasTokenStore> {
        self.token_store(MemoryTokenStore::new())
    }

    /// Keeps the token as a file in the given directory.
    ///
    /// If the directory does not exist, it is created writable by its owner only. Do not
    /// commit this directory to a repository.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Storage`] if the directory cannot be created, and
    /// [`ErrorKind::Configuration`] if an existing directory is writable by users other than
    /// its owner.
    pub fn token_cache_dir(
        self,
        dir: impl Into<PathBuf>,
    ) -> Result<KiwoomBuilder<M, C, HasTokenStore>> {
        Ok(self.token_store(FileTokenStore::new(dir)?))
    }

    /// Keeps the token in a token store you implement.
    ///
    /// To share the store with other parts of the program, pass it wrapped in an `Arc`.
    ///
    /// The token store can be chosen only once (KIWOOM-CLIENT-12).
    ///
    /// ```compile_fail
    /// # use hoga_kiwoom::Kiwoom;
    /// let builder = Kiwoom::builder().token_in_memory().token_in_memory();
    /// ```
    pub fn token_store(self, store: impl TokenStore) -> KiwoomBuilder<M, C, HasTokenStore> {
        KiwoomBuilder {
            settings: self.settings,
            credentials: self.credentials,
            store: HasTokenStore(Arc::new(store)),
            mode: PhantomData,
        }
    }
}

impl<M, C, S> KiwoomBuilder<M, C, S> {
    /// Changes the endpoint address. The default is the official address of the mode's
    /// environment.
    ///
    /// It must be an `https` address; `http` is accepted for loopback addresses only. Use it to
    /// connect to a test server. The official address of the other environment is not accepted
    /// (KIWOOM-CLIENT-18).
    pub fn base_url(mut self, url: impl Into<String>) -> Self {
        self.settings.base_url = Some(url.into());
        self
    }

    /// The timeout for establishing a connection. The default is 10 seconds.
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.settings.connect_timeout = Some(timeout);
        self
    }

    /// The overall timeout for one request. The default is 30 seconds.
    pub fn request_timeout(mut self, timeout: Duration) -> Self {
        self.settings.request_timeout = Some(timeout);
        self
    }

    /// The retry policy for queries. Orders, amendments and cancellations are sent once,
    /// whatever this setting is.
    pub fn retry(mut self, policy: RetryPolicy) -> Self {
        self.settings.retry = Some(policy);
        self
    }

    /// Changes the call interval of each API. The default is 1 second.
    ///
    /// Kiwoom Securities counts calls separately for each API, so the interval applies to
    /// each API on its own: a quote does not wait for an account query. One second is the
    /// spacing at which the paper server accepted every call; the limits of the live server
    /// have not been measured, so live starts from the same value.
    ///
    /// When several processes share the same key, lengthen the interval in each process. An
    /// interval shorter than the default is accepted, but `build()` logs a warning.
    pub fn rate_limit(mut self, limit: RateLimit) -> Self {
        self.settings.rate_limit = Some(limit);
        self
    }

    /// Chooses whether to wait or return an error at once when the rate limit is hit. The
    /// default is to wait.
    ///
    /// With [`WhenLimited::Reject`], a request that cannot go out now fails with
    /// [`ErrorKind::RateLimited`] without being sent, and the retry policy does not retry it.
    /// Token issuance always waits for its turn.
    pub fn when_limited(mut self, mode: WhenLimited) -> Self {
        self.settings.when_limited = mode;
        self
    }

    /// Supplies the rate limiter directly. Use it in tests to turn the limiter off or to
    /// isolate it.
    ///
    /// This one limiter is used for every API, and it is not shared with other clients of the
    /// same key. The values of
    /// [`rate_limit`](Self::rate_limit) and [`when_limited`](Self::when_limited) are not used.
    pub fn rate_limiter(mut self, limiter: RateLimiter) -> Self {
        self.settings.rate_limiter = Some(limiter);
        self
    }

    /// How long before the token expires a refresh starts. The default is 10 minutes, and the
    /// value must be shorter than 6 hours.
    pub fn token_refresh_margin(mut self, margin: Duration) -> Self {
        self.settings.token_refresh_margin = Some(margin);
        self
    }
}

impl<M: Mode> KiwoomBuilder<M, HasCredentials, HasTokenStore> {
    /// Creates the client. It returns once a usable token has been obtained.
    ///
    /// The token is looked for in memory, then in the token store, then by issuance. If the
    /// store has a usable token, no request is sent. Call this from within a tokio runtime.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Configuration`] if the endpoint address, a timeout or the refresh margin
    ///   is invalid, the token file's permissions are too broad, or a client already uses the
    ///   same app key with a different app secret
    /// - [`ErrorKind::Auth`] if the credentials are wrong
    /// - [`ErrorKind::RateLimited`] if Kiwoom Securities refuses the issuance request for
    ///   coming too soon after another. hoga also keeps issuance requests of one key at least
    ///   61 seconds apart within the process, so when the token store holds no usable token,
    ///   calling `build()` again within that time of an issuance request, failed or not,
    ///   returns the earlier failure without sending another request
    /// - [`ErrorKind::Transport`] if the connection failed or a timeout was exceeded
    pub async fn build(self) -> Result<Kiwoom<M>> {
        let kiwoom = self.assemble(Arc::new(SystemClock))?;
        kiwoom.inner.tokens.authorization().await?;
        if M::LIVE && M::ALLOWS_ORDERS {
            tracing::warn!(
                token_key = %kiwoom.inner.token_key,
                "created a client that is allowed to place live orders"
            );
        }
        Ok(kiwoom)
    }

    /// Checks the settings and assembles the client. It sends no requests.
    fn assemble(self, clock: Arc<dyn Clock>) -> Result<Kiwoom<M>> {
        let Self {
            settings,
            credentials: HasCredentials(keys),
            store: HasTokenStore(store),
            mode: _,
        } = self;
        let site = Site::of::<M::Environment>();

        let base_url = match &settings.base_url {
            Some(url) => BaseUrl::parse(url)?,
            None => crate::http::official(site)?,
        };
        // Keep requests from going to the server of an environment other than the mode's
        // (KIWOOM-CLIENT-18).
        if crate::http::is_official(&base_url, site.other()) {
            return Err(Error::new(
                ErrorKind::Configuration,
                "the endpoint address is the official address of an environment other than the mode's",
            ));
        }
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
        // Kiwoom counts calls per API, so each API ID gets its own limiter (KIWOOM-HTTP-64). A
        // limiter the caller supplies is used for every API as it is.
        let (limiter, issue_limiter): (ApiLimiters, ApiLimiters) = match settings.rate_limiter {
            Some(limiter) => {
                let waiting = limiter.clone().when_limited(WhenLimited::Wait);
                (
                    ApiLimiters::new(move |_| limiter.clone()),
                    ApiLimiters::new(move |_| waiting.clone()),
                )
            }
            None => {
                let default = site.default_rate_limit();
                let limit = settings.rate_limit.unwrap_or(default);
                if limit.interval() < default.interval() {
                    tracing::warn!(
                        interval_ms = crate::http::duration_millis(limit.interval()),
                        default_ms = crate::http::duration_millis(default.interval()),
                        "the call interval is set shorter than the default; the broker may reject requests"
                    );
                }
                let when_limited = settings.when_limited;
                let per_api = {
                    let (token_key, base_url) = (token_key.clone(), base_url.clone());
                    move |api_id: &'static str| {
                        // Clients of the same key share the limiter of each API.
                        let name = format!("{}#{api_id}", base_url.as_str());
                        RateLimiter::shared(SharedKey::new(&token_key, &name), limit)
                    }
                };
                let waiting = per_api.clone();
                (
                    ApiLimiters::new(move |api_id| per_api(api_id).when_limited(when_limited)),
                    ApiLimiters::new(move |api_id| waiting(api_id).when_limited(WhenLimited::Wait)),
                )
            }
        };
        // Issuance waits for its turn whatever the [`WhenLimited`] setting is, because no
        // request can go out without a token.

        let issuer = HttpIssuer::new(&config, keys.clone(), Arc::clone(&clock))?;
        let realtime_clock = Arc::clone(&clock);
        let tokens = Tokens::shared(
            &shared_key,
            keys.app_secret(),
            Sources {
                key: token_key.clone(),
                store,
                issuer: Arc::new(issuer),
                limiter: Arc::new(issue_limiter),
                issue_api: crate::issue::ISSUE_API_ID,
                clock,
                refresh_margin,
            },
        )?;
        let transport = Transport::new(&config, Arc::new(tokens.clone()), Arc::new(limiter))?;
        let realtime = Arc::new(crate::realtime::Seed {
            connect_timeout: config.connect_timeout,
            tokens: Arc::new(tokens.clone()),
            clock: realtime_clock,
            site,
            token_key: token_key.clone(),
        });

        Ok(Kiwoom {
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

impl<M: Mode, C, S> fmt::Debug for KiwoomBuilder<M, C, S>
where
    C: fmt::Debug,
    S: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KiwoomBuilder")
            .field("mode", &M::NAME)
            .field("credentials", &self.credentials)
            .field("token_store", &self.store)
            .field("settings", &self.settings)
            .finish()
    }
}

#[cfg(test)]
pub(crate) mod tests;
