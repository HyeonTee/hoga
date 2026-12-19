//! 클라이언트와 빌더 (`docs/spec/kis-client.md`, ADR-0006).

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
use crate::tokens::{Clock, DEFAULT_REFRESH_MARGIN, Sources, SystemClock, Tokens};

/// 갱신 여유의 상한 (KIS-CLIENT-14). 한국투자증권은 발급 6시간 안에는 같은 토큰을
/// 돌려주므로, 이보다 일찍 갱신을 시작해도 새 토큰을 받지 못한다.
const MAX_REFRESH_MARGIN: Duration = Duration::from_secs(6 * 60 * 60);

/// 한국투자증권 클라이언트.
///
/// 타입 매개변수 `M`은 모드다. [`Paper`]는 모의투자, [`LiveReadOnly`]는 실전의 조회 전용,
/// [`LiveTrading`]은 실전의 주문 허용이다. 모드는 [`builder`](Kis::builder)에서 정하며
/// 만들어진 뒤에는 올릴 수 없다.
///
/// 모드를 적지 않은 `Kis`는 `Kis<Paper>`다. 모드와 무관하게 쓰는 코드는 모드를 타입
/// 매개변수로 받는다.
///
/// ```
/// use hoga_kis::{Kis, Mode, Symbol};
///
/// async fn price<M: Mode>(kis: &Kis<M>, symbol: Symbol) -> hoga_kis::Result<String> {
///     Ok(kis.quote(symbol).await?.price.to_string())
/// }
/// ```
///
/// 복제본은 연결, 토큰, 호출 제한기를 원본과 함께 쓴다. 모든 복제본이 해제되면 연결이
/// 닫히고 진행 중인 토큰 갱신이 끝난다.
///
/// ```no_run
/// use hoga_kis::Kis;
///
/// # async fn run() -> hoga_kis::Result<()> {
/// // 기본값은 모의투자다. 타입은 Kis<Paper>.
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
}

impl Kis<Paper> {
    /// 빌더를 만든다. 처음 모드는 모의투자다.
    ///
    /// 인증 정보(KIS-CLIENT-10)와 토큰 저장 방식(KIS-CLIENT-11, KIS-AUTH-48)을 정해야
    /// `build()`를 호출할 수 있다.
    ///
    /// ```compile_fail
    /// # use hoga_kis::{Credentials, Kis};
    /// # async fn run() -> hoga_kis::Result<()> {
    /// // 토큰 저장 방식을 고르지 않았다.
    /// let credentials = Credentials::paper("key", "secret")?;
    /// let kis = Kis::builder().credentials(credentials).build().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// ```compile_fail
    /// # use hoga_kis::Kis;
    /// # async fn run() -> hoga_kis::Result<()> {
    /// // 인증 정보를 넣지 않았다.
    /// let kis = Kis::builder().token_in_memory().build().await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// 둘 다 정하면 컴파일된다.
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
    /// 주문 권한이 없는 클라이언트로 낮춘다. 연결, 토큰, 호출 제한기는 함께 쓴다.
    ///
    /// 시세 수집이나 화면 표시처럼 주문할 필요가 없는 코드에 넘겨, 주문할 수 있는 코드의
    /// 범위를 타입으로 좁힌다. 반대 방향의 변환은 없다.
    ///
    /// ```no_run
    /// use hoga_kis::{Kis, LiveReadOnly, LiveTrading};
    ///
    /// fn viewer(trader: &Kis<LiveTrading>) -> Kis<LiveReadOnly> {
    ///     trader.read_only()
    /// }
    /// ```
    ///
    /// 모의투자 클라이언트에는 이 변환이 없다.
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
    /// 조회 요청을 보낸다. 기능을 구현하는 모듈이 쓴다.
    pub(crate) async fn query(&self, request: Request<Query>) -> Result<Raw> {
        self.inner.transport.query_raw(request).await
    }
}

impl<M: OrdersAllowed> Kis<M> {
    /// 주문, 정정, 취소 요청을 보낸다. 주문할 수 있는 모드에만 있으므로, 조회 전용
    /// 클라이언트로 이 메서드를 부르는 코드는 컴파일되지 않는다.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "주문 기능이 붙기 전이라 쓰는 곳이 테스트뿐이다")
    )]
    pub(crate) async fn mutate<T: DeserializeOwned>(
        &self,
        request: Request<Mutation>,
    ) -> Result<Response<T>> {
        self.inner.transport.mutate(request).await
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

/// 인증 정보를 아직 넣지 않은 빌더의 표시.
#[derive(Debug, Clone, Copy)]
pub struct NoCredentials;

/// 인증 정보를 넣은 빌더의 표시.
pub struct HasCredentials(Keys);

/// 토큰 저장 방식을 아직 고르지 않은 빌더의 표시.
#[derive(Debug, Clone, Copy)]
pub struct NoTokenStore;

/// 토큰 저장 방식을 고른 빌더의 표시.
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

/// 값을 검사하지 않고 받아 둔 설정. `build()`에서 검사한다 (KIS-CLIENT-14).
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
        // 사용자가 준 주소에는 사용자 정보(비밀번호)가 들어 있을 수 있다. 검증을 통과한
        // 주소만 보여 준다 (KIS-CLIENT-17).
        let base_url = self
            .base_url
            .as_deref()
            .map(|text| match BaseUrl::parse(text) {
                Ok(url) => url.as_str().to_owned(),
                Err(_) => "<잘못된 주소>".to_owned(),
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

/// [`Kis`]를 만드는 빌더.
///
/// `M`은 모드, `C`는 인증 정보를 넣었는지, `S`는 토큰 저장 방식을 골랐는지를 나타낸다.
/// 인증 정보와 토큰 저장 방식을 모두 정한 빌더에만 `build()`가 있다.
///
/// 모드는 인증 정보를 넣기 전에 고른다.
///
/// ```no_run
/// use hoga_kis::Kis;
///
/// # async fn run() -> hoga_kis::Result<()> {
/// // 타입은 Kis<LiveTrading>. 실제 돈으로 주문이 나간다.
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
#[must_use = "빌더는 build()를 호출해야 클라이언트가 된다"]
pub struct KisBuilder<M, C, S> {
    settings: Settings,
    credentials: C,
    store: S,
    mode: PhantomData<fn() -> M>,
}

impl<S> KisBuilder<Paper, NoCredentials, S> {
    /// 실전 환경으로 바꾼다. 주문 권한은 없다.
    ///
    /// 인증 정보를 넣은 뒤에는 모드를 바꿀 수 없다 (KIS-CLIENT-3). 모의투자의 환경 변수에서
    /// 읽은 인증 정보로 실전 클라이언트를 만드는 일을 막기 위해서다.
    ///
    /// ```compile_fail
    /// # use hoga_kis::Kis;
    /// # fn run() -> hoga_kis::Result<()> {
    /// let builder = Kis::builder().credentials_from_env()?.live();
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// 순서를 바꾸면 컴파일된다.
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
    /// 실전 주문을 허용한다. 이 호출이 없으면 주문, 정정, 취소는 컴파일되지 않는다.
    ///
    /// 실전 환경을 고른 빌더에만 있다 (KIS-CLIENT-2).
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
    /// 인증 정보를 넣는다.
    ///
    /// 빌더의 모드와 같은 환경의 인증 정보만 받는다. 모의투자 키를 실전 클라이언트에
    /// 넣는 코드는 컴파일되지 않는다 (KIS-CLIENT-9).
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
    /// 인증 정보는 한 번만 넣을 수 있다 (KIS-CLIENT-12).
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

    /// 빌더의 모드에 해당하는 환경 변수에서 인증 정보를 읽는다.
    ///
    /// 모의투자는 `HOGA_KIS_PAPER_APP_KEY`와 `HOGA_KIS_PAPER_APP_SECRET`을, 실전은
    /// `HOGA_KIS_LIVE_APP_KEY`와 `HOGA_KIS_LIVE_APP_SECRET`을 읽는다. 다른 환경의
    /// 변수는 읽지 않으며, `.env` 파일도 읽지 않는다.
    ///
    /// # Errors
    ///
    /// 변수가 없거나, 값이 비어 있거나, 공백·제어 문자·ASCII가 아닌 문자를 포함하면
    /// [`ErrorKind::Configuration`]. 오류 메시지에는 변수 이름만 들어가고 값은 들어가지
    /// 않는다.
    pub fn credentials_from_env(self) -> Result<KisBuilder<M, HasCredentials, S>> {
        let credentials = Credentials::<M::Environment>::from_env()?;
        Ok(self.credentials(credentials))
    }
}

impl<M, C> KisBuilder<M, C, NoTokenStore> {
    /// 토큰을 메모리에만 둔다.
    ///
    /// 프로세스가 끝나면 토큰도 사라진다. 한국투자증권은 토큰 발급을 1분에 한 번으로
    /// 제한하므로, 프로그램을 1분 안에 다시 띄우면 `build()`가
    /// [`ErrorKind::RateLimited`]로 실패한다. 발급할 때마다 알림톡도 발송된다. 자주
    /// 다시 띄우는 프로그램은 [`token_cache_dir`](Self::token_cache_dir)를 쓴다.
    pub fn token_in_memory(self) -> KisBuilder<M, C, HasTokenStore> {
        self.token_store(MemoryTokenStore::new())
    }

    /// 토큰을 지정한 디렉터리에 파일로 둔다.
    ///
    /// 디렉터리가 없으면 소유자만 쓸 수 있게 만든다. 이 디렉터리를 저장소에 커밋하지
    /// 않도록 한다.
    ///
    /// # Errors
    ///
    /// 디렉터리를 만들 수 없으면 [`ErrorKind::Storage`], 이미 있는 디렉터리를 소유자
    /// 외의 사용자가 쓸 수 있으면 [`ErrorKind::Configuration`].
    pub fn token_cache_dir(
        self,
        dir: impl Into<PathBuf>,
    ) -> Result<KisBuilder<M, C, HasTokenStore>> {
        Ok(self.token_store(FileTokenStore::new(dir)?))
    }

    /// 직접 구현한 저장소에 토큰을 둔다.
    ///
    /// 프로그램의 다른 곳과 저장소를 함께 쓰려면 `Arc`로 감싸 넘긴다.
    ///
    /// 저장 방식은 한 번만 고를 수 있다 (KIS-CLIENT-12).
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
    /// 접속 주소를 바꾼다. 기본값은 모드의 환경에 해당하는 공식 주소다.
    ///
    /// `https` 주소여야 하며, 루프백 주소에 한해 `http`를 받는다. 테스트용 서버에 붙을
    /// 때 쓴다. 다른 환경의 공식 주소는 받지 않는다(KIS-CLIENT-18).
    pub fn base_url(mut self, url: impl Into<String>) -> Self {
        self.settings.base_url = Some(url.into());
        self
    }

    /// 연결을 맺는 데 쓰는 시간 제한. 기본값은 10초다.
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.settings.connect_timeout = Some(timeout);
        self
    }

    /// 요청 하나의 전체 시간 제한. 기본값은 30초다.
    pub fn request_timeout(mut self, timeout: Duration) -> Self {
        self.settings.request_timeout = Some(timeout);
        self
    }

    /// 조회 요청의 재시도 정책. 주문, 정정, 취소는 이 설정과 무관하게 한 번만 보낸다.
    pub fn retry(mut self, policy: RetryPolicy) -> Self {
        self.settings.retry = Some(policy);
        self
    }

    /// 호출 간격을 바꾼다. 기본값은 모의투자 1초, 실전 50ms다.
    ///
    /// 같은 키를 여러 프로세스가 나눠 쓰면 프로세스마다 간격을 늘려 준다. 기본값보다
    /// 짧은 간격도 받지만 `build()`가 경고를 남긴다.
    pub fn rate_limit(mut self, limit: RateLimit) -> Self {
        self.settings.rate_limit = Some(limit);
        self
    }

    /// 호출 제한에 걸렸을 때 기다릴지 바로 오류를 돌려줄지 정한다. 기본값은 기다림이다.
    pub fn when_limited(mut self, mode: WhenLimited) -> Self {
        self.settings.when_limited = mode;
        self
    }

    /// 호출 제한기를 직접 준다. 테스트에서 제한기를 끄거나 격리할 때 쓴다.
    ///
    /// 이 제한기는 같은 키의 다른 클라이언트와 공유되지 않는다.
    /// [`rate_limit`](Self::rate_limit)과 [`when_limited`](Self::when_limited)의 값은
    /// 쓰이지 않는다.
    pub fn rate_limiter(mut self, limiter: RateLimiter) -> Self {
        self.settings.rate_limiter = Some(limiter);
        self
    }

    /// 토큰이 만료되기 얼마 전부터 갱신을 시작할지. 기본값은 10분이며 6시간보다 짧아야
    /// 한다.
    pub fn token_refresh_margin(mut self, margin: Duration) -> Self {
        self.settings.token_refresh_margin = Some(margin);
        self
    }
}

impl<M: Mode> KisBuilder<M, HasCredentials, HasTokenStore> {
    /// 클라이언트를 만든다. 쓸 수 있는 토큰을 얻은 뒤에 돌려준다.
    ///
    /// 토큰은 메모리, 저장소, 발급의 순서로 찾는다. 저장소에 쓸 수 있는 토큰이 있으면
    /// 요청을 보내지 않는다. tokio 런타임 안에서 호출해야 한다.
    ///
    /// # Errors
    ///
    /// - 접속 주소, 시간 제한, 갱신 여유가 잘못됐거나, 토큰 파일의 권한이 너무 넓거나,
    ///   같은 앱 키를 다른 시크릿으로 쓰는 클라이언트가 이미 있으면
    ///   [`ErrorKind::Configuration`]
    /// - 인증 정보가 틀리면 [`ErrorKind::Auth`]
    /// - 토큰 발급 제한(1분에 한 번)에 걸리면 [`ErrorKind::RateLimited`]
    /// - 연결하지 못했거나 시간 제한을 넘으면 [`ErrorKind::Transport`]
    pub async fn build(self) -> Result<Kis<M>> {
        let kis = self.assemble(Arc::new(SystemClock))?;
        kis.inner.tokens.authorization().await?;
        if M::LIVE && M::ALLOWS_ORDERS {
            tracing::warn!(
                token_key = %kis.inner.token_key,
                "실전 주문이 허용된 클라이언트를 만들었습니다"
            );
        }
        Ok(kis)
    }

    /// 설정을 검사하고 클라이언트를 조립한다. 요청을 보내지 않는다.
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
            None => BaseUrl::official(site)?,
        };
        // 모드와 다른 환경의 서버로 요청이 나가지 않게 한다 (KIS-CLIENT-18).
        if base_url.is_official(site.other()) {
            return Err(Error::new(
                ErrorKind::Configuration,
                "접속 주소가 모드와 다른 환경의 공식 주소입니다",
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
                "토큰 갱신 여유는 6시간보다 짧아야 합니다",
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
                        "호출 간격을 기본값보다 짧게 설정했습니다. 증권사가 요청을 거부할 수 있습니다"
                    );
                }
                RateLimiter::shared(shared_key.clone(), limit).when_limited(settings.when_limited)
            }
        };
        // 발급은 [`WhenLimited`] 설정과 무관하게 차례를 기다린다. 토큰이 없으면 어떤
        // 요청도 나갈 수 없기 때문이다.
        let issue_limiter = Arc::new(limiter.clone().when_limited(WhenLimited::Wait));
        let limiter = Arc::new(limiter);

        let issuer = HttpIssuer::new(&config, keys.clone(), Arc::clone(&clock))?;
        let tokens = Tokens::shared(
            &shared_key,
            &keys,
            Sources {
                key: token_key.clone(),
                store,
                issuer: Arc::new(issuer),
                limiter: issue_limiter,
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
