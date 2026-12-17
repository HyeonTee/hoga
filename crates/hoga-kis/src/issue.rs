//! 토큰 발급 요청을 보내는 곳 (KIS-AUTH-10, KIS-AUTH-14).
//!
//! 호출 제한기와 발급 간격은 이 모듈의 일이 아니다. 부르는 쪽(`tokens`)이 차례를 받은
//! 뒤에 [`Issuer::issue`]를 부른다.

mod parse;

use std::sync::Arc;
use std::time::{Duration, Instant};

use hoga_core::broker::ErrorExt;
use hoga_core::{BoxFuture, Error, ErrorKind, Result, StoredToken};
pub(crate) use parse::latest_expiry;
use parse::parse_issue_response;
use reqwest::header;
use serde::Serialize;

use crate::credentials::Keys;
use crate::http::{self, HttpConfig, Judgement};
use crate::tokens::{Clock, Issuer};

const ISSUE_PATH: &str = "/oauth2/tokenP";

/// 한국투자증권이 발급 제한으로 거부할 때의 코드.
pub(crate) const ISSUE_LIMITED: &str = "EGW00133";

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
            appsecret: self.keys.app_secret(),
        })
        .map_err(|_| {
            Error::new(
                ErrorKind::InvalidRequest,
                "토큰 발급 요청을 만들 수 없습니다",
            )
        })?;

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
        let body = http::read_body(&mut response, MAX_BODY_BYTES).await?;
        if status == 200 {
            parse_issue_response(&body, self.clock.now())
        } else {
            Err(rejection(status, &body))
        }
    }
}

/// 200이 아닌 발급 응답을 오류로 바꾼다. 다른 요청과 같은 표로 분류한다 (KIS-HTTP-33).
pub(crate) fn rejection(status: u16, body: &[u8]) -> Error {
    match http::judge(status, body) {
        // 발급 제한은 무엇을 기다려야 하는지 알려 준다 (KIS-AUTH-26).
        Judgement::Rejected(error) => match error.broker() {
            Some(broker) if broker.code() == ISSUE_LIMITED => Error::new(
                error.kind(),
                "토큰 발급이 거부되었습니다. 발급은 1분에 한 번으로 제한됩니다",
            )
            .with_broker(broker.clone()),
            Some(_) | None => error,
        },
        Judgement::Unjudged(error) => error,
        // 성공은 HTTP 200에서만 나오므로 여기에 오지 않는다.
        Judgement::Success => Error::new(
            ErrorKind::Decode,
            format!("토큰 발급 응답을 판정할 수 없습니다 (HTTP {status})"),
        )
        .with_http_status(status),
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
