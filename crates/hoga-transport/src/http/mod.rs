//! The HTTP transport the broker crates share (`docs/spec/transport-http.md`).
//!
//! Requests are sent as either queries or mutations. A query reuses connections and is retried
//! according to the settings. A mutation (order, amend, cancel) is sent once on a new
//! connection, and once sending has started the response is received even if the caller stops
//! waiting.
//!
//! What differs between brokers (the headers of a request, how a response is judged, how the
//! next page is asked for) is supplied through [`Protocol`].
//!
//! A test named `transport_http_N` refers to requirement `TRANSPORT-HTTP-N` of the spec.

mod client;
mod config;
#[cfg(any(test, feature = "test-util"))]
pub mod test_server;
#[cfg(test)]
mod tests;

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use client::{
    client_builder, client_error, duration_millis, read_body, tls_config, transport_error,
};
pub use config::{
    BaseUrl, DEFAULT_CONNECT_TIMEOUT, DEFAULT_POOL_IDLE_TIMEOUT, DEFAULT_REQUEST_TIMEOUT,
    HttpConfig,
};
use hoga_core::broker::ErrorExt;
use hoga_core::jiff::Timestamp;
use hoga_core::{Error, ErrorKind, Result, RetryPolicy};
use reqwest::header::{self, HeaderMap, HeaderValue};
use reqwest::{Method, Url};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::sync::oneshot;
use tracing::{Instrument, Span};

use crate::limit::{Limiter, RequestClass};
use crate::tokens::TokenSource;

/// The maximum size of a response body (TRANSPORT-HTTP-23).
pub const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

/// How a response was judged.
#[derive(Debug)]
pub enum Judgement {
    /// Success (TRANSPORT-HTTP-30).
    Success,
    /// The broker answered with an error. The request was not processed.
    Rejected(Error),
    /// Whether it is a success or an error cannot be judged (TRANSPORT-HTTP-34).
    Unjudged(Error),
}

impl Judgement {
    /// The judgement of a response whose body says neither success nor error: it is
    /// classified by its HTTP status (TRANSPORT-HTTP-34). The error carries the status and
    /// none of the body.
    #[must_use]
    pub fn unjudged(http_status: u16) -> Self {
        let kind = match http_status {
            200 => ErrorKind::Decode,
            401 | 403 => ErrorKind::Auth,
            429 => ErrorKind::RateLimited,
            500..=599 => ErrorKind::Transport,
            _ => ErrorKind::Other,
        };
        Self::Unjudged(
            Error::new(
                kind,
                format!("cannot judge the broker response (HTTP {http_status})"),
            )
            .with_http_status(http_status),
        )
    }
}

/// What one broker's HTTP API does differently from another's.
pub trait Protocol: Send + Sync + 'static {
    /// What a response says about the next page of a paginated query.
    type Page: fmt::Debug + Send + 'static;

    /// The `User-Agent` of every request.
    const USER_AGENT: &'static str;

    /// The name of the span field that receives the broker's error code. [`Protocol::span`]
    /// must declare it.
    const CODE_FIELD: &'static str;

    /// The span of one attempt at a request (TRANSPORT-HTTP-60). It carries no headers, body
    /// or query string (TRANSPORT-HTTP-61).
    ///
    /// The transport records `http_status`, `outcome` and `elapsed_ms` on it, and the
    /// broker's error code on [`Protocol::CODE_FIELD`], so the span must declare those fields.
    fn span(
        &self,
        class: RequestClass,
        method: &Method,
        path: &'static str,
        api: &'static str,
        attempt: u32,
    ) -> Span;

    /// The headers attached to every request. Secrets use redacted header values built in
    /// advance.
    fn headers(&self, api: &'static str, authorization: HeaderValue) -> HeaderMap;

    /// Reads what the response headers say about the next page. Called inside the span of
    /// the request, so an implementation may also record a header on the current span.
    fn page(&self, headers: &HeaderMap) -> Self::Page;

    /// Judges a response from its status and body. Called inside the span of the request.
    fn judge(&self, http_status: u16, body: &[u8]) -> Judgement;

    /// Whether this rejection means the broker did not accept the access token.
    fn is_token_rejected(&self, error: &Error) -> bool;

    /// Extracts the order number from the body of an accepted mutation, for the log written
    /// when nobody is waiting for it. Anything that does not look like an order number must
    /// be discarded so that it is not logged.
    fn accepted_order_number(&self, body: &[u8]) -> Option<String>;
}

/// A query to send. It may be sent more than once.
#[derive(Debug)]
pub struct Query {
    /// The path, for logs and error messages.
    pub path: &'static str,
    /// The broker's name for the API, for the rate limiter and logs.
    pub api: &'static str,
    /// The HTTP method.
    pub method: Method,
    /// The full address, with any query string.
    pub url: Url,
    /// Headers on top of [`Protocol::headers`].
    pub headers: HeaderMap,
    /// The body, if the broker sends queries with one.
    pub body: Option<Vec<u8>>,
}

/// A mutation (order, amend, cancel) to send. It is never sent more than once, whatever its
/// method is (TRANSPORT-HTTP-76).
///
/// It is a different type from [`Query`], so code that passes a mutation to the path that
/// retries does not compile (TRANSPORT-HTTP-40).
#[derive(Debug)]
pub struct Mutation {
    /// The path, for logs and error messages. Where the address holds a value that differs
    /// from request to request (an order ID in the path), this is the path without it.
    pub path: &'static str,
    /// The broker's name for the API, for the rate limiter and logs.
    pub api: &'static str,
    /// The HTTP method.
    pub method: Method,
    /// The full address (TRANSPORT-HTTP-75).
    pub url: Url,
    /// Headers on top of [`Protocol::headers`].
    pub headers: HeaderMap,
    /// The body, if the request has one.
    pub body: Option<Vec<u8>>,
}

/// A successful response, decoded.
#[derive(Debug)]
pub struct Response<T, G> {
    /// The body decoded into the caller's type.
    pub value: T,
    /// What the response says about the next page (TRANSPORT-HTTP-36).
    pub page: G,
    /// When sending the mutation started (TRANSPORT-HTTP-58). Queries have none.
    pub sent_at: Option<Timestamp>,
}

/// A response judged successful but not decoded yet.
///
/// It holds the body so that it can be decoded into a type that borrows from the body.
#[derive(Debug)]
pub struct Raw<G> {
    path: &'static str,
    body: Vec<u8>,
    page: G,
    sent_at: Option<Timestamp>,
}

impl<G> Raw<G> {
    /// Decodes the body into the caller's type (TRANSPORT-HTTP-35). Strings may be borrowed
    /// from the body.
    ///
    /// # Errors
    ///
    /// A `Decode` error that gives the position but none of the body.
    pub fn decode<'a, T: Deserialize<'a>>(&'a self) -> Result<T> {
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

    /// What the response says about the next page (TRANSPORT-HTTP-36).
    pub const fn page(&self) -> &G {
        &self.page
    }

    /// The body as the broker sent it (TRANSPORT-HTTP-73). It can hold account data: the
    /// caller decides where it goes.
    #[must_use]
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    /// When sending the mutation started (TRANSPORT-HTTP-58). Queries have none.
    #[must_use]
    pub const fn sent_at(&self) -> Option<Timestamp> {
        self.sent_at
    }

    /// Decodes the body into an owned value.
    ///
    /// # Errors
    ///
    /// As [`Raw::decode`].
    pub fn into_response<T: DeserializeOwned>(self) -> Result<Response<T, G>> {
        let value = self.decode()?;
        Ok(Response {
            value,
            page: self.page,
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

/// Sends requests to one broker.
///
/// Clones share the connections and settings. The connections close when every clone has been
/// dropped.
pub struct Transport<P: Protocol> {
    inner: Arc<Inner<P>>,
}

impl<P: Protocol> Clone for Transport<P> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<P: Protocol> fmt::Debug for Transport<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Transport")
            .field("base_url", &self.inner.base_url)
            .finish_non_exhaustive()
    }
}

struct Inner<P> {
    protocol: P,
    base_url: BaseUrl,
    /// For queries. Connections are reused (TRANSPORT-HTTP-12).
    queries: reqwest::Client,
    /// For mutations. No connections are kept, so every request opens a new one
    /// (TRANSPORT-HTTP-11).
    mutations: reqwest::Client,
    request_timeout: Duration,
    retry: RetryPolicy,
    tokens: Arc<dyn TokenSource>,
    limiter: Arc<dyn Limiter>,
}

/// The one chance to resend with a new token after a token rejection (TRANSPORT-HTTP-71).
#[derive(Clone, Copy)]
enum FreshToken {
    /// Not used yet.
    Available,
    /// Already resent once.
    Used,
}

/// The result of one request-response exchange.
enum Exchange<G> {
    /// A response judged successful.
    Success { body: Vec<u8>, page: G },
    /// The broker answered with an error. The request was not processed.
    Rejected(Error),
    /// No connection was established. The request did not go out.
    NotConnected(Error),
    /// Sending started, but whether it succeeded or was rejected could not be judged.
    Undetermined(Error),
}

impl<P: Protocol> Transport<P> {
    /// Builds the two HTTP clients.
    ///
    /// # Errors
    ///
    /// A `Configuration` error if a timeout is zero or a client cannot be built.
    pub fn new(
        config: &HttpConfig,
        protocol: P,
        tokens: Arc<dyn TokenSource>,
        limiter: Arc<dyn Limiter>,
    ) -> Result<Self> {
        config.validate()?;
        let queries = client_builder(config, P::USER_AGENT)?
            .pool_idle_timeout(config.pool_idle_timeout)
            .build()
            .map_err(client_error)?;
        // With no connections kept in the pool there is none to reuse. The HTTP library
        // resends a request after hitting a dropped connection only on a reused connection.
        let mutations = client_builder(config, P::USER_AGENT)?
            .pool_max_idle_per_host(0)
            .build()
            .map_err(client_error)?;
        Ok(Self {
            inner: Arc::new(Inner {
                protocol,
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

    /// The endpoint requests go to.
    #[must_use]
    pub fn base_url(&self) -> &BaseUrl {
        &self.inner.base_url
    }

    /// Sends a query. Transport failures and rate limit rejections by the broker are retried
    /// according to the policy (TRANSPORT-HTTP-50 to 53). A refusal by this client's own rate
    /// limiter is returned at once (TRANSPORT-HTTP-59).
    ///
    /// Decoding is left to the caller so that this function is not duplicated per response
    /// type.
    ///
    /// # Errors
    ///
    /// The error of the last attempt.
    pub async fn query(&self, query: &Query) -> Result<Raw<P::Page>> {
        let path = query.path;
        let api = query.api;
        let max_attempts = self.inner.retry.max_attempts().get();
        let mut attempt = 1_u32;
        // A query is resent after a token rejection at most once (TRANSPORT-HTTP-71).
        let mut fresh_token = FreshToken::Available;
        loop {
            let span =
                self.inner
                    .protocol
                    .span(RequestClass::Query, &query.method, path, api, attempt);
            let result = self
                .inner
                .query_once(query, &mut fresh_token)
                .instrument(span)
                .await;
            match result {
                // The caller asked for an error instead of a wait, so sleeping and trying
                // again here would be the wait it declined (TRANSPORT-HTTP-59).
                Err(QueryFailure::Limited(error)) => return Err(error),
                Err(QueryFailure::Failed(error))
                    if error.is_retryable() && attempt < max_attempts =>
                {
                    let delay = self.inner.retry.delay(attempt);
                    tracing::warn!(
                        path,
                        api,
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
                            api,
                            attempts = attempt,
                            kind = ?error.kind(),
                            "query still failed after retries"
                        );
                    }
                    return Err(error);
                }
                Ok((body, page)) => {
                    return Ok(Raw {
                        path,
                        body,
                        page,
                        sent_at: None,
                    });
                }
            }
        }
    }

    /// Downloads a public file from outside the broker's API.
    ///
    /// The request carries no key or token, and does not pass through the rate limiter: it
    /// goes to a different server, which knows nothing about the key. Failures that are worth
    /// retrying are retried like a query.
    ///
    /// # Errors
    ///
    /// A `Transport` error, a `Decode` error if the file is larger than `limit`, or `Other`
    /// for a status that asking again will not change.
    pub async fn download(&self, url: &Url, limit: usize) -> Result<Vec<u8>> {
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

    /// Sends a mutation exactly once and returns the accepted response without decoding it
    /// (TRANSPORT-HTTP-74). Sending and failures are those of [`Transport::mutate`]; once this
    /// returns a response, the broker has accepted the request.
    ///
    /// # Errors
    ///
    /// Every error says whether the order was not placed or whether that is unknown
    /// (ADR-0007).
    pub async fn mutate_undecoded(&self, mutation: Mutation) -> Result<Raw<P::Page>> {
        self.mutate_raw(mutation)
            .await
            .map_err(MutationFailure::into_error)
    }

    /// Sends a mutation exactly once (TRANSPORT-HTTP-43).
    ///
    /// If this future is dropped before sending, the request does not go out. If it is dropped
    /// after sending has started, the exchange runs to completion in a separate task
    /// (TRANSPORT-HTTP-48, 49).
    ///
    /// # Errors
    ///
    /// Every error says whether the order was not placed or whether that is unknown
    /// (ADR-0007).
    pub async fn mutate<T: DeserializeOwned>(
        &self,
        mutation: Mutation,
    ) -> Result<Response<T, P::Page>> {
        let raw = self.mutate_undecoded(mutation).await?;
        // The order was accepted, but the response could not be read (TRANSPORT-HTTP-47).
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
        mutation: Mutation,
    ) -> std::result::Result<Raw<P::Page>, MutationFailure> {
        let path = mutation.path;
        let api = mutation.api;
        let span = self
            .inner
            .protocol
            .span(RequestClass::Mutation, &mutation.method, path, api, 1);

        // Up to here nothing goes out if the future is dropped.
        let (prepared, authorization) = async {
            let authorization = self.inner.tokens.authorization().await?;
            let http_request = self.inner.build_mutation(mutation, authorization.clone());
            self.inner
                .limiter
                .acquire(RequestClass::Mutation, api)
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
        // between (TRANSPORT-HTTP-54). The task lives until the response arrives even if this
        // future is dropped.
        let sent_at = Timestamp::now();
        let (sender, receiver) = oneshot::channel();
        let inner = Arc::clone(&self.inner);
        runtime.spawn(
            async move {
                let exchange = inner.exchange(&inner.mutations, prepared).await;
                // A mutation is never resent. This only makes the next request go out with a
                // new token (TRANSPORT-HTTP-72), and it happens even when nobody is waiting.
                if let Exchange::Rejected(error) = &exchange
                    && inner.protocol.is_token_rejected(error)
                {
                    inner.token_rejected(&authorization, error).await;
                }
                if let Err(exchange) = sender.send(exchange) {
                    // If the order was accepted, log its order number. Nobody is receiving,
                    // so it would be lost anywhere but here (TRANSPORT-HTTP-49).
                    let order_number = match &exchange {
                        Exchange::Success { body, .. } => {
                            inner.protocol.accepted_order_number(body)
                        }
                        Exchange::Rejected(_)
                        | Exchange::NotConnected(_)
                        | Exchange::Undetermined(_) => None,
                    };
                    tracing::warn!(
                        path,
                        api,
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
            Exchange::Success { body, page } => Ok(Raw {
                path,
                body,
                page,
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
    /// This client's rate limiter refused a turn, so nothing was sent (TRANSPORT-HTTP-59).
    Limited(Error),
    /// Anything else. Whether it is retried depends on the kind of the error (TRANSPORT-HTTP-50).
    Failed(Error),
}

impl From<Error> for QueryFailure {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

impl<P: Protocol> Inner<P> {
    /// Makes one attempt at a query. If the broker rejects the token, it is sent once more with
    /// a new token (TRANSPORT-HTTP-71).
    async fn query_once(
        &self,
        query: &Query,
        fresh_token: &mut FreshToken,
    ) -> Result<(Vec<u8>, P::Page), QueryFailure> {
        loop {
            let authorization = self.tokens.authorization().await?;
            let request = self.build_query(query, authorization.clone());
            // Retries and resends go through the rate limiter again every time
            // (TRANSPORT-HTTP-41).
            self.limiter
                .acquire(RequestClass::Query, query.api)
                .await
                .map_err(QueryFailure::Limited)?;
            match self.exchange(&self.queries, request).await {
                Exchange::Success { body, page } => return Ok((body, page)),
                Exchange::Rejected(error) if self.protocol.is_token_rejected(&error) => {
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

    /// Has the token the broker rejected discarded (TRANSPORT-HTTP-70).
    async fn token_rejected(&self, authorization: &HeaderValue, error: &Error) {
        tracing::warn!(
            code = error.broker().map(hoga_core::BrokerError::code),
            "the broker rejected the token; discarding it"
        );
        self.tokens.rejected(authorization).await;
    }

    /// Builds the query to send. It does not use the network and cannot fail.
    fn build_query(&self, query: &Query, authorization: HeaderValue) -> reqwest::Request {
        let mut request = reqwest::Request::new(query.method.clone(), query.url.clone());
        let mut headers = self.protocol.headers(query.api, authorization);
        headers.extend(
            query
                .headers
                .iter()
                .map(|(name, value)| (name.clone(), value.clone())),
        );
        *request.headers_mut() = headers;
        if let Some(body) = &query.body {
            *request.body_mut() = Some(body.clone().into());
        }
        *request.timeout_mut() = Some(self.request_timeout);
        request
    }

    /// Builds the mutation to send. The body is moved, not cloned.
    fn build_mutation(&self, mutation: Mutation, authorization: HeaderValue) -> reqwest::Request {
        let mut request = reqwest::Request::new(mutation.method, mutation.url);
        let mut headers = self.protocol.headers(mutation.api, authorization);
        headers.extend(mutation.headers);
        // A mutation's connection is closed once the response has arrived
        // (TRANSPORT-HTTP-11). It is set last, so the request's own headers cannot undo it.
        headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
        *request.headers_mut() = headers;
        *request.body_mut() = mutation.body.map(Into::into);
        *request.timeout_mut() = Some(self.request_timeout);
        request
    }

    /// Sends the request and judges the response. The result is recorded on the current span.
    async fn exchange(
        &self,
        client: &reqwest::Client,
        request: reqwest::Request,
    ) -> Exchange<P::Page> {
        let started = Instant::now();
        let exchange = self.exchange_inner(client, request).await;
        let span = Span::current();
        span.record("elapsed_ms", duration_millis(started.elapsed()));
        span.record("outcome", Outcome::of(&exchange).as_str());
        if let Exchange::Rejected(error) = &exchange
            && let Some(broker) = error.broker()
        {
            span.record(P::CODE_FIELD, broker.code());
        }
        exchange
    }

    async fn exchange_inner(
        &self,
        client: &reqwest::Client,
        request: reqwest::Request,
    ) -> Exchange<P::Page> {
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
        Span::current().record("http_status", status);
        let page = self.protocol.page(response.headers());

        let body = match read_body(&mut response, MAX_BODY_BYTES).await {
            Ok(body) => body,
            Err(error) => return Exchange::Undetermined(error),
        };

        match self.protocol.judge(status, &body) {
            Judgement::Success => Exchange::Success { body, page },
            Judgement::Rejected(error) => Exchange::Rejected(error),
            Judgement::Unjudged(error) => Exchange::Undetermined(error),
        }
    }

    async fn download_once(&self, url: &Url, limit: usize) -> Result<Vec<u8>> {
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

/// The name of an outcome as it is logged.
#[derive(Clone, Copy)]
enum Outcome {
    Success,
    Rejected,
    NotConnected,
    Undetermined,
}

impl Outcome {
    const fn of<G>(exchange: &Exchange<G>) -> Self {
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

/// Classifies the error of a mutation the broker rejected (TRANSPORT-HTTP-45).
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
