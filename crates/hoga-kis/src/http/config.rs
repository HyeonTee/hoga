//! HTTP 계층의 설정 (KIS-HTTP-1, 2, 20, 50 ~ 53).

use std::time::Duration;

use hoga_core::{Error, ErrorKind, Result, RetryPolicy};
use reqwest::Url;

use crate::environment::Site;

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
    pub(crate) fn official(site: Site) -> Result<Self> {
        Self::parse(match site {
            Site::Paper => PAPER_BASE_URL,
            Site::Live => LIVE_BASE_URL,
        })
    }

    /// 이 주소가 그 환경의 공식 서버인지. 포트까지 같아야 한다.
    pub(crate) fn is_official(&self, site: Site) -> bool {
        Self::official(site).is_ok_and(|official| official == *self)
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
        let paper = BaseUrl::official(Site::Paper).unwrap();
        let live = BaseUrl::official(Site::Live).unwrap();

        assert!(paper.is_official(Site::Paper));
        assert!(!paper.is_official(Site::Live));
        assert!(
            BaseUrl::parse(LIVE_BASE_URL)
                .unwrap()
                .is_official(Site::Live)
        );
        assert!(
            !BaseUrl::parse("https://openapi.koreainvestment.com")
                .unwrap()
                .is_official(Site::Live)
        );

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
}
