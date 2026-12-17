//! 토큰 발급 요청을 보내는 곳 (KIS-AUTH-10, KIS-AUTH-14).

use std::sync::Arc;
use std::time::{Duration, Instant};

use hoga_core::{BoxFuture, Error, ErrorKind, Result, StoredToken};
use reqwest::header;
use serde::Serialize;

use crate::auth::{classify_issue_error, parse_issue_response};
use crate::credentials::Credentials;
use crate::http::{self, HttpConfig, Limiter, RequestClass};
use crate::tokens::{Clock, Issuer};

const ISSUE_PATH: &str = "/oauth2/tokenP";

/// 발급 응답에서 읽는 본문의 최대 크기. 실측한 응답은 500바이트 안팎이다.
const MAX_BODY_BYTES: usize = 64 * 1024;

#[derive(Serialize)]
struct IssueRequest<'a> {
    grant_type: &'static str,
    appkey: &'a str,
    appsecret: &'a str,
}

/// 한국투자증권에 토큰 발급을 요청한다.
pub(crate) struct HttpIssuer {
    /// 연결을 보관하지 않는다. HTTP 라이브러리가 끊긴 연결을 만나 요청을 스스로 다시
    /// 보내는 것은 재사용한 연결에서만 일어난다 (KIS-AUTH-14).
    client: reqwest::Client,
    url: reqwest::Url,
    credentials: Credentials,
    request_timeout: Duration,
    limiter: Arc<dyn Limiter>,
    clock: Arc<dyn Clock>,
}

impl HttpIssuer {
    pub(crate) fn new(
        config: &HttpConfig,
        credentials: Credentials,
        limiter: Arc<dyn Limiter>,
        clock: Arc<dyn Clock>,
    ) -> Result<Self> {
        config.validate()?;
        let client = http::client_builder(config)?
            .pool_max_idle_per_host(0)
            .build()
            .map_err(http::client_error)?;
        Ok(Self {
            client,
            url: config.base_url.join(ISSUE_PATH, &[]),
            credentials,
            request_timeout: config.request_timeout,
            limiter,
            clock,
        })
    }

    async fn issue_once(&self) -> Result<StoredToken> {
        let body = serde_json::to_vec(&IssueRequest {
            grant_type: "client_credentials",
            appkey: self.credentials.app_key(),
            appsecret: self.credentials.app_secret(),
        })
        .map_err(|_| {
            Error::new(
                ErrorKind::InvalidRequest,
                "토큰 발급 요청을 만들 수 없습니다",
            )
        })?;
        // 발급 요청도 호출 제한기를 거친다 (ADR-0009). 토큰이 없으면 다른 요청도 나갈 수
        // 없으므로 먼저 나가는 쪽으로 기다린다.
        self.limiter.acquire(RequestClass::Mutation).await?;

        let mut response = self
            .client
            .post(self.url.clone())
            .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
            .header(header::CONNECTION, "close")
            .body(body)
            .timeout(self.request_timeout)
            .send()
            .await
            .map_err(|error| http::transport_error("토큰 발급 요청에 실패했습니다", error))?;

        let status = response.status().as_u16();
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    if body.len().saturating_add(chunk.len()) > MAX_BODY_BYTES {
                        return Err(Error::new(
                            ErrorKind::Decode,
                            format!("토큰 발급 응답이 너무 큽니다 (HTTP {status})"),
                        ));
                    }
                    body.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(error) => {
                    return Err(http::transport_error(
                        "토큰 발급 응답을 받는 중에 실패했습니다",
                        error,
                    ));
                }
            }
        }

        if status == 200 {
            parse_issue_response(&body, self.clock.now())
        } else {
            Err(classify_issue_error(status, &body))
        }
    }
}

impl Issuer for HttpIssuer {
    fn issue(&self) -> BoxFuture<'_, Result<StoredToken>> {
        Box::pin(async move {
            let started = Instant::now();
            let result = self.issue_once().await;
            // 토큰, 앱 키, 시크릿은 기록하지 않는다 (ADR-0011).
            match &result {
                Ok(token) => tracing::debug!(
                    elapsed_ms = http::duration_millis(started.elapsed()),
                    expires_at = %token.expires_at(),
                    "토큰을 발급받았습니다"
                ),
                Err(error) => tracing::warn!(
                    elapsed_ms = http::duration_millis(started.elapsed()),
                    kind = ?error.kind(),
                    code = error.broker().map(hoga_core::BrokerError::code),
                    "토큰 발급에 실패했습니다"
                ),
            }
            result
        })
    }
}

#[cfg(test)]
mod tests;
