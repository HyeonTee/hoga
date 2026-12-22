//! Sends token issuance requests (KIWOOM-AUTH-10, KIWOOM-AUTH-14).
//!
//! The rate limiter and the issuance interval are not this module's concern. The caller
//! (`tokens`) calls [`Issuer::issue`] after it has been given its turn.

mod parse;

use std::sync::Arc;
use std::time::{Duration, Instant};

use hoga_core::{BoxFuture, Error, ErrorKind, Result, StoredToken};
pub(crate) use parse::latest_expiry;
use parse::parse_issue_response;
use reqwest::header;
use serde::Serialize;

use crate::credentials::Keys;
use crate::http::{self, HttpConfig, Judgement};
use crate::tokens::{Clock, Issuer};

const ISSUE_PATH: &str = "/oauth2/token";

/// The API ID of token issuance. The rate limiter counts calls per API ID.
pub(crate) const ISSUE_API_ID: &str = "au10001";

/// The most bytes read from the body of an issuance response. Measured responses are about
/// 250 bytes.
const MAX_BODY_BYTES: usize = 64 * 1024;

#[derive(Serialize)]
struct IssueRequest<'a> {
    grant_type: &'static str,
    appkey: &'a str,
    secretkey: &'a str,
}

/// Asks Kiwoom to issue a token.
pub(crate) struct HttpIssuer {
    /// Keeps no connections. The HTTP library resends a request on its own after hitting a
    /// dropped connection only on a reused connection (KIWOOM-AUTH-14).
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

    async fn issue_once(&self) -> Result<StoredToken> {
        let body = serde_json::to_vec(&IssueRequest {
            grant_type: "client_credentials",
            appkey: self.keys.app_key(),
            secretkey: self.keys.app_secret(),
        })
        .map_err(|_| {
            Error::new(
                ErrorKind::InvalidRequest,
                "cannot build the token issuance request",
            )
        })?;

        let mut response = self
            .client
            .post(self.url.clone())
            .header(header::CONTENT_TYPE, http::CONTENT_TYPE)
            .header(header::CONNECTION, "close")
            .body(body)
            .timeout(self.request_timeout)
            .send()
            .await
            .map_err(|error| http::transport_error("token issuance request failed", error))?;

        let status = response.status().as_u16();
        let body = http::read_body(&mut response, MAX_BODY_BYTES).await?;
        // A refusal can arrive with HTTP 200, so the body is judged before it is parsed.
        match http::judge(status, &body) {
            Judgement::Success => parse_issue_response(&body, self.clock.now()),
            Judgement::Rejected(error) | Judgement::Unjudged(error) => Err(error),
        }
    }
}

impl Issuer for HttpIssuer {
    fn issue(&self) -> BoxFuture<'_, Result<StoredToken>> {
        Box::pin(async move {
            let started = Instant::now();
            let result = self.issue_once().await;
            // The token, app key and app secret are never logged (ADR-0011).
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
