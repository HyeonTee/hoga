//! The client and its builder (`docs/spec/kis-client.md`, ADR-0006).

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
use crate::http::{BaseUrl, HttpConfig, Mutation, Query, Raw, Request, Response, Transport};
use crate::issue::HttpIssuer;
use hoga_transport::tokens::{Clock, DEFAULT_REFRESH_MARGIN, Sources, SystemClock, Tokens};

/// The upper bound of the refresh margin (KIS-CLIENT-14). Within 6 hours of issuance, Korea
/// Investment & Securities (KIS) returns the same token, so starting a refresh earlier than
/// this does not yield a new token.
const MAX_REFRESH_MARGIN: Duration = Duration::from_secs(6 * 60 * 60);

/// The KIS client.
///
/// The type parameter `M` is the mode. [`Paper`] is paper trading, [`LiveReadOnly`] is live
/// with queries only, and [`LiveTrading`] is live with orders allowed. The mode is chosen in
/// the [`builder`](Kis::builder) and cannot be raised once the client exists.
///
/// `Kis` without a mode is `Kis<Paper>`. Code that works in any mode takes the mode as a type
/// parameter.
///
/// ```
/// use hoga_kis::{Kis, Mode, Symbol};
///
/// async fn price<M: Mode>(kis: &Kis<M>, symbol: Symbol) -> hoga_kis::Result<String> {
///     Ok(kis.quote(symbol).await?.price.to_string())
/// }
/// ```
///
/// Clones share the connections, token and rate limiter with the original. When every clone
/// has been dropped, the connections close and any token refresh in progress ends.
///
/// ```no_run
/// use hoga_kis::Kis;
///
/// # async fn run() -> hoga_kis::Result<()> {
/// // The default is paper trading. The type is Kis<Paper>.
/// let kis = Kis::builder()
///     .credentials_from_env()?
///     .token_cache_dir(".hoga")?
///     .build()
///     .await?;
/// # Ok(())
/// # }
/// ```
pub struct Kis<M: Mode = Paper> {
    inner: Arc<Inner>,
    mode: PhantomData<fn() -> M>,
}

struct Inner {
    transport: Transport,
    tokens: Tokens,
    token_key: TokenKey,
    base_url: BaseUrl,
    realtime: Arc<crate::realtime::Seed>,
}

impl Kis<Paper> {
    /// Creates a builder. The initial mode is paper trading.
    ///
    /// `build()` can be called only after the credentials (KIS-CLIENT-10) and the way the token
    /// is stored (KIS-CLIENT-11, KIS-AUTH-48) have been set.
    ///
    /// ```compile_fail
    /// # use hoga_kis::{Credentials, Kis};
    /// # async fn run() -> hoga_kis::Result<()> {
    /// // No token store was chosen.
    /// let credentials = Credentials::paper("key", "secret")?;
    /// let kis = Kis::builder().credentials(credentials).build().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use hoga_kis::Kis;
    /// # async fn run() -> hoga_kis::Result<()> {
    /// // No credentials were given.
    /// let kis = Kis::builder().token_in_memory().build().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// With both set, it compiles.
    ///
    /// ```no_run
    /// # use hoga_kis::{Credentials, Kis};
    /// # async fn run() -> hoga_kis::Result<()> {
    /// let credentials = Credentials::paper("key", "secret")?;
    /// let kis = Kis::builder().credentials(credentials).token_in_memory().build().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn builder() -> KisBuilder<Paper, NoCredentials, NoTokenStore> {
        KisBuilder {
            settings: Settings::default(),
            credentials: NoCredentials,
            store: NoTokenStore,
            mode: PhantomData,
        }
    }
}

impl Kis<LiveTrading> {
    /// Lowers this to a client without order permission. The connections, token and rate
    /// limiter are shared.
    ///
    /// Pass it to code that has no need to place orders, such as collecting quotes or
    /// rendering a display, so that the type narrows which code can place orders. There is no
    /// conversion in the other direction.
    ///
    /// ```no_run
    /// use hoga_kis::{Kis, LiveReadOnly, LiveTrading};
    ///
    /// fn viewer(trader: &Kis<LiveTrading>) -> Kis<LiveReadOnly> {
    ///     trader.read_only()
    /// }
    /// ```
    ///
    /// A paper trading client has no such conversion.
    ///
    /// ```compile_fail
    /// use hoga_kis::{Kis, LiveReadOnly, Paper};
    ///
    /// fn viewer(paper: &Kis<Paper>) -> Kis<LiveReadOnly> {
    ///     paper.read_only()
    /// }
    /// ```
    #[must_use]
    pub fn read_only(&self) -> Kis<LiveReadOnly> {
        Kis {
            inner: Arc::clone(&self.inner),
            mode: PhantomData,
        }
    }
}

impl<M: Mode> Kis<M> {
    /// What the realtime connection needs from this client.
    pub(crate) fn realtime_seed(&self) -> Arc<crate::realtime::Seed> {
        Arc::clone(&self.inner.realtime)
    }

    /// Downloads a public file. See [`Transport::download`].
    #[cfg(feature = "symbols")]
    pub(crate) async fn download(&self, url: &reqwest::Url, limit: usize) -> Result<Vec<u8>> {
        self.inner.transport.download(url, limit).await
    }

    /// Sends a query. The modules that implement features use it.
    pub(crate) async fn query(&self, request: Request<Query>) -> Result<Raw> {
        self.inner.transport.query_raw(request).await
    }
}

impl<M: OrdersAllowed> Kis<M> {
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

impl<M: Mode> Clone for Kis<M> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            mode: PhantomData,
        }
    }
}

impl<M: Mode> fmt::Debug for Kis<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Kis")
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

/// Settings taken without checking their values. `build()` checks them (KIS-CLIENT-14).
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
        // address that passed validation is shown (KIS-CLIENT-17).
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

/// The builder that creates a [`Kis`].
///
/// `M` is the mode, `C` records whether credentials were given, and `S` records whether a
/// token store was chosen. Only a builder with both credentials and a token store has
/// `build()`.
///
/// Choose the mode before giving the credentials.
///
/// ```no_run
/// use hoga_kis::Kis;
///
/// # async fn run() -> hoga_kis::Result<()> {
/// // The type is Kis<LiveTrading>. Orders go out with real money.
/// let kis = Kis::builder()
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
pub struct KisBuilder<M, C, S> {
    settings: Settings,
    credentials: C,
    store: S,
    mode: PhantomData<fn() -> M>,
}

impl<S> KisBuilder<Paper, NoCredentials, S> {
    /// Switches to the live environment. There is no order permission.
    ///
    /// The mode cannot be changed after the credentials have been given (KIS-CLIENT-3). This
    /// prevents building a live client with credentials read from the paper trading
    /// environment variables.
    ///
    /// ```compile_fail
    /// # use hoga_kis::Kis;
    /// # fn run() -> hoga_kis::Result<()> {
    /// let builder = Kis::builder().credentials_from_env()?.live();
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// In the other order, it compiles.
    ///
    /// ```no_run
    /// # use hoga_kis::Kis;
    /// # fn run() -> hoga_kis::Result<()> {
    /// let builder = Kis::builder().live().credentials_from_env()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn live(self) -> KisBuilder<LiveReadOnly, NoCredentials, S> {
        self.with_mode()
    }
}

impl<S> KisBuilder<LiveReadOnly, NoCredentials, S> {
    /// Allows live orders. Without this call, placing, amending and cancelling orders do not
    /// compile.
    ///
    /// It exists only on a builder that chose the live environment (KIS-CLIENT-2).
    ///
    /// ```compile_fail
    /// # use hoga_kis::Kis;
    /// let builder = Kis::builder().allow_live_orders();
    /// ```
    ///
    /// ```no_run
    /// # use hoga_kis::Kis;
    /// let builder = Kis::builder().live().allow_live_orders();
    /// ```
    pub fn allow_live_orders(self) -> KisBuilder<LiveTrading, NoCredentials, S> {
        self.with_mode()
    }
}

impl<M, S> KisBuilder<M, NoCredentials, S> {
    fn with_mode<N>(self) -> KisBuilder<N, NoCredentials, S> {
        KisBuilder {
            settings: self.settings,
            credentials: self.credentials,
            store: self.store,
            mode: PhantomData,
        }
    }
}

impl<M: Mode, S> KisBuilder<M, NoCredentials, S> {
    /// Sets the credentials.
    ///
    /// Only credentials for the environment of the builder's mode are accepted. Code that puts
    /// paper trading keys into a live client does not compile (KIS-CLIENT-9).
    ///
    /// ```compile_fail
    /// # use hoga_kis::{Credentials, Kis};
    /// # fn run() -> hoga_kis::Result<()> {
    /// let paper_keys = Credentials::paper("key", "secret")?;
    /// let builder = Kis::builder().live().credentials(paper_keys);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// ```no_run
    /// # use hoga_kis::{Credentials, Kis};
    /// # fn run() -> hoga_kis::Result<()> {
    /// let live_keys = Credentials::live("key", "secret")?;
    /// let builder = Kis::builder().live().credentials(live_keys);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Credentials can be set only once (KIS-CLIENT-12).
    ///
    /// ```compile_fail
    /// # use hoga_kis::{Credentials, Kis};
    /// # fn run() -> hoga_kis::Result<()> {
    /// let one = Credentials::paper("key", "secret")?;
    /// let builder = Kis::builder().credentials(one.clone()).credentials(one);
    /// # Ok(())
    /// # }
    /// ```
    pub fn credentials(
        self,
        credentials: Credentials<M::Environment>,
    ) -> KisBuilder<M, HasCredentials, S> {
        KisBuilder {
            settings: self.settings,
            credentials: HasCredentials(credentials.into_keys()),
            store: self.store,
            mode: PhantomData,
        }
    }

    /// Reads the credentials from the environment variables for the builder's mode.
    ///
    /// Paper trading reads `HOGA_KIS_PAPER_APP_KEY` and `HOGA_KIS_PAPER_APP_SECRET`; live reads
    /// `HOGA_KIS_LIVE_APP_KEY` and `HOGA_KIS_LIVE_APP_SECRET`. The other environment's
    /// variables are not read, and neither are `.env` files.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Configuration`] if a variable is missing, or its value is empty or
    /// contains whitespace, a control character or a non-ASCII character. The error message
    /// contains only the variable name, never the value.
    pub fn credentials_from_env(self) -> Result<KisBuilder<M, HasCredentials, S>> {
        let credentials = Credentials::<M::Environment>::from_env()?;
        Ok(self.credentials(credentials))
    }
}

impl<M, C> KisBuilder<M, C, NoTokenStore> {
    /// Keeps the token in memory only.
    ///
    /// The token is gone when the process exits. KIS limits token issuance to once per minute,
    /// so if the program is restarted within a minute, `build()` fails with
    /// [`ErrorKind::RateLimited`]. Every issuance also sends a KakaoTalk notification. A
    /// program that is restarted often should use [`token_cache_dir`](Self::token_cache_dir).
    pub fn token_in_memory(self) -> KisBuilder<M, C, HasTokenStore> {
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
    ) -> Result<KisBuilder<M, C, HasTokenStore>> {
        Ok(self.token_store(FileTokenStore::new(dir)?))
    }

    /// Keeps the token in a token store you implement.
    ///
    /// To share the store with other parts of the program, pass it wrapped in an `Arc`.
    ///
    /// The token store can be chosen only once (KIS-CLIENT-12).
    ///
    /// ```compile_fail
    /// # use hoga_kis::Kis;
    /// let builder = Kis::builder().token_in_memory().token_in_memory();
    /// ```
    pub fn token_store(self, store: impl TokenStore) -> KisBuilder<M, C, HasTokenStore> {
        KisBuilder {
            settings: self.settings,
            credentials: self.credentials,
            store: HasTokenStore(Arc::new(store)),
            mode: PhantomData,
        }
    }
}

impl<M, C, S> KisBuilder<M, C, S> {
    /// Changes the endpoint address. The default is the official address of the mode's
    /// environment.
    ///
    /// It must be an `https` address; `http` is accepted for loopback addresses only. Use it to
    /// connect to a test server. The official address of the other environment is not accepted
    /// (KIS-CLIENT-18).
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

    /// Changes the call interval. The default is 1 second for paper trading and 50 ms for
    /// live.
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
    /// This limiter is not shared with other clients of the same key. The values of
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

impl<M: Mode> KisBuilder<M, HasCredentials, HasTokenStore> {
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
    /// - [`ErrorKind::RateLimited`] if the token issuance limit (once per minute) is hit. The
    ///   limit is counted per key within the process, so when the token store holds no usable
    ///   token, calling `build()` again within a minute of an issuance request, failed or not,
    ///   returns this error or the earlier failure without sending another request
    /// - [`ErrorKind::Transport`] if the connection failed or a timeout was exceeded
    pub async fn build(self) -> Result<Kis<M>> {
        let kis = self.assemble(Arc::new(SystemClock))?;
        kis.inner.tokens.authorization().await?;
        if M::LIVE && M::ALLOWS_ORDERS {
            tracing::warn!(
                token_key = %kis.inner.token_key,
                "created a client that is allowed to place live orders"
            );
        }
        Ok(kis)
    }

    /// Checks the settings and assembles the client. It sends no requests.
    fn assemble(self, clock: Arc<dyn Clock>) -> Result<Kis<M>> {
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
        // (KIS-CLIENT-18).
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
        let limiter = match settings.rate_limiter {
            Some(limiter) => limiter,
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
                RateLimiter::shared(shared_key.clone(), limit).when_limited(settings.when_limited)
            }
        };
        // Issuance waits for its turn whatever the [`WhenLimited`] setting is, because no
        // request can go out without a token.
        let issue_limiter = Arc::new(limiter.clone().when_limited(WhenLimited::Wait));
        let realtime = Arc::new(crate::realtime::Seed {
            config: config.clone(),
            keys: keys.clone(),
            site,
            token_key: token_key.clone(),
            limiter: Arc::clone(&issue_limiter) as Arc<dyn crate::http::Limiter>,
        });
        let limiter = Arc::new(limiter);

        let issuer = HttpIssuer::new(&config, keys.clone(), Arc::clone(&clock))?;
        let tokens = Tokens::shared(
            &shared_key,
            keys.app_secret(),
            Sources {
                key: token_key.clone(),
                store,
                issuer: Arc::new(issuer),
                limiter: issue_limiter,
                issue_api: crate::issue::ISSUE_API,
                clock,
                refresh_margin,
            },
        )?;
        let transport = Transport::new(&config, keys, Arc::new(tokens.clone()), limiter)?;

        Ok(Kis {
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

impl<M: Mode, C, S> fmt::Debug for KisBuilder<M, C, S>
where
    C: fmt::Debug,
    S: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KisBuilder")
            .field("mode", &M::NAME)
            .field("credentials", &self.credentials)
            .field("token_store", &self.store)
            .field("settings", &self.settings)
            .finish()
    }
}

#[cfg(test)]
pub(crate) mod tests;
