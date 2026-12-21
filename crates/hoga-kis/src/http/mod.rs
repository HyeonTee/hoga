//! HTTP 계층 (`docs/spec/kis-http.md`).
//!
//! 요청을 조회와 변경으로 나누어 보낸다. 조회는 연결을 재사용하고 설정에 따라
//! 재시도한다. 변경(주문, 정정, 취소)은 새 연결로 한 번만 보내고, 보내기 시작한 뒤에는
//! 호출한 쪽이 기다리기를 그만둬도 응답까지 받는다.
//!
//! 테스트 이름의 `kis_http_N`은 명세의 요구 사항 `KIS-HTTP-N`을 가리킨다.

mod config;
mod request;
mod response;
#[cfg(test)]
pub(crate) mod test_server;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) use config::{BaseUrl, HttpConfig};
use hoga_core::broker::ErrorExt;
use hoga_core::jiff::Timestamp;
use hoga_core::{BoxFuture, Error, ErrorKind, Priority, RateLimiter, Result, RetryPolicy};
pub(crate) use request::{Kind, Mutation, Query, Request};
use reqwest::header::{self, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, Url};
pub(crate) use response::{Judgement, is_token_rejected, judge};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::sync::oneshot;
use tracing::{Instrument, Span, field};

use crate::credentials::Keys;

/// 응답 본문의 최대 크기 (KIS-HTTP-23).
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

const USER_AGENT: &str = concat!("hoga-kis/", env!("CARGO_PKG_VERSION"));
const CONTENT_TYPE: &str = "application/json; charset=utf-8";

/// 요청에 붙일 접근 토큰을 주는 곳. 토큰의 발급과 갱신은 이 계층의 일이 아니다.
///
/// 요청마다 불리므로 동적 디스패치와 future 하나의 할당을 감수한다. 토큰을 얻는 곳을
/// 시험에서 바꾸기 위해서이며, 요청 하나의 왕복(수십 ms)에 비하면 무시할 만하다.
pub(crate) trait TokenSource: Send + Sync + 'static {
    /// 지금 쓸 수 있는 토큰으로 만든 `Authorization` 헤더 값. 디버그 출력에서 가려진다.
    fn authorization(&self) -> BoxFuture<'_, Result<HeaderValue>>;

    /// 증권사가 이 헤더 값의 토큰을 거부했음을 알린다 (KIS-AUTH-50). 그 토큰을 다시
    /// 내주지 않게 한다.
    fn rejected<'a>(&'a self, authorization: &'a HeaderValue) -> BoxFuture<'a, ()>;
}

/// 요청을 보내도 되는 때를 정하는 곳 (ADR-0009).
///
/// [`TokenSource`]와 같은 이유로 동적 디스패치를 쓴다.
pub(crate) trait Limiter: Send + Sync + 'static {
    /// 차례가 올 때까지 기다린다. 오류면 요청을 보내지 않는다.
    fn acquire(&self, class: RequestClass) -> BoxFuture<'_, Result<()>>;
}

/// 제한기가 우선순위를 정하는 데 쓰는 구분.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestClass {
    /// 조회.
    Query,
    /// 주문, 정정, 취소.
    Mutation,
    /// 토큰 발급. 토큰이 없으면 다른 요청도 나갈 수 없으므로 먼저 나간다.
    Issue,
}

impl RequestClass {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Query => "query",
            Self::Mutation => "mutation",
            Self::Issue => "issue",
        }
    }

    /// 제한기에서 기다릴 때의 순서. 변경과 발급이 조회보다 먼저 나간다 (KIS-HTTP-42).
    const fn priority(self) -> Priority {
        match self {
            Self::Query => Priority::Normal,
            Self::Mutation | Self::Issue => Priority::Urgent,
        }
    }
}

impl Limiter for RateLimiter {
    fn acquire(&self, class: RequestClass) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            RateLimiter::acquire(self, class.priority()).await?;
            Ok(())
        })
    }
}

/// 성공한 응답.
#[derive(Debug)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "주문 기능이 붙기 전이라 읽는 곳이 테스트뿐이다")
)]
pub(crate) struct Response<T> {
    /// 본문을 호출한 쪽의 타입으로 해석한 값.
    pub(crate) value: T,
    /// 응답의 `tr_cont` 헤더 (KIS-HTTP-36). 연속 조회에서 다음 쪽이 있는지 알려 준다.
    pub(crate) tr_cont: Option<String>,
    /// 변경 요청을 보내기 시작한 시각 (KIS-HTTP-58). 조회에는 없다.
    pub(crate) sent_at: Option<Timestamp>,
}

/// 성공으로 판정됐으나 아직 해석하지 않은 응답.
///
/// 본문을 빌려 쓰는 타입으로 해석할 수 있도록 본문을 들고 있는다.
#[derive(Debug)]
pub(crate) struct Raw {
    path: &'static str,
    body: Vec<u8>,
    tr_cont: Option<String>,
    sent_at: Option<Timestamp>,
}

impl Raw {
    /// 본문을 호출한 쪽의 타입으로 해석한다 (KIS-HTTP-35). 문자열은 본문에서 빌려 올 수
    /// 있다.
    pub(crate) fn decode<'a, T: Deserialize<'a>>(&'a self) -> Result<T> {
        serde_json::from_slice(&self.body).map_err(|error| {
            // serde의 메시지에는 본문의 값이 들어갈 수 있으므로 위치만 적는다.
            Error::new(
                ErrorKind::Decode,
                format!(
                    "{}의 응답을 해석하지 못했습니다 ({}행 {}열)",
                    self.path,
                    error.line(),
                    error.column()
                ),
            )
        })
    }

    /// 연속 조회의 다음 쪽이 있는지 (KIS-HTTP-36). `tr_cont`가 `M`이나 `F`이면 있다.
    pub(crate) fn has_next_page(&self) -> bool {
        matches!(self.tr_cont.as_deref(), Some("M" | "F"))
    }

    fn into_response<T: DeserializeOwned>(self) -> Result<Response<T>> {
        let value = self.decode()?;
        Ok(Response {
            value,
            tr_cont: self.tr_cont,
            sent_at: self.sent_at,
        })
    }
}

/// 변경 요청이 실패한 결과. 주문이 나가지 않았는지, 나갔는지 모르는지를 반드시 고른다.
///
/// `From<Error>`를 구현하지 않으므로, 변경 경로에서 오류를 `?`로 그냥 넘기는 코드는
/// 컴파일되지 않는다. 오류마다 어느 쪽인지 정해야 한다 (ADR-0007).
enum MutationFailure {
    /// 요청이 나가지 않았거나 증권사가 거부했다.
    NotPlaced(Error),
    /// 요청을 보내기 시작했으나 확정 응답을 받지 못했다.
    OutcomeUnknown(Error),
}

impl MutationFailure {
    fn into_error(self) -> Error {
        match self {
            Self::NotPlaced(error) => error.order_not_placed(),
            Self::OutcomeUnknown(error) => error,
        }
    }
}

/// 한국투자증권에 요청을 보내는 곳.
///
/// 복제본은 연결과 설정을 함께 쓴다. 모든 복제본이 해제되면 연결이 닫힌다.
#[derive(Clone)]
pub(crate) struct Transport {
    inner: Arc<Inner>,
}

struct Inner {
    base_url: BaseUrl,
    /// 조회용. 연결을 재사용한다 (KIS-HTTP-12).
    queries: reqwest::Client,
    /// 변경용. 연결을 보관하지 않으므로 요청마다 새 연결을 맺는다 (KIS-HTTP-11).
    mutations: reqwest::Client,
    request_timeout: Duration,
    retry: RetryPolicy,
    keys: Keys,
    tokens: Arc<dyn TokenSource>,
    limiter: Arc<dyn Limiter>,
}

/// 토큰 거부 뒤에 새 토큰으로 다시 보낼 기회 (KIS-AUTH-51).
#[derive(Clone, Copy)]
enum FreshToken {
    /// 아직 쓰지 않았다.
    Available,
    /// 이미 한 번 다시 보냈다.
    Used,
}

/// 요청과 응답을 한 번 주고받은 결과.
enum Exchange {
    /// 성공으로 판정된 응답.
    Success {
        body: Vec<u8>,
        tr_cont: Option<String>,
    },
    /// 증권사가 오류로 응답함. 요청은 처리되지 않았다.
    Rejected(Error),
    /// 연결을 맺지 못함. 요청은 나가지 않았다.
    NotConnected(Error),
    /// 보내기 시작했으나 성공인지 거부인지 판정하지 못함.
    Undetermined(Error),
}

impl Transport {
    pub(crate) fn new(
        config: &HttpConfig,
        keys: Keys,
        tokens: Arc<dyn TokenSource>,
        limiter: Arc<dyn Limiter>,
    ) -> Result<Self> {
        config.validate()?;
        let queries = client_builder(config)?
            .pool_idle_timeout(config.pool_idle_timeout)
            .build()
            .map_err(client_error)?;
        // 연결을 풀에 두지 않으면 다시 쓸 연결이 없다. HTTP 라이브러리가 끊긴 연결을
        // 만나 요청을 다시 보내는 것은 재사용한 연결에서만 일어난다.
        let mutations = client_builder(config)?
            .pool_max_idle_per_host(0)
            .build()
            .map_err(client_error)?;
        Ok(Self {
            inner: Arc::new(Inner {
                base_url: config.base_url.clone(),
                queries,
                mutations,
                request_timeout: config.request_timeout,
                retry: config.retry,
                keys,
                tokens,
                limiter,
            }),
        })
    }

    /// 조회 요청을 보내고 본문을 호출한 쪽의 타입으로 해석한다.
    #[cfg(test)]
    pub(crate) async fn query<T: DeserializeOwned>(
        &self,
        request: Request<Query>,
    ) -> Result<Response<T>> {
        self.query_raw(request).await?.into_response()
    }

    /// 조회 요청을 보낸다. 통신 실패와 호출 제한 거부에서는 정책에 따라 재시도한다
    /// (KIS-HTTP-50 ~ 53).
    ///
    /// 응답 타입마다 복제되지 않도록 해석은 호출한 쪽에 맡긴다.
    pub(crate) async fn query_raw(&self, request: Request<Query>) -> Result<Raw> {
        let Request {
            path,
            tr_id,
            payload,
        } = request;
        // 주소와 쿼리 문자열은 한 번만 만든다.
        let url = self.inner.base_url.join(path, &payload.params);
        let next_page = payload.next_page;
        let max_attempts = self.inner.retry.max_attempts().get();
        let mut attempt = 1_u32;
        // 토큰 거부 뒤의 재전송은 조회 한 번에 한 번뿐이다 (KIS-AUTH-51).
        let mut fresh_token = FreshToken::Available;
        loop {
            let span = request_span::<Query>(path, tr_id, attempt);
            let result = self
                .inner
                .query_once(&url, tr_id, next_page, &mut fresh_token)
                .instrument(span)
                .await;
            match result {
                Err(error) if error.is_retryable() && attempt < max_attempts => {
                    let delay = self.inner.retry.delay(attempt);
                    tracing::warn!(
                        path,
                        tr_id,
                        attempt,
                        kind = ?error.kind(),
                        delay_ms = duration_millis(delay),
                        "조회 요청이 실패해 다시 시도합니다"
                    );
                    tokio::time::sleep(delay).await;
                    attempt = attempt.saturating_add(1);
                }
                Err(error) => {
                    if attempt > 1 {
                        tracing::warn!(
                            path,
                            tr_id,
                            attempts = attempt,
                            kind = ?error.kind(),
                            "조회 요청이 재시도 뒤에도 실패했습니다"
                        );
                    }
                    return Err(error);
                }
                Ok((body, tr_cont)) => {
                    return Ok(Raw {
                        path,
                        body,
                        tr_cont,
                        sent_at: None,
                    });
                }
            }
        }
    }

    /// 변경 요청을 한 번만 보낸다 (KIS-HTTP-43).
    ///
    /// 이 future를 보내기 전에 버리면 요청은 나가지 않는다. 보내기 시작한 뒤에 버리면
    /// 요청과 응답의 교환은 별도 작업에서 끝까지 진행된다 (KIS-HTTP-48, 49).
    pub(crate) async fn mutate<T: DeserializeOwned>(
        &self,
        request: Request<Mutation>,
    ) -> Result<Response<T>> {
        let raw = self
            .mutate_raw(request)
            .await
            .map_err(MutationFailure::into_error)?;
        // 접수는 됐지만 응답을 읽지 못했다 (KIS-HTTP-47).
        let sent_at = raw.sent_at;
        raw.into_response().map_err(|error| {
            let error = outcome_unknown("응답을 해석하지 못했습니다", error);
            match sent_at {
                Some(at) => error.with_order_sent_at(at),
                None => error,
            }
        })
    }

    async fn mutate_raw(
        &self,
        request: Request<Mutation>,
    ) -> std::result::Result<Raw, MutationFailure> {
        let path = request.path;
        let tr_id = request.tr_id;
        let span = request_span::<Mutation>(path, tr_id, 1);

        // 여기까지는 버려져도 아무것도 나가지 않는다.
        let (prepared, authorization) = async {
            let authorization = self.inner.tokens.authorization().await?;
            let http_request = self.inner.build_mutation(request, authorization.clone());
            self.inner.limiter.acquire(RequestClass::Mutation).await?;
            Ok::<_, Error>((http_request, authorization))
        }
        .instrument(span.clone())
        .await
        .map_err(MutationFailure::NotPlaced)?;

        let runtime = tokio::runtime::Handle::try_current().map_err(|_| {
            MutationFailure::NotPlaced(Error::new(
                ErrorKind::Configuration,
                "tokio 런타임 안에서 호출해야 합니다",
            ))
        })?;

        // 제한기의 차례를 받은 뒤로는 기다리는 지점 없이 작업을 띄운다 (KIS-HTTP-54).
        // 이 future가 버려져도 작업은 응답을 받을 때까지 남는다.
        let sent_at = Timestamp::now();
        let (sender, receiver) = oneshot::channel();
        let inner = Arc::clone(&self.inner);
        runtime.spawn(
            async move {
                let exchange = inner.exchange(&inner.mutations, prepared).await;
                // 변경 요청은 다시 보내지 않는다. 다음 요청이 새 토큰으로 나가게만 한다
                // (KIS-AUTH-52). 기다리는 쪽이 없어도 한다.
                if let Exchange::Rejected(error) = &exchange
                    && is_token_rejected(error)
                {
                    inner.token_rejected(&authorization, error).await;
                }
                if let Err(exchange) = sender.send(exchange) {
                    // 접수됐다면 주문번호를 남긴다. 받을 쪽이 없으니 여기가 아니면 사라진다
                    // (KIS-ORDER-19).
                    let order_number = match &exchange {
                        Exchange::Success { body, .. } => accepted_order_number(body),
                        Exchange::Rejected(_)
                        | Exchange::NotConnected(_)
                        | Exchange::Undetermined(_) => None,
                    };
                    tracing::warn!(
                        path,
                        tr_id,
                        outcome = Outcome::of(&exchange).as_str(),
                        order_number = order_number.as_deref(),
                        "기다리는 쪽이 없는 변경 요청이 끝났습니다. 주문 내역에서 결과를 확인해야 합니다"
                    );
                }
            }
            .instrument(span),
        );

        let exchange = receiver.await.map_err(|_| {
            MutationFailure::OutcomeUnknown(
                Error::new(
                    ErrorKind::OrderOutcomeUnknown,
                    "변경 요청을 보내던 작업이 중단되어 결과를 알 수 없습니다",
                )
                .with_order_sent_at(sent_at),
            )
        })?;
        match exchange {
            Exchange::Success { body, tr_cont } => Ok(Raw {
                path,
                body,
                tr_cont,
                sent_at: Some(sent_at),
            }),
            Exchange::Rejected(error) => Err(MutationFailure::NotPlaced(order_rejected(error))),
            Exchange::NotConnected(error) => Err(MutationFailure::NotPlaced(error)),
            Exchange::Undetermined(error) => Err(MutationFailure::OutcomeUnknown(
                outcome_unknown("확정 응답을 받지 못했습니다", error).with_order_sent_at(sent_at),
            )),
        }
    }
}

impl Inner {
    /// 조회를 한 번 시도한다. 증권사가 토큰을 거부하면 새 토큰으로 한 번 더 보낸다
    /// (KIS-AUTH-51).
    async fn query_once(
        &self,
        url: &Url,
        tr_id: &'static str,
        next_page: bool,
        fresh_token: &mut FreshToken,
    ) -> Result<(Vec<u8>, Option<String>)> {
        loop {
            let authorization = self.tokens.authorization().await?;
            let request = self.build_query(url, tr_id, next_page, authorization.clone());
            // 재시도와 재전송도 매번 제한기를 다시 거친다 (KIS-HTTP-41).
            self.limiter.acquire(RequestClass::Query).await?;
            match self.exchange(&self.queries, request).await {
                Exchange::Success { body, tr_cont } => return Ok((body, tr_cont)),
                Exchange::Rejected(error) if is_token_rejected(&error) => {
                    self.token_rejected(&authorization, &error).await;
                    match fresh_token {
                        FreshToken::Available => *fresh_token = FreshToken::Used,
                        FreshToken::Used => return Err(error),
                    }
                }
                Exchange::Rejected(error)
                | Exchange::NotConnected(error)
                | Exchange::Undetermined(error) => return Err(error),
            }
        }
    }

    /// 증권사가 거부한 토큰을 버리게 한다 (KIS-AUTH-50).
    async fn token_rejected(&self, authorization: &HeaderValue, error: &Error) {
        tracing::warn!(
            msg_cd = error.broker().map(hoga_core::BrokerError::code),
            "증권사가 토큰을 거부했습니다. 그 토큰을 버립니다"
        );
        self.tokens.rejected(authorization).await;
    }

    /// 보낼 조회 요청을 만든다. 네트워크를 쓰지 않으며 실패하지 않는다.
    fn build_query(
        &self,
        url: &Url,
        tr_id: &'static str,
        next_page: bool,
        authorization: HeaderValue,
    ) -> reqwest::Request {
        let mut request = reqwest::Request::new(Method::GET, url.clone());
        let mut headers = self.headers(tr_id, authorization);
        if next_page {
            headers.insert(
                HeaderName::from_static("tr_cont"),
                HeaderValue::from_static("N"),
            );
        }
        *request.headers_mut() = headers;
        *request.timeout_mut() = Some(self.request_timeout);
        request
    }

    /// 보낼 변경 요청을 만든다. 본문은 복제하지 않고 옮긴다.
    fn build_mutation(
        &self,
        request: Request<Mutation>,
        authorization: HeaderValue,
    ) -> reqwest::Request {
        let mut http_request =
            reqwest::Request::new(Method::POST, self.base_url.join(request.path, &[]));
        let mut headers = self.headers(request.tr_id, authorization);
        // 변경 요청의 연결은 응답을 받은 뒤 닫는다 (KIS-HTTP-11).
        headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
        *http_request.headers_mut() = headers;
        *http_request.body_mut() = Some(request.payload.into());
        *http_request.timeout_mut() = Some(self.request_timeout);
        http_request
    }

    /// 모든 요청에 붙는 헤더. 비밀값은 미리 만들어 둔 가려진 헤더 값을 쓴다.
    fn headers(&self, tr_id: &'static str, authorization: HeaderValue) -> HeaderMap {
        let mut headers = HeaderMap::with_capacity(8);
        headers.insert(header::AUTHORIZATION, authorization);
        headers.insert(
            HeaderName::from_static("appkey"),
            self.keys.app_key_header().clone(),
        );
        headers.insert(
            HeaderName::from_static("appsecret"),
            self.keys.app_secret_header().clone(),
        );
        headers.insert(
            HeaderName::from_static("tr_id"),
            HeaderValue::from_static(tr_id),
        );
        headers.insert(
            HeaderName::from_static("custtype"),
            HeaderValue::from_static("P"),
        );
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(CONTENT_TYPE));
        headers
    }

    /// 요청을 보내고 응답을 판정한다. 결과를 현재 span에 기록한다.
    async fn exchange(&self, client: &reqwest::Client, request: reqwest::Request) -> Exchange {
        let started = Instant::now();
        let exchange = self.exchange_inner(client, request).await;
        let span = Span::current();
        span.record("elapsed_ms", duration_millis(started.elapsed()));
        span.record("outcome", Outcome::of(&exchange).as_str());
        if let Exchange::Rejected(error) = &exchange
            && let Some(broker) = error.broker()
        {
            span.record("msg_cd", broker.code());
        }
        exchange
    }

    async fn exchange_inner(
        &self,
        client: &reqwest::Client,
        request: reqwest::Request,
    ) -> Exchange {
        let mut response = match client.execute(request).await {
            Ok(response) => response,
            Err(error) if error.is_connect() => {
                return Exchange::NotConnected(transport_error("연결하지 못했습니다", error));
            }
            Err(error) => {
                return Exchange::Undetermined(transport_error(
                    "요청을 보내거나 응답을 받는 중에 실패했습니다",
                    error,
                ));
            }
        };

        let status = response.status().as_u16();
        let tr_cont = short_header(response.headers(), "tr_cont").map(str::to_owned);
        let span = Span::current();
        span.record("http_status", status);
        if let Some(gt_uid) = short_header(response.headers(), "gt_uid") {
            span.record("gt_uid", gt_uid);
        }

        let body = match read_body(&mut response, MAX_BODY_BYTES).await {
            Ok(body) => body,
            Err(error) => return Exchange::Undetermined(error),
        };

        match judge(status, &body) {
            Judgement::Success => {
                span.record("rt_cd", "0");
                Exchange::Success { body, tr_cont }
            }
            Judgement::Rejected(error) => Exchange::Rejected(error),
            Judgement::Unjudged(error) => Exchange::Undetermined(error),
        }
    }
}

/// 응답 본문을 `limit` 바이트까지 읽는다 (KIS-HTTP-23).
///
/// 조회, 변경, 토큰 발급이 함께 쓴다. 오류에는 본문을 담지 않는다.
pub(crate) async fn read_body(response: &mut reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    let status = response.status().as_u16();
    let too_large = || {
        Error::new(
            ErrorKind::Decode,
            format!("응답 본문이 너무 큽니다 (HTTP {status})"),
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
                return Err(transport_error("응답 본문을 받는 중에 실패했습니다", error)
                    .with_http_status(status));
            }
        }
    }
}

/// 기록에 남기는 결과의 이름.
#[derive(Clone, Copy)]
enum Outcome {
    Success,
    Rejected,
    NotConnected,
    Undetermined,
}

impl Outcome {
    const fn of(exchange: &Exchange) -> Self {
        match exchange {
            Exchange::Success { .. } => Self::Success,
            Exchange::Rejected(_) => Self::Rejected,
            Exchange::NotConnected(_) => Self::NotConnected,
            Exchange::Undetermined(_) => Self::Undetermined,
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Rejected => "rejected",
            Self::NotConnected => "not_connected",
            Self::Undetermined => "undetermined",
        }
    }
}

/// 두 클라이언트에 공통인 설정 (KIS-HTTP-4, 6, 7, 8).
pub(crate) fn client_builder(config: &HttpConfig) -> Result<reqwest::ClientBuilder> {
    Ok(reqwest::Client::builder()
        .tls_backend_preconfigured(tls_config()?)
        .http1_only()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .retry(reqwest::retry::never())
        .connect_timeout(config.connect_timeout)
        .tcp_nodelay(true)
        .user_agent(USER_AGENT))
}

/// rustls 설정. 암호 구현은 `ring`, 신뢰할 인증서는 내장한 목록이다 (ADR-0012).
fn tls_config() -> Result<rustls::ClientConfig> {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    #[expect(
        deprecated,
        reason = "rustls가 ring 구현을 양자 내성 알고리즘이 없다는 이유로 폐기 예정으로 표시했다. ADR-0012가 ring을 정했으므로 그 결정을 다시 검토할 때까지 쓴다"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| {
            Error::new(ErrorKind::Configuration, "TLS 설정을 만들 수 없습니다").with_source(error)
        })?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(config)
}

pub(crate) fn client_error(error: reqwest::Error) -> Error {
    Error::new(
        ErrorKind::Configuration,
        "HTTP 클라이언트를 만들 수 없습니다",
    )
    .with_source(error.without_url())
}

/// HTTP 라이브러리의 오류를 붙일 때는 주소를 떼어 낸다 (KIS-HTTP-62).
pub(crate) fn transport_error(what: &str, error: reqwest::Error) -> Error {
    let timeout = error.is_timeout();
    let connect = error.is_connect();
    let message = if timeout {
        format!("{what}: 시간 제한을 넘었습니다")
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

/// 증권사가 거부한 변경 요청의 오류를 분류한다 (KIS-ORDER-16).
///
/// 공통 분류에 없는 코드로 거부된 변경 요청은 주문의 거부다. 증권사의 코드와 메시지는
/// 그대로 옮긴다. 공통 분류에 있는 코드(호출 제한, 인증 등)는 그 분류로 둔다.
fn order_rejected(error: Error) -> Error {
    match (error.kind(), error.broker()) {
        (ErrorKind::Other, Some(broker)) => {
            Error::new(ErrorKind::OrderRejected, "증권사가 주문을 거부했습니다")
                .with_broker(broker.clone())
        }
        _ => error,
    }
}

/// 접수 응답에서 주문번호를 꺼낸다. 숫자가 아니면 기록에 남기지 않도록 버린다.
fn accepted_order_number(body: &[u8]) -> Option<String> {
    let body: serde_json::Value = serde_json::from_slice(body).ok()?;
    let number = body.get("output")?.get("ODNO")?.as_str()?;
    let plausible =
        (1..=20).contains(&number.len()) && number.bytes().all(|byte| byte.is_ascii_digit());
    plausible.then(|| number.to_owned())
}

fn outcome_unknown(what: &str, cause: Error) -> Error {
    // 결과를 모르는 오류는 접수되지 않았다는 표시를 받지 않는다 (ADR-0007).
    Error::new(
        ErrorKind::OrderOutcomeUnknown,
        format!("변경 요청을 보냈으나 {what} 접수됐을 수 있으니 주문 내역으로 확인하세요"),
    )
    .with_source(cause)
}

/// 접근 토큰으로 `Authorization` 헤더 값을 만든다. 디버그 출력에서 가려진다.
pub(crate) fn bearer(token: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::try_from(format!("Bearer {token}")).map_err(|_| {
        Error::new(
            ErrorKind::Decode,
            "접근 토큰에 HTTP 헤더에 쓸 수 없는 문자가 있습니다",
        )
    })?;
    value.set_sensitive(true);
    Ok(value)
}

/// 짧은 ASCII 헤더 값만 읽는다. 서버가 보낸 값을 그대로 믿고 기록하지 않기 위해서다.
fn short_header<'a>(headers: &'a HeaderMap, name: &'static str) -> Option<&'a str> {
    let value = headers.get(name)?.to_str().ok()?;
    (value.len() <= 64).then_some(value)
}

/// 요청 하나의 span (KIS-HTTP-60). 헤더, 본문, 쿼리 문자열은 담지 않는다 (KIS-HTTP-61).
fn request_span<K: Kind>(path: &'static str, tr_id: &'static str, attempt: u32) -> Span {
    tracing::debug_span!(
        "kis_http",
        method = K::METHOD,
        path,
        tr_id,
        class = K::CLASS.as_str(),
        attempt,
        http_status = field::Empty,
        rt_cd = field::Empty,
        msg_cd = field::Empty,
        gt_uid = field::Empty,
        outcome = field::Empty,
        elapsed_ms = field::Empty,
    )
}

pub(crate) fn duration_millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
