//! Settings of the HTTP layer (KIS-HTTP-1, 2, 20, 50 to 53).

use std::time::Duration;

use hoga_core::{Error, ErrorKind, Result, RetryPolicy};
use reqwest::Url;

use crate::environment::Site;

const PAPER_BASE_URL: &str = "https://openapivts.koreainvestment.com:29443";
const LIVE_BASE_URL: &str = "https://openapi.koreainvestment.com:9443";

/// The default time allowed for establishing a connection (KIS-HTTP-20).
pub(crate) const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The default time allowed for one request (KIS-HTTP-20).
pub(crate) const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// A connection left unused for this long is not reused (KIS-HTTP-10).
pub(crate) const DEFAULT_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(3);

/// An endpoint address. It is validated on construction, so a value of this type is either
/// `https` or `http` to loopback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BaseUrl(Url);

impl BaseUrl {
    /// The official endpoint of an environment (KIS-HTTP-1).
    pub(crate) fn official(site: Site) -> Result<Self> {
        Self::parse(match site {
            Site::Paper => PAPER_BASE_URL,
            Site::Live => LIVE_BASE_URL,
        })
    }

    /// Whether this address is the official server of that environment. The port must match
    /// too.
    pub(crate) fn is_official(&self, site: Site) -> bool {
        Self::official(site).is_ok_and(|official| official == *self)
    }

    /// The address as text. The same server always yields the same text.
    pub(crate) fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Validates an endpoint address given by the user (KIS-HTTP-2).
    pub(crate) fn parse(text: &str) -> Result<Self> {
        let url = Url::parse(text).map_err(|_| invalid("not a valid URL"))?;
        let loopback = match url.host() {
            Some(url::Host::Domain(domain)) => domain == "localhost",
            Some(url::Host::Ipv4(address)) => address.is_loopback(),
            Some(url::Host::Ipv6(address)) => address.is_loopback(),
            None => return Err(invalid("it has no host")),
        };
        match url.scheme() {
            "https" => {}
            "http" if loopback => {}
            "http" => {
                return Err(invalid(
                    "http is allowed only for loopback addresses; use an https address",
                ));
            }
            _ => return Err(invalid("it must be an https address")),
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(invalid("it must not contain user information"));
        }
        if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
            return Err(invalid("it must not contain a path, query or fragment"));
        }
        Ok(Self(url))
    }

    /// The address with a path and query parameters added. Values are percent-encoded
    /// (KIS-HTTP-5).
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
    // The address itself is kept out of the message. It may contain user information.
    Error::new(
        ErrorKind::Configuration,
        format!("invalid endpoint address: {reason}"),
    )
}

/// The settings the HTTP layer takes. They are validated on construction.
#[derive(Debug, Clone)]
pub(crate) struct HttpConfig {
    pub(crate) base_url: BaseUrl,
    pub(crate) connect_timeout: Duration,
    pub(crate) request_timeout: Duration,
    pub(crate) pool_idle_timeout: Duration,
    pub(crate) retry: RetryPolicy,
}

impl HttpConfig {
    /// Creates the settings with default values.
    pub(crate) fn new(base_url: BaseUrl) -> Self {
        Self {
            base_url,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            pool_idle_timeout: DEFAULT_POOL_IDLE_TIMEOUT,
            retry: RetryPolicy::default(),
        }
    }

    /// A zero timeout is a `Configuration` error (KIS-HTTP-20).
    pub(crate) fn validate(&self) -> Result<()> {
        if self.connect_timeout.is_zero() {
            return Err(Error::new(
                ErrorKind::Configuration,
                "the connect timeout must not be zero",
            ));
        }
        if self.request_timeout.is_zero() {
            return Err(Error::new(
                ErrorKind::Configuration,
                "the request timeout must not be zero",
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
