//! The HTTP layer (`docs/spec/kiwoom-http.md`).
//!
//! Requests are sent as either queries or mutations. A query reuses connections and is retried
//! according to the settings. A mutation (order, amend, cancel) is sent once on a new
//! connection, and once sending has started the response is received even if the caller stops
//! waiting.
//!
//! A test named `kiwoom_http_N` refers to requirement `KIWOOM-HTTP-N` of the spec.

// The mutation path and paging are complete and tested, but no feature uses them yet.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "orders and paginated queries are not wired in yet, so only tests use these"
    )
)]

mod config;
mod request;
mod response;
#[cfg(test)]
pub(crate) mod test_server;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub(crate) use config::{BaseUrl, HttpConfig};
use hoga_core::broker::ErrorExt;
use hoga_core::jiff::Timestamp;
use hoga_core::{BoxFuture, Error, ErrorKind, Priority, RateLimiter, Result, RetryPolicy};
pub(crate) use request::{Kind, Mutation, NextKey, Query, Request};
use reqwest::header::{self, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, Url};
pub(crate) use response::{Judgement, is_token_rejected, judge};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::sync::oneshot;
use tracing::{Instrument, Span, field};

/// The maximum size of a response body (KIWOOM-HTTP-23).
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

const USER_AGENT: &str = concat!("hoga-kiwoom/", env!("CARGO_PKG_VERSION"));
pub(crate) const CONTENT_TYPE: &str = "application/json;charset=UTF-8";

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

    /// Reports that the broker rejected the token in this header value (KIWOOM-AUTH-50), so that
    /// the token is not handed out again.
    fn rejected<'a>(&'a self, authorization: &'a HeaderValue) -> BoxFuture<'a, ()>;
}

/// Decides when a request may be sent (ADR-0009).
///
/// It uses dynamic dispatch for the same reason as [`TokenSource`].
pub(crate) trait Limiter: Send + Sync + 'static {
    /// Waits for a turn. On an error the request is not sent.
    fn acquire(&self, class: RequestClass, api_id: &'static str) -> BoxFuture<'_, Result<()>>;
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
    /// (KIWOOM-HTTP-42).
    const fn priority(self) -> Priority {
        match self {
            Self::Query => Priority::Normal,
            Self::Mutation | Self::Issue => Priority::Urgent,
        }
    }
}

/// One limiter for every API. Used when the caller supplies its own limiter.
impl Limiter for RateLimiter {
    fn acquire(&self, class: RequestClass, _api_id: &'static str) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            RateLimiter::acquire(self, class.priority()).await?;
            Ok(())
        })
    }
}

/// A rate limiter per API ID (KIWOOM-HTTP-64). Kiwoom Securities counts calls per API, so a
/// burst on one API does not hold up another.
pub(crate) struct ApiLimiters {
    /// Makes the limiter of an API the first time that API is called.
    make: Box<dyn Fn(&'static str) -> RateLimiter + Send + Sync>,
    by_api: Mutex<HashMap<&'static str, RateLimiter>>,
}

impl ApiLimiters {
    pub(crate) fn new(make: impl Fn(&'static str) -> RateLimiter + Send + Sync + 'static) -> Self {
        Self {
            make: Box::new(make),
            by_api: Mutex::new(HashMap::new()),
        }
    }

    /// The limiter of one API. Clones of a limiter share its state.
    fn of(&self, api_id: &'static str) -> RateLimiter {
        self.by_api
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(api_id)
            .or_insert_with(|| (self.make)(api_id))
            .clone()
    }
}

impl Limiter for ApiLimiters {
    fn acquire(&self, class: RequestClass, api_id: &'static str) -> BoxFuture<'_, Result<()>> {
        // The lock is released before waiting for a turn.
        let limiter = self.of(api_id);
        Box::pin(async move {
            limiter.acquire(class.priority()).await?;
            Ok(())
        })
    }
}

/// A successful response.
#[derive(Debug)]
pub(crate) struct Response<T> {
    /// The body decoded into the caller's type.
    pub(crate) value: T,
    /// Where the next page starts, when the response says there is one (KIWOOM-HTTP-36).
    pub(crate) next: Option<NextKey>,
    /// When sending the mutation started (KIWOOM-HTTP-58). Queries have none.
    pub(crate) sent_at: Option<Timestamp>,
}

/// A response judged successful but not decoded yet.
///
/// It holds the body so that it can be decoded into a type that borrows from the body.
#[derive(Debug)]
pub(crate) struct Raw {
    path: &'static str,
    body: Vec<u8>,
    next: Option<NextKey>,
    sent_at: Option<Timestamp>,
}

impl Raw {
    /// Decodes the body into the caller's type (KIWOOM-HTTP-35). Strings may be borrowed from the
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

    /// Where the next page of a paginated query starts, if it has one (KIWOOM-HTTP-36).
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "no paginated query is wired in yet")
    )]
    pub(crate) fn next_page(&self) -> Option<&NextKey> {
        self.next.as_ref()
    }

    fn into_response<T: DeserializeOwned>(self) -> Result<Response<T>> {
        let value = self.decode()?;
        Ok(Response {
            value,
            next: self.next,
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

/// Sends requests to Kiwoom Securities.
///
/// Clones share the connections and settings. The connections close when every clone has been
/// dropped.
#[derive(Clone)]
pub(crate) struct Transport {
    inner: Arc<Inner>,
}

struct Inner {
    base_url: BaseUrl,
    /// For queries. Connections are reused (KIWOOM-HTTP-12).
    queries: reqwest::Client,
    /// For mutations. No connections are kept, so every request opens a new one (KIWOOM-HTTP-11).
    mutations: reqwest::Client,
    request_timeout: Duration,
    retry: RetryPolicy,
    tokens: Arc<dyn TokenSource>,
    limiter: Arc<dyn Limiter>,
}

/// The one chance to resend with a new token after a token rejection (KIWOOM-AUTH-51).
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
        next: Option<NextKey>,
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
    /// according to the policy (KIWOOM-HTTP-50 to 53). A refusal by this client's own rate limiter
    /// is returned at once (KIWOOM-HTTP-59).
    ///
    /// Decoding is left to the caller so that this function is not duplicated per response
    /// type.
    pub(crate) async fn query_raw(&self, request: Request<Query>) -> Result<Raw> {
        let Request {
            path,
            api_id,
            payload,
        } = request;
        let url = self.inner.base_url.join(path, &[]);
        let max_attempts = self.inner.retry.max_attempts().get();
        let mut attempt = 1_u32;
        // A query is resent after a token rejection at most once (KIWOOM-AUTH-51).
        let mut fresh_token = FreshToken::Available;
        loop {
            let span = request_span::<Query>(path, api_id, attempt);
            let result = self
                .inner
                .query_once(&url, api_id, &payload, &mut fresh_token)
                .instrument(span)
                .await;
            match result {
                // The caller asked for an error instead of a wait, so sleeping and trying
                // again here would be the wait it declined (KIWOOM-HTTP-59).
                Err(QueryFailure::Limited(error)) => return Err(error),
                Err(QueryFailure::Failed(error))
                    if error.is_retryable() && attempt < max_attempts =>
                {
                    let delay = self.inner.retry.delay(attempt);
                    tracing::warn!(
                        path,
                        api_id,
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
                            api_id,
                            attempts = attempt,
                            kind = ?error.kind(),
                            "query still failed after retries"
                        );
                    }
                    return Err(error);
                }
                Ok((body, next)) => {
                    return Ok(Raw {
                        path,
                        body,
                        next,
                        sent_at: None,
                    });
                }
            }
        }
    }

    /// Sends a mutation exactly once (KIWOOM-HTTP-43).
    ///
    /// If this future is dropped before sending, the request does not go out. If it is dropped
    /// after sending has started, the exchange runs to completion in a separate task
    /// (KIWOOM-HTTP-48, 49).
    pub(crate) async fn mutate<T: DeserializeOwned>(
        &self,
        request: Request<Mutation>,
    ) -> Result<Response<T>> {
        let raw = self
            .mutate_raw(request)
            .await
            .map_err(MutationFailure::into_error)?;
        // The order was accepted, but the response could not be read (KIWOOM-HTTP-47).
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
        let api_id = request.api_id;
        let span = request_span::<Mutation>(path, api_id, 1);

        // Up to here nothing goes out if the future is dropped.
        let (prepared, authorization) = async {
            let authorization = self.inner.tokens.authorization().await?;
            let http_request = self.inner.build_mutation(request, authorization.clone());
            self.inner
                .limiter
                .acquire(RequestClass::Mutation, api_id)
                .await?;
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
        // between (KIWOOM-HTTP-54). The task lives until the response arrives even if this future
        // is dropped.
        let sent_at = Timestamp::now();
        let (sender, receiver) = oneshot::channel();
        let inner = Arc::clone(&self.inner);
        runtime.spawn(
            async move {
                let exchange = inner.exchange(&inner.mutations, prepared).await;
                // A mutation is never resent. This only makes the next request go out with a
                // new token (KIWOOM-AUTH-52), and it happens even when nobody is waiting.
                if let Exchange::Rejected(error) = &exchange
                    && is_token_rejected(error)
                {
                    inner.token_rejected(&authorization, error).await;
                }
                if let Err(exchange) = sender.send(exchange) {
                    // If the order was accepted, log its order number. Nobody is receiving,
                    // so it would be lost anywhere but here (KIWOOM-ORDER-19).
                    let order_number = match &exchange {
                        Exchange::Success { body, .. } => accepted_order_number(body),
                        Exchange::Rejected(_)
                        | Exchange::NotConnected(_)
                        | Exchange::Undetermined(_) => None,
                    };
                    tracing::warn!(
                        path,
                        api_id,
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
            Exchange::Success { body, next } => Ok(Raw {
                path,
                body,
                next,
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
    /// This client's rate limiter refused a turn, so nothing was sent (KIWOOM-HTTP-59).
    Limited(Error),
    /// Anything else. Whether it is retried depends on the kind of the error (KIWOOM-HTTP-50).
    Failed(Error),
}

impl From<Error> for QueryFailure {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

impl Inner {
    /// Makes one attempt at a query. If the broker rejects the token, it is sent once more with
    /// a new token (KIWOOM-AUTH-51).
    async fn query_once(
        &self,
        url: &Url,
        api_id: &'static str,
        payload: &request::QueryPayload,
        fresh_token: &mut FreshToken,
    ) -> Result<(Vec<u8>, Option<NextKey>), QueryFailure> {
        loop {
            let authorization = self.tokens.authorization().await?;
            let request = self.build_query(url, api_id, payload, authorization.clone());
            // Retries and resends go through the rate limiter again every time (KIWOOM-HTTP-41).
            self.limiter
                .acquire(RequestClass::Query, api_id)
                .await
                .map_err(QueryFailure::Limited)?;
            match self.exchange(&self.queries, request).await {
                Exchange::Success { body, next } => return Ok((body, next)),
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

    /// Has the token the broker rejected discarded (KIWOOM-AUTH-50).
    async fn token_rejected(&self, authorization: &HeaderValue, error: &Error) {
        tracing::warn!(
            code = error.broker().map(hoga_core::BrokerError::code),
            "the broker rejected the token; discarding it"
        );
        self.tokens.rejected(authorization).await;
    }

    /// Builds the query to send. It does not use the network and cannot fail.
    fn build_query(
        &self,
        url: &Url,
        api_id: &'static str,
        payload: &request::QueryPayload,
        authorization: HeaderValue,
    ) -> reqwest::Request {
        let mut request = reqwest::Request::new(Method::POST, url.clone());
        let mut headers = self.headers(api_id, authorization);
        if let Some(NextKey(key)) = &payload.next {
            headers.insert(
                HeaderName::from_static("cont-yn"),
                HeaderValue::from_static("Y"),
            );
            headers.insert(HeaderName::from_static("next-key"), key.clone());
        }
        *request.headers_mut() = headers;
        *request.body_mut() = Some(payload.body.clone().into());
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
        let mut headers = self.headers(request.api_id, authorization);
        // A mutation's connection is closed once the response has arrived (KIWOOM-HTTP-11).
        headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
        *http_request.headers_mut() = headers;
        *http_request.body_mut() = Some(request.payload.into());
        *http_request.timeout_mut() = Some(self.request_timeout);
        http_request
    }

    /// The headers attached to every request. Secrets use redacted header values built in
    /// advance.
    fn headers(&self, api_id: &'static str, authorization: HeaderValue) -> HeaderMap {
        let mut headers = HeaderMap::with_capacity(6);
        headers.insert(header::AUTHORIZATION, authorization);
        headers.insert(
            HeaderName::from_static("api-id"),
            HeaderValue::from_static(api_id),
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
            span.record("code", broker.code());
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
        let next = next_key(response.headers());
        let span = Span::current();
        span.record("http_status", status);

        let body = match read_body(&mut response, MAX_BODY_BYTES).await {
            Ok(body) => body,
            Err(error) => return Exchange::Undetermined(error),
        };

        match judge(status, &body) {
            Judgement::Success => Exchange::Success { body, next },
            Judgement::Rejected(error) => Exchange::Rejected(error),
            Judgement::Unjudged(error) => Exchange::Undetermined(error),
        }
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

/// The settings common to both clients (KIWOOM-HTTP-4, 6, 7, 8).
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

/// The URL is stripped from an HTTP library error before it is attached (KIWOOM-HTTP-62).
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

/// Classifies the error of a mutation the broker rejected (KIWOOM-ORDER-16).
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
    let number = body.get("ord_no")?.as_str()?;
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

/// Where the next page starts: the `next-key` header, when `cont-yn` is `Y` (KIWOOM-HTTP-36).
/// A key that is empty or too long to be one is not a next page.
fn next_key(headers: &HeaderMap) -> Option<NextKey> {
    let more = headers.get("cont-yn")?.as_bytes() == b"Y";
    let key = headers.get("next-key")?;
    (more && (1..=256).contains(&key.len())).then(|| NextKey(key.clone()))
}

/// The span of one request (KIWOOM-HTTP-60). It carries no headers, body or query string
/// (KIWOOM-HTTP-61).
fn request_span<K: Kind>(path: &'static str, api_id: &'static str, attempt: u32) -> Span {
    tracing::debug_span!(
        "kiwoom_http",
        path,
        api_id,
        class = K::CLASS.as_str(),
        attempt,
        http_status = field::Empty,
        code = field::Empty,
        outcome = field::Empty,
        elapsed_ms = field::Empty,
    )
}

pub(crate) fn duration_millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
