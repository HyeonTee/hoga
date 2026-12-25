//! Settings of the HTTP layer (TRANSPORT-HTTP-2, 5, 20).

use std::time::Duration;

use hoga_core::{Error, ErrorKind, Result, RetryPolicy};
use reqwest::Url;

/// The default time allowed for establishing a connection (TRANSPORT-HTTP-20).
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The default time allowed for one request (TRANSPORT-HTTP-20).
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// A connection left unused for this long is not reused (TRANSPORT-HTTP-10).
pub const DEFAULT_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(3);

/// An endpoint address. It is validated on construction, so a value of this type is either
/// `https` or `http` to loopback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseUrl(Url);

impl BaseUrl {
    /// The address as text. The same server always yields the same text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Validates an endpoint address given by the user (TRANSPORT-HTTP-2).
    pub fn parse(text: &str) -> Result<Self> {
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
    /// (TRANSPORT-HTTP-5).
    #[must_use]
    pub fn join(&self, path: &str, query: &[(&'static str, String)]) -> Url {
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
pub struct HttpConfig {
    /// The endpoint requests go to.
    pub base_url: BaseUrl,
    /// The time allowed for establishing a connection.
    pub connect_timeout: Duration,
    /// The time allowed for one request.
    pub request_timeout: Duration,
    /// A connection left unused for this long is not reused.
    pub pool_idle_timeout: Duration,
    /// How queries are retried.
    pub retry: RetryPolicy,
}

impl HttpConfig {
    /// Creates the settings with default values.
    #[must_use]
    pub fn new(base_url: BaseUrl) -> Self {
        Self {
            base_url,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            pool_idle_timeout: DEFAULT_POOL_IDLE_TIMEOUT,
            retry: RetryPolicy::default(),
        }
    }

    /// A zero timeout is a `Configuration` error (TRANSPORT-HTTP-20).
    pub fn validate(&self) -> Result<()> {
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
    fn transport_http_2_https_and_loopback_http_are_accepted() {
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
    fn transport_http_2_other_addresses_are_configuration_errors() {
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
    fn transport_http_5_query_values_are_percent_encoded() {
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
    fn transport_http_20_zero_timeouts_are_configuration_errors() {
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
