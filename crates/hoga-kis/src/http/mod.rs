//! The HTTP layer (`docs/spec/kis-http.md`).
//!
//! Requests are sent as either queries or mutations. A query reuses connections and is retried
//! according to the settings. A mutation (order, amend, cancel) is sent once on a new
//! connection, and once sending has started the response is received even if the caller stops
//! waiting.
//!
//! A test named `kis_http_N` refers to requirement `KIS-HTTP-N` of the spec.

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

/// The maximum size of a response body (KIS-HTTP-23).
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

const USER_AGENT: &str = concat!("hoga-kis/", env!("CARGO_PKG_VERSION"));
const CONTENT_TYPE: &str = "application/json; charset=utf-8";

/// Supplies the access token to attach to a request. Issuing and refreshing tokens is not this
/// layer's concern.
///
/// It is called for every request, so it accepts dynamic dispatch and the allocation of one
/// future. That lets tests replace the source of tokens, and the cost is negligible next to
/// the round trip of one request (tens of milliseconds).
pub(crate) trait TokenSource: Send + Sync + 'static {
    /// The `Authorization` header value built from a token that is usable now. It is redacted
    /// in debug output.
    fn authorization(&self) -> BoxFuture<'_, Result<HeaderValue>>;

    /// Reports that the broker rejected the token in this header value (KIS-AUTH-50), so that
    /// the token is not handed out again.
    fn rejected<'a>(&'a self, authorization: &'a HeaderValue) -> BoxFuture<'a, ()>;
}

/// Decides when a request may be sent (ADR-0009).
///
/// It uses dynamic dispatch for the same reason as [`TokenSource`].
pub(crate) trait Limiter: Send + Sync + 'static {
    /// Waits for a turn. On an error the request is not sent.
    fn acquire(&self, class: RequestClass) -> BoxFuture<'_, Result<()>>;
}

/// The class the rate limiter uses to decide priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestClass {
    /// A query.
    Query,
    /// An order, amend or cancel.
    Mutation,
    /// Token issuance. It goes first because no other request can go out without a token.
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

    /// The order when waiting in the rate limiter. Mutations and issuance go before queries
    /// (KIS-HTTP-42).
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

/// A successful response.
#[derive(Debug)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "orders are not wired in yet, so only tests read it"
    )
)]
pub(crate) struct Response<T> {
    /// The body decoded into the caller's type.
    pub(crate) value: T,
    /// The `tr_cont` header of the response (KIS-HTTP-36). In a paginated query it tells
    /// whether there is a next page.
    pub(crate) tr_cont: Option<String>,
    /// When sending the mutation started (KIS-HTTP-58). Queries have none.
    pub(crate) sent_at: Option<Timestamp>,
}

/// A response judged successful but not decoded yet.
///
/// It holds the body so that it can be decoded into a type that borrows from the body.
#[derive(Debug)]
pub(crate) struct Raw {
    path: &'static str,
    body: Vec<u8>,
    tr_cont: Option<String>,
    sent_at: Option<Timestamp>,
}

impl Raw {
    /// Decodes the body into the caller's type (KIS-HTTP-35). Strings may be borrowed from the
    /// body.
    pub(crate) fn decode<'a, T: Deserialize<'a>>(&'a self) -> Result<T> {
        serde_json::from_slice(&self.body).map_err(|error| {
            // serde's message can contain values from the body, so only the position is given.
            Error::new(
                ErrorKind::Decode,
                format!(
                    "cannot decode the response of {} (line {}, column {})",
                    self.path,
                    error.line(),
                    error.column()
                ),
            )
        })
    }

    /// Whether a paginated query has a next page (KIS-HTTP-36). It has one when `tr_cont` is
    /// `M` or `F`.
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

/// The failure of a mutation. It always says whether the order was not placed or whether that
/// is unknown.
///
/// It does not implement `From<Error>`, so code on the mutation path that passes an error on
/// with a bare `?` does not compile. Every error has to be assigned to one side (ADR-0007).
enum MutationFailure {
    /// The request did not go out, or the broker rejected it.
    NotPlaced(Error),
    /// Sending the request started, but no definitive response was received.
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

/// Sends requests to Korea Investment & Securities (KIS).
///
/// Clones share the connections and settings. The connections close when every clone has been
/// dropped.
#[derive(Clone)]
pub(crate) struct Transport {
    inner: Arc<Inner>,
}

struct Inner {
    base_url: BaseUrl,
    /// For queries. Connections are reused (KIS-HTTP-12).
    queries: reqwest::Client,
    /// For mutations. No connections are kept, so every request opens a new one (KIS-HTTP-11).
    mutations: reqwest::Client,
    request_timeout: Duration,
    retry: RetryPolicy,
    keys: Keys,
    tokens: Arc<dyn TokenSource>,
    limiter: Arc<dyn Limiter>,
}

/// The one chance to resend with a new token after a token rejection (KIS-AUTH-51).
#[derive(Clone, Copy)]
enum FreshToken {
    /// Not used yet.
    Available,
    /// Already resent once.
    Used,
}

/// The result of one request-response exchange.
enum Exchange {
    /// A response judged successful.
    Success {
        body: Vec<u8>,
        tr_cont: Option<String>,
    },
    /// The broker answered with an error. The request was not processed.
    Rejected(Error),
    /// No connection was established. The request did not go out.
    NotConnected(Error),
    /// Sending started, but whether it succeeded or was rejected could not be judged.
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
        // With no connections kept in the pool there is none to reuse. The HTTP library
        // resends a request after hitting a dropped connection only on a reused connection.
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

    /// Sends a query and decodes the body into the caller's type.
    #[cfg(test)]
    pub(crate) async fn query<T: DeserializeOwned>(
        &self,
        request: Request<Query>,
    ) -> Result<Response<T>> {
        self.query_raw(request).await?.into_response()
    }

    /// Sends a query. Transport failures and rate limit rejections by the broker are retried
    /// according to the policy (KIS-HTTP-50 to 53). A refusal by this client's own rate limiter
    /// is returned at once (KIS-HTTP-59).
    ///
    /// Decoding is left to the caller so that this function is not duplicated per response
    /// type.
    pub(crate) async fn query_raw(&self, request: Request<Query>) -> Result<Raw> {
        let Request {
            path,
            tr_id,
            payload,
        } = request;
        // The URL and query string are built only once.
        let url = self.inner.base_url.join(path, &payload.params);
        let next_page = payload.next_page;
        let max_attempts = self.inner.retry.max_attempts().get();
        let mut attempt = 1_u32;
        // A query is resent after a token rejection at most once (KIS-AUTH-51).
        let mut fresh_token = FreshToken::Available;
        loop {
            let span = request_span::<Query>(path, tr_id, attempt);
            let result = self
                .inner
                .query_once(&url, tr_id, next_page, &mut fresh_token)
                .instrument(span)
                .await;
            match result {
                // The caller asked for an error instead of a wait, so sleeping and trying
                // again here would be the wait it declined (KIS-HTTP-59).
                Err(QueryFailure::Limited(error)) => return Err(error),
                Err(QueryFailure::Failed(error))
                    if error.is_retryable() && attempt < max_attempts =>
                {
                    let delay = self.inner.retry.delay(attempt);
                    tracing::warn!(
                        path,
                        tr_id,
                        attempt,
                        kind = ?error.kind(),
                        delay_ms = duration_millis(delay),
                        "query failed; retrying"
                    );
                    tokio::time::sleep(delay).await;
                    attempt = attempt.saturating_add(1);
                }
                Err(QueryFailure::Failed(error)) => {
                    if attempt > 1 {
                        tracing::warn!(
                            path,
                            tr_id,
                            attempts = attempt,
                            kind = ?error.kind(),
                            "query still failed after retries"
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

    /// Downloads a public file from outside the Open API (KIS-SYMBOL-2 to 5).
    ///
    /// The request carries no app key, app secret or token, and does not pass through the
    /// rate limiter: it goes to a different server, which knows nothing about the key.
    /// Failures that are worth retrying are retried like a query.
    #[cfg(feature = "symbols")]
    pub(crate) async fn download(&self, url: &reqwest::Url, limit: usize) -> Result<Vec<u8>> {
        let max_attempts = self.inner.retry.max_attempts().get();
        let mut attempt = 1_u32;
        loop {
            match self.inner.download_once(url, limit).await {
                Err(error) if error.is_retryable() && attempt < max_attempts => {
                    let delay = self.inner.retry.delay(attempt);
                    tracing::warn!(
                        path = url.path(),
                        attempt,
                        kind = ?error.kind(),
                        delay_ms = duration_millis(delay),
                        "download failed; retrying"
                    );
                    tokio::time::sleep(delay).await;
                    attempt = attempt.saturating_add(1);
                }
                result => return result,
            }
        }
    }

    /// Sends a mutation exactly once (KIS-HTTP-43).
    ///
    /// If this future is dropped before sending, the request does not go out. If it is dropped
    /// after sending has started, the exchange runs to completion in a separate task
    /// (KIS-HTTP-48, 49).
    pub(crate) async fn mutate<T: DeserializeOwned>(
        &self,
        request: Request<Mutation>,
    ) -> Result<Response<T>> {
        let raw = self
            .mutate_raw(request)
            .await
            .map_err(MutationFailure::into_error)?;
        // The order was accepted, but the response could not be read (KIS-HTTP-47).
        let sent_at = raw.sent_at;
        raw.into_response().map_err(|error| {
            let error = outcome_unknown("the response could not be decoded", error);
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

        // Up to here nothing goes out if the future is dropped.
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
                "must be called from within a tokio runtime",
            ))
        })?;

        // After the rate limiter grants a turn, the task is spawned with no await point in
        // between (KIS-HTTP-54). The task lives until the response arrives even if this future
        // is dropped.
        let sent_at = Timestamp::now();
        let (sender, receiver) = oneshot::channel();
        let inner = Arc::clone(&self.inner);
        runtime.spawn(
            async move {
                let exchange = inner.exchange(&inner.mutations, prepared).await;
                // A mutation is never resent. This only makes the next request go out with a
                // new token (KIS-AUTH-52), and it happens even when nobody is waiting.
                if let Exchange::Rejected(error) = &exchange
                    && is_token_rejected(error)
                {
                    inner.token_rejected(&authorization, error).await;
                }
                if let Err(exchange) = sender.send(exchange) {
                    // If the order was accepted, log its order number. Nobody is receiving,
                    // so it would be lost anywhere but here (KIS-ORDER-19).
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
                        "a mutation nobody was waiting for has finished; check the order history for its outcome"
                    );
                }
            }
            .instrument(span),
        );

        let exchange = receiver.await.map_err(|_| {
            MutationFailure::OutcomeUnknown(
                Error::new(
                    ErrorKind::OrderOutcomeUnknown,
                    "the task sending the mutation was aborted, so the outcome is unknown",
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
                outcome_unknown("no definitive response was received", error)
                    .with_order_sent_at(sent_at),
            )),
        }
    }
}

/// Why one attempt at a query failed.
enum QueryFailure {
    /// This client's rate limiter refused a turn, so nothing was sent (KIS-HTTP-59).
    Limited(Error),
    /// Anything else. Whether it is retried depends on the kind of the error (KIS-HTTP-50).
    Failed(Error),
}

impl From<Error> for QueryFailure {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

impl Inner {
    /// Makes one attempt at a query. If the broker rejects the token, it is sent once more with
    /// a new token (KIS-AUTH-51).
    async fn query_once(
        &self,
        url: &Url,
        tr_id: &'static str,
        next_page: bool,
        fresh_token: &mut FreshToken,
    ) -> Result<(Vec<u8>, Option<String>), QueryFailure> {
        loop {
            let authorization = self.tokens.authorization().await?;
            let request = self.build_query(url, tr_id, next_page, authorization.clone());
            // Retries and resends go through the rate limiter again every time (KIS-HTTP-41).
            self.limiter
                .acquire(RequestClass::Query)
                .await
                .map_err(QueryFailure::Limited)?;
            match self.exchange(&self.queries, request).await {
                Exchange::Success { body, tr_cont } => return Ok((body, tr_cont)),
                Exchange::Rejected(error) if is_token_rejected(&error) => {
                    self.token_rejected(&authorization, &error).await;
                    match fresh_token {
                        FreshToken::Available => *fresh_token = FreshToken::Used,
                        FreshToken::Used => return Err(error.into()),
                    }
                }
                Exchange::Rejected(error)
                | Exchange::NotConnected(error)
                | Exchange::Undetermined(error) => return Err(error.into()),
            }
        }
    }

    /// Has the token the broker rejected discarded (KIS-AUTH-50).
    async fn token_rejected(&self, authorization: &HeaderValue, error: &Error) {
        tracing::warn!(
            msg_cd = error.broker().map(hoga_core::BrokerError::code),
            "the broker rejected the token; discarding it"
        );
        self.tokens.rejected(authorization).await;
    }

    /// Builds the query to send. It does not use the network and cannot fail.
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

    /// Builds the mutation to send. The body is moved, not cloned.
    fn build_mutation(
        &self,
        request: Request<Mutation>,
        authorization: HeaderValue,
    ) -> reqwest::Request {
        let mut http_request =
            reqwest::Request::new(Method::POST, self.base_url.join(request.path, &[]));
        let mut headers = self.headers(request.tr_id, authorization);
        // A mutation's connection is closed once the response has arrived (KIS-HTTP-11).
        headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
        *http_request.headers_mut() = headers;
        *http_request.body_mut() = Some(request.payload.into());
        *http_request.timeout_mut() = Some(self.request_timeout);
        http_request
    }

    /// The headers attached to every request. Secrets use redacted header values built in
    /// advance.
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

    /// Sends the request and judges the response. The result is recorded on the current span.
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
                return Exchange::NotConnected(transport_error("could not connect", error));
            }
            Err(error) => {
                return Exchange::Undetermined(transport_error(
                    "failed while sending the request or receiving the response",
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

/// Reads up to `limit` bytes of the response body (KIS-HTTP-23).
///
/// Queries, mutations and token issuance share it. Errors never carry the body.
#[cfg(feature = "symbols")]
impl Inner {
    async fn download_once(&self, url: &reqwest::Url, limit: usize) -> Result<Vec<u8>> {
        let mut response = self
            .queries
            .get(url.clone())
            .timeout(self.request_timeout)
            .send()
            .await
            .map_err(|error| transport_error("download failed", error))?;
        let status = response.status().as_u16();
        if status != 200 {
            // A server error may pass; anything else will not change by asking again.
            let kind = if status >= 500 {
                ErrorKind::Transport
            } else {
                ErrorKind::Other
            };
            return Err(
                Error::new(kind, format!("download was answered with HTTP {status}"))
                    .with_http_status(status),
            );
        }
        read_body(&mut response, limit).await
    }
}

pub(crate) async fn read_body(response: &mut reqwest::Response, limit: usize) -> Result<Vec<u8>> {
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

/// The name of an outcome as it is logged.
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

/// The settings common to both clients (KIS-HTTP-4, 6, 7, 8).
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

/// The rustls configuration. The crypto provider is `ring` and the trusted certificates are
/// the bundled list (ADR-0012).
fn tls_config() -> Result<rustls::ClientConfig> {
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

pub(crate) fn client_error(error: reqwest::Error) -> Error {
    Error::new(ErrorKind::Configuration, "cannot build the HTTP client")
        .with_source(error.without_url())
}

/// The URL is stripped from an HTTP library error before it is attached (KIS-HTTP-62).
pub(crate) fn transport_error(what: &str, error: reqwest::Error) -> Error {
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

/// Classifies the error of a mutation the broker rejected (KIS-ORDER-16).
///
/// A mutation rejected with a code outside the common classification is a rejected order. The
/// broker's code and message are carried over unchanged. A code in the common classification
/// (rate limit, authentication and so on) keeps that classification.
fn order_rejected(error: Error) -> Error {
    match (error.kind(), error.broker()) {
        (ErrorKind::Other, Some(broker)) => {
            Error::new(ErrorKind::OrderRejected, "the broker rejected the order")
                .with_broker(broker.clone())
        }
        _ => error,
    }
}

/// Extracts the order number from an acceptance response. Anything but digits is discarded so
/// that it is not logged.
fn accepted_order_number(body: &[u8]) -> Option<String> {
    let body: serde_json::Value = serde_json::from_slice(body).ok()?;
    let number = body.get("output")?.get("ODNO")?.as_str()?;
    let plausible =
        (1..=20).contains(&number.len()) && number.bytes().all(|byte| byte.is_ascii_digit());
    plausible.then(|| number.to_owned())
}

fn outcome_unknown(what: &str, cause: Error) -> Error {
    // An error with an unknown outcome is never marked as not placed (ADR-0007).
    Error::new(
        ErrorKind::OrderOutcomeUnknown,
        format!(
            "the mutation was sent but {what}; it may have been accepted, so check the order history"
        ),
    )
    .with_source(cause)
}

/// Builds the `Authorization` header value from an access token. It is redacted in debug
/// output.
pub(crate) fn bearer(token: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::try_from(format!("Bearer {token}")).map_err(|_| {
        Error::new(
            ErrorKind::Decode,
            "the access token has a character that is not allowed in an HTTP header",
        )
    })?;
    value.set_sensitive(true);
    Ok(value)
}

/// Reads only short ASCII header values, so that a value sent by the server is not trusted
/// and logged as is.
fn short_header<'a>(headers: &'a HeaderMap, name: &'static str) -> Option<&'a str> {
    let value = headers.get(name)?.to_str().ok()?;
    (value.len() <= 64).then_some(value)
}

/// The span of one request (KIS-HTTP-60). It carries no headers, body or query string
/// (KIS-HTTP-61).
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
