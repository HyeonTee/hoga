//! Issues the connection key of the realtime connection (KIS-RT-4).

use std::sync::Arc;
use std::time::Duration;

use hoga_core::{Error, ErrorKind, Result, Secret};
use reqwest::header;
use serde::{Deserialize, Serialize};

use crate::credentials::Keys;
use crate::http::{self, HttpConfig, Limiter, RequestClass};
use crate::issue::rejection;

const APPROVAL_PATH: &str = "/oauth2/Approval";

/// The name the rate limiter is given for this request.
const APPROVAL_API: &str = "Approval";

/// The most bytes read from the body of a response. A measured response is about 60 bytes.
const MAX_BODY_BYTES: usize = 16 * 1024;

/// The body of the request. Note that the app secret goes under `secretkey` here, not under
/// `appsecret` as in token issuance.
#[derive(Serialize)]
struct ApprovalRequest<'a> {
    grant_type: &'static str,
    appkey: &'a str,
    secretkey: &'a str,
}

#[derive(Deserialize)]
struct ApprovalResponse {
    approval_key: Option<String>,
}

/// Asks Korea Investment & Securities (KIS) for connection keys.
pub(crate) struct Approver {
    /// Keeps no connections, so that the HTTP library never resends the request on its own.
    client: reqwest::Client,
    url: reqwest::Url,
    keys: Keys,
    request_timeout: Duration,
    /// Issuance waits for its turn with the priority of token issuance (ADR-0009).
    limiter: Arc<dyn Limiter>,
}

impl Approver {
    pub(crate) fn new(config: &HttpConfig, keys: Keys, limiter: Arc<dyn Limiter>) -> Result<Self> {
        let client = http::client_builder(config)?
            .pool_max_idle_per_host(0)
            .build()
            .map_err(http::client_error)?;
        Ok(Self {
            client,
            url: config.base_url.join(APPROVAL_PATH, &[]),
            keys,
            request_timeout: config.request_timeout,
            limiter,
        })
    }

    /// Has a connection key issued. The request is sent once.
    pub(crate) async fn issue(&self) -> Result<Secret> {
        let body = serde_json::to_vec(&ApprovalRequest {
            grant_type: "client_credentials",
            appkey: self.keys.app_key(),
            secretkey: self.keys.app_secret(),
        })
        .map_err(|_| {
            Error::new(
                ErrorKind::InvalidRequest,
                "cannot build the connection key request",
            )
        })?;
        self.limiter
            .acquire(RequestClass::Issue, APPROVAL_API)
            .await?;

        let mut response = self
            .client
            .post(self.url.clone())
            .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
            .header(header::CONNECTION, "close")
            .body(body)
            .timeout(self.request_timeout)
            .send()
            .await
            .map_err(|error| http::transport_error("connection key request failed", error))?;

        let status = response.status().as_u16();
        let body = http::read_body(&mut response, MAX_BODY_BYTES).await?;
        if status != 200 {
            return Err(rejection(status, &body));
        }
        // The key is never logged and never put in an error (ADR-0011).
        serde_json::from_slice::<ApprovalResponse>(&body)
            .ok()
            .and_then(|response| response.approval_key)
            .filter(|key| !key.is_empty())
            .map(Secret::new)
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Decode,
                    "connection key response: field `approval_key` is missing or unreadable",
                )
            })
    }
}
