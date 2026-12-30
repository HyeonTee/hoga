//! Sends token issuance requests (TOSS-AUTH-10, TOSS-AUTH-14).
//!
//! The rate limiter and the issuance interval are not this module's concern. The caller
//! (`tokens`) calls [`Issuer::issue`] after it has been given its turn.

mod parse;

use std::sync::Arc;
use std::time::{Duration, Instant};

use hoga_core::{BoxFuture, Result, StoredToken};
use hoga_transport::tokens::{Clock, Issuer};
use parse::{parse_issue_response, parse_refusal};
use reqwest::header;

use crate::credentials::Keys;
use crate::http::{self, Group, HttpConfig};

const ISSUE_PATH: &str = "/oauth2/token";
const CONTENT_TYPE: &str = "application/x-www-form-urlencoded";

/// The group token issuance is limited in. The rate limiter is found by its name.
pub(crate) const ISSUE_GROUP: Group = Group::Auth;

/// The most bytes read from the body of an issuance response. A token is well under a
/// kilobyte.
const MAX_BODY_BYTES: usize = 64 * 1024;

/// Asks Toss Securities to issue a token.
pub(crate) struct HttpIssuer {
    /// Keeps no connections. The HTTP library resends a request on its own after hitting a
    /// dropped connection only on a reused connection (TOSS-AUTH-14).
    client: reqwest::Client,
    url: reqwest::Url,
    keys: Keys,
    request_timeout: Duration,
    clock: Arc<dyn Clock>,
}

impl HttpIssuer {
    pub(crate) fn new(config: &HttpConfig, keys: Keys, clock: Arc<dyn Clock>) -> Result<Self> {
        config.validate()?;
        let client = http::client_builder(config)?
            .pool_max_idle_per_host(0)
            .build()
            .map_err(http::client_error)?;
        Ok(Self {
            client,
            url: config.base_url.join(ISSUE_PATH, &[]),
            keys,
            request_timeout: config.request_timeout,
            clock,
        })
    }

    /// The form sent as the body, each value percent-encoded (TOSS-AUTH-10).
    fn form(&self) -> String {
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "client_credentials")
            .append_pair("client_id", self.keys.client_id())
            .append_pair("client_secret", self.keys.client_secret())
            .finish()
    }

    async fn issue_once(&self) -> Result<StoredToken> {
        // The lifetime is counted from before the request goes out, which keeps the expiry
        // on the early side (TOSS-AUTH-12).
        let sent_at = self.clock.now();
        let mut response = self
            .client
            .post(self.url.clone())
            .header(header::CONTENT_TYPE, CONTENT_TYPE)
            .header(header::CONNECTION, "close")
            .body(self.form())
            .timeout(self.request_timeout)
            .send()
            .await
            .map_err(|error| http::transport_error("token issuance request failed", error))?;

        let status = response.status().as_u16();
        let body = http::read_body(&mut response, MAX_BODY_BYTES).await?;
        if status == 200 {
            parse_issue_response(&body, sent_at, self.clock.now())
        } else {
            Err(parse_refusal(status, &body))
        }
    }
}

impl Issuer for HttpIssuer {
    fn issue(&self) -> BoxFuture<'_, Result<StoredToken>> {
        Box::pin(async move {
            let started = Instant::now();
            let result = self.issue_once().await;
            // The token, client ID and client secret are never logged (ADR-0011).
            match &result {
                Ok(token) => tracing::debug!(
                    elapsed_ms = http::duration_millis(started.elapsed()),
                    expires_at = %token.expires_at(),
                    "token issued"
                ),
                Err(error) => tracing::warn!(
                    elapsed_ms = http::duration_millis(started.elapsed()),
                    kind = ?error.kind(),
                    code = error.broker().map(hoga_core::BrokerError::code),
                    "token issuance failed"
                ),
            }
            result
        })
    }
}

#[cfg(test)]
mod tests;
