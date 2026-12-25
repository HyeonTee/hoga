//! What every HTTP client of a broker crate is built from: the TLS settings, the client
//! settings, reading a body with a size limit, and turning HTTP library errors into
//! [`hoga_core::Error`].

use std::sync::Arc;
use std::time::Duration;

use hoga_core::broker::ErrorExt;
use hoga_core::{Error, ErrorKind, Result};

use super::HttpConfig;

/// The settings common to every client (TRANSPORT-HTTP-4, 6, 7, 8).
///
/// # Errors
///
/// A `Configuration` error if the TLS configuration cannot be built.
pub fn client_builder(
    config: &HttpConfig,
    user_agent: &'static str,
) -> Result<reqwest::ClientBuilder> {
    Ok(reqwest::Client::builder()
        .tls_backend_preconfigured(tls_config()?)
        .http1_only()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .retry(reqwest::retry::never())
        .connect_timeout(config.connect_timeout)
        .tcp_nodelay(true)
        .user_agent(user_agent))
}

/// The rustls configuration. The crypto provider is `ring` and the trusted certificates are
/// the bundled list (ADR-0012).
///
/// # Errors
///
/// A `Configuration` error if the provider does not support the default protocol versions.
pub fn tls_config() -> Result<rustls::ClientConfig> {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    #[expect(
        deprecated,
        reason = "rustls deprecated the ring provider because it has no post-quantum algorithms. ADR-0012 chose ring, so it stays until that decision is revisited"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| {
            Error::new(
                ErrorKind::Configuration,
                "cannot build the TLS configuration",
            )
            .with_source(error)
        })?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(config)
}

/// The error for an HTTP client that could not be built.
#[must_use]
pub fn client_error(error: reqwest::Error) -> Error {
    Error::new(ErrorKind::Configuration, "cannot build the HTTP client")
        .with_source(error.without_url())
}

/// The URL is stripped from an HTTP library error before it is attached (TRANSPORT-HTTP-62).
#[must_use]
pub fn transport_error(what: &str, error: reqwest::Error) -> Error {
    let timeout = error.is_timeout();
    let connect = error.is_connect();
    let message = if timeout {
        format!("{what}: timed out")
    } else {
        what.to_owned()
    };
    let mut converted = Error::new(ErrorKind::Transport, message);
    if timeout {
        converted = converted.timed_out();
    } else if connect {
        converted = converted.not_connected();
    }
    converted.with_source(error.without_url())
}

/// Reads up to `limit` bytes of the response body (TRANSPORT-HTTP-23).
///
/// Queries, mutations and token issuance share it. Errors never carry the body.
///
/// # Errors
///
/// A `Decode` error if the body is larger than `limit`, and a `Transport` error if receiving
/// it fails.
pub async fn read_body(response: &mut reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    let status = response.status().as_u16();
    let too_large = || {
        Error::new(
            ErrorKind::Decode,
            format!("response body is too large (HTTP {status})"),
        )
        .with_http_status(status)
    };
    let declared = response.content_length().unwrap_or(0);
    if !usize::try_from(declared).is_ok_and(|declared| declared <= limit) {
        return Err(too_large());
    }
    let mut body = Vec::with_capacity(usize::try_from(declared).unwrap_or(0));
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if body.len().saturating_add(chunk.len()) > limit {
                    return Err(too_large());
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => return Ok(body),
            Err(error) => {
                return Err(
                    transport_error("failed while receiving the response body", error)
                        .with_http_status(status),
                );
            }
        }
    }
}

/// A duration as whole milliseconds, for logs.
#[must_use]
pub fn duration_millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
