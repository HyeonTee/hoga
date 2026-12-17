//! HTTP 계층의 설정 (KIS-HTTP-1, 2, 20, 50 ~ 53).

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::num::NonZeroU32;
use std::time::Duration;

use hoga_core::{Error, ErrorKind, Result};
use reqwest::Url;

use crate::environment::Environment;

const PAPER_BASE_URL: &str = "https://openapivts.koreainvestment.com:29443";
const LIVE_BASE_URL: &str = "https://openapi.koreainvestment.com:9443";

/// 연결을 맺는 데 허용하는 시간의 기본값 (KIS-HTTP-20).
pub(crate) const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// 요청 한 번에 허용하는 시간의 기본값 (KIS-HTTP-20).
pub(crate) const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// 이 시간 동안 쓰이지 않은 연결은 다시 쓰지 않는다 (KIS-HTTP-10).
pub(crate) const DEFAULT_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(3);

/// 접속 주소. 만들 때 검증하므로, 이 값이 있으면 `https`이거나 루프백으로 가는 `http`다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BaseUrl(Url);

impl BaseUrl {
    /// 환경의 공식 접속 주소 (KIS-HTTP-1).
    pub(crate) fn for_environment(environment: Environment) -> Result<Self> {
        Self::parse(match environment {
            Environment::Paper => PAPER_BASE_URL,
            Environment::Live => LIVE_BASE_URL,
        })
    }

    /// 주소의 표기. 같은 서버는 항상 같은 표기가 된다.
    pub(crate) fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// 사용자가 준 접속 주소를 검증한다 (KIS-HTTP-2).
    pub(crate) fn parse(text: &str) -> Result<Self> {
        let url = Url::parse(text).map_err(|_| invalid("주소 형식이 아닙니다"))?;
        let loopback = match url.host() {
            Some(url::Host::Domain(domain)) => domain == "localhost",
            Some(url::Host::Ipv4(address)) => address.is_loopback(),
            Some(url::Host::Ipv6(address)) => address.is_loopback(),
            None => return Err(invalid("호스트가 없습니다")),
        };
        match url.scheme() {
            "https" => {}
            "http" if loopback => {}
            "http" => {
                return Err(invalid(
                    "http는 루프백 주소에만 쓸 수 있습니다. https 주소를 쓰세요",
                ));
            }
            _ => return Err(invalid("https 주소여야 합니다")),
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(invalid("주소에 사용자 정보를 넣을 수 없습니다"));
        }
        if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
            return Err(invalid("주소에는 경로, 쿼리, 조각을 넣을 수 없습니다"));
        }
        Ok(Self(url))
    }

    /// 경로와 쿼리 파라미터를 붙인 주소. 값은 퍼센트 인코딩된다 (KIS-HTTP-5).
    pub(crate) fn join(&self, path: &str, query: &[(&'static str, String)]) -> Url {
        let mut url = self.0.clone();
        url.set_path(path);
        if !query.is_empty() {
            url.query_pairs_mut()
                .extend_pairs(query.iter().map(|(name, value)| (*name, value.as_str())));
        }
        url
    }
}

fn invalid(reason: &str) -> Error {
    // 주소 자체는 메시지에 넣지 않는다. 사용자 정보가 들어 있을 수 있다.
    Error::new(
        ErrorKind::Configuration,
        format!("접속 주소가 잘못되었습니다: {reason}"),
    )
}

/// 조회 요청의 재시도 정책.
///
/// 주문, 정정, 취소에는 적용되지 않는다. 그 요청들은 어떤 경우에도 다시 보내지 않는다.
///
/// 통신 실패와 호출 제한 거부에서만 재시도한다. 재시도 사이의 간격은 `base_delay`에서
/// 시작해 시도마다 두 배가 되고 `max_delay`를 넘지 않으며, 간격마다 0~50%의 무작위
/// 값을 더한다.
///
/// ```
/// use std::num::NonZeroU32;
/// use std::time::Duration;
///
/// use hoga_kis::RetryPolicy;
///
/// // 처음 한 번을 포함해 최대 5번, 200ms에서 시작해 2초까지.
/// let policy = RetryPolicy::new(
///     NonZeroU32::new(5).ok_or("0은 쓸 수 없다")?,
///     Duration::from_millis(200),
///     Duration::from_secs(2),
/// );
/// assert_eq!(policy.max_attempts().get(), 5);
/// assert_eq!(RetryPolicy::none().max_attempts().get(), 1);
/// # Ok::<(), &str>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryPolicy {
    max_attempts: NonZeroU32,
    base_delay: Duration,
    max_delay: Duration,
}

impl RetryPolicy {
    /// 재시도하지 않는다.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            max_attempts: NonZeroU32::MIN,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        }
    }

    /// 처음 한 번을 포함해 최대 `max_attempts`번 보낸다.
    #[must_use]
    pub const fn new(max_attempts: NonZeroU32, base_delay: Duration, max_delay: Duration) -> Self {
        Self {
            max_attempts,
            base_delay,
            max_delay,
        }
    }

    /// 처음 한 번을 포함한 최대 시도 횟수.
    #[must_use]
    pub const fn max_attempts(&self) -> NonZeroU32 {
        self.max_attempts
    }

    /// `failed_attempts`번 실패한 뒤 다음 시도까지 기다릴 시간. 무작위 값을 더하기 전이다.
    pub(crate) fn backoff(&self, failed_attempts: u32) -> Duration {
        let doublings = failed_attempts.saturating_sub(1).min(31);
        self.base_delay
            .saturating_mul(1_u32 << doublings)
            .min(self.max_delay)
    }

    /// [`backoff`](Self::backoff)에 0~50%의 무작위 값을 더한 시간 (KIS-HTTP-51).
    pub(crate) fn delay(&self, failed_attempts: u32) -> Duration {
        let backoff = self.backoff(failed_attempts);
        // 표준 라이브러리의 해시 시드를 난수로 쓴다. 암호학적 품질은 필요 없고, 여러
        // 클라이언트의 재시도가 같은 순간에 몰리지 않게 흩는 용도다.
        let random = RandomState::new().build_hasher().finish();
        let permille = u32::try_from(random % 501).unwrap_or(0);
        backoff.saturating_add(backoff.saturating_mul(permille) / 1000)
    }
}

impl Default for RetryPolicy {
    /// 최대 3번(재시도 2번), 500ms에서 4초까지 (KIS-HTTP-52).
    fn default() -> Self {
        Self {
            max_attempts: NonZeroU32::MIN.saturating_add(2),
            base_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(4),
        }
    }
}

/// HTTP 계층이 받는 설정. 만들 때 검증한다.
#[derive(Debug, Clone)]
pub(crate) struct HttpConfig {
    pub(crate) base_url: BaseUrl,
    pub(crate) connect_timeout: Duration,
    pub(crate) request_timeout: Duration,
    pub(crate) pool_idle_timeout: Duration,
    pub(crate) retry: RetryPolicy,
}

impl HttpConfig {
    /// 기본값으로 만든다.
    pub(crate) fn new(base_url: BaseUrl) -> Self {
        Self {
            base_url,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            pool_idle_timeout: DEFAULT_POOL_IDLE_TIMEOUT,
            retry: RetryPolicy::default(),
        }
    }

    /// 시간 제한이 0이면 `Configuration` 오류다 (KIS-HTTP-20).
    pub(crate) fn validate(&self) -> Result<()> {
        if self.connect_timeout.is_zero() {
            return Err(Error::new(
                ErrorKind::Configuration,
                "연결 시간 제한은 0일 수 없습니다",
            ));
        }
        if self.request_timeout.is_zero() {
            return Err(Error::new(
                ErrorKind::Configuration,
                "요청 시간 제한은 0일 수 없습니다",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kis_http_1_each_environment_has_its_official_address() {
        let paper = BaseUrl::for_environment(Environment::Paper).unwrap();
        let live = BaseUrl::for_environment(Environment::Live).unwrap();

        assert_eq!(
            paper.join("/x", &[]).as_str(),
            "https://openapivts.koreainvestment.com:29443/x"
        );
        assert_eq!(
            live.join("/x", &[]).as_str(),
            "https://openapi.koreainvestment.com:9443/x"
        );
    }

    #[test]
    fn kis_http_2_https_and_loopback_http_are_accepted() {
        for text in [
            "https://example.com",
            "https://example.com:8443/",
            "http://127.0.0.1:8080",
            "http://localhost:8080",
            "http://[::1]:8080",
        ] {
            assert!(BaseUrl::parse(text).is_ok(), "{text}");
        }
    }

    #[test]
    fn kis_http_2_other_addresses_are_configuration_errors() {
        for text in [
            "http://example.com",
            "http://192.168.0.10:8080",
            "http://localhost.example.com",
            "ws://127.0.0.1:8080",
            "ftp://example.com",
            "https://user:password@example.com",
            "https://example.com/api",
            "https://example.com/?a=1",
            "https://example.com/#x",
            "example.com",
            "",
        ] {
            let error = BaseUrl::parse(text).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Configuration, "{text}");
            assert!(!error.to_string().contains("password"), "{text}");
        }
    }

    #[test]
    fn kis_http_5_query_values_are_percent_encoded() {
        let base = BaseUrl::parse("http://127.0.0.1:1").unwrap();

        let url = base.join(
            "/uapi/quote",
            &[
                ("CODE", "005930".to_owned()),
                ("NAME", "a b&c=d/한".to_owned()),
            ],
        );

        assert_eq!(
            url.as_str(),
            "http://127.0.0.1:1/uapi/quote?CODE=005930&NAME=a+b%26c%3Dd%2F%ED%95%9C"
        );
        assert_eq!(base.join("/p", &[]).as_str(), "http://127.0.0.1:1/p");
    }

    #[test]
    fn kis_http_20_zero_timeouts_are_configuration_errors() {
        let base = BaseUrl::parse("http://127.0.0.1:1").unwrap();
        let defaults = HttpConfig::new(base);
        assert!(defaults.validate().is_ok());
        assert_eq!(defaults.connect_timeout, Duration::from_secs(10));
        assert_eq!(defaults.request_timeout, Duration::from_secs(30));

        let mut no_connect = defaults.clone();
        no_connect.connect_timeout = Duration::ZERO;
        let mut no_request = defaults;
        no_request.request_timeout = Duration::ZERO;

        for config in [no_connect, no_request] {
            assert_eq!(
                config.validate().unwrap_err().kind(),
                ErrorKind::Configuration
            );
        }
    }

    #[test]
    fn kis_http_51_backoff_doubles_up_to_the_maximum() {
        let policy = RetryPolicy::new(
            NonZeroU32::new(10).unwrap(),
            Duration::from_millis(500),
            Duration::from_secs(4),
        );

        let backoffs: Vec<_> = (1..=6).map(|n| policy.backoff(n).as_millis()).collect();

        assert_eq!(backoffs, [500, 1000, 2000, 4000, 4000, 4000]);
        assert_eq!(policy.backoff(u32::MAX), Duration::from_secs(4));
    }

    #[test]
    fn kis_http_51_jitter_adds_between_0_and_50_percent() {
        let policy = RetryPolicy::default();

        for _ in 0..200 {
            let delay = policy.delay(1);
            assert!(delay >= Duration::from_millis(500), "{delay:?}");
            assert!(delay <= Duration::from_millis(750), "{delay:?}");
        }
    }

    #[test]
    fn kis_http_52_default_policy_is_three_attempts_from_500ms_to_4s() {
        let policy = RetryPolicy::default();

        assert_eq!(policy.max_attempts().get(), 3);
        assert_eq!(policy.backoff(1), Duration::from_millis(500));
        assert_eq!(policy.backoff(9), Duration::from_secs(4));
    }
}
