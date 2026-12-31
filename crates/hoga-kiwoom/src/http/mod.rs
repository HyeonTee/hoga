//! The HTTP layer (`docs/spec/kiwoom-http.md`).
//!
//! The transport itself is shared with the other broker crates (`hoga_transport::http`). This
//! module supplies what is particular to Kiwoom Securities: the headers, how a response is
//! judged, how the next page is asked for, and a rate limiter per API.
//!
//! A test named `kiwoom_http_N` refers to requirement `KIWOOM-HTTP-N` of the spec.

mod config;
mod request;
mod response;
#[cfg(test)]
pub(crate) mod test_server;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

pub(crate) use config::{is_official, official};
use hoga_core::jiff::Timestamp;
use hoga_core::{BoxFuture, Error, RateLimiter, Result};
use hoga_transport::http as engine;
pub(crate) use hoga_transport::http::{
    BaseUrl, HttpConfig, Judgement, client_error, duration_millis, read_body, tls_config,
    transport_error,
};
pub(crate) use hoga_transport::limit::{Limiter, RequestClass};
pub(crate) use hoga_transport::tokens::TokenSource;
pub(crate) use request::{Mutation, NextKey, Query, Request};
use reqwest::Method;
use reqwest::header::{self, HeaderMap, HeaderName, HeaderValue};
pub(crate) use response::{is_token_rejected, judge};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tracing::{Span, field};

const USER_AGENT: &str = concat!("hoga-kiwoom/", env!("CARGO_PKG_VERSION"));
pub(crate) const CONTENT_TYPE: &str = "application/json;charset=UTF-8";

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
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "no caller reads the next page or the sending time of a decoded response yet"
    )
)]
pub(crate) struct Response<T> {
    /// The body decoded into the caller's type.
    pub(crate) value: T,
    /// Where the next page starts, when the response says there is one (KIWOOM-HTTP-36).
    pub(crate) next: Option<NextKey>,
    /// When sending the mutation started (TRANSPORT-HTTP-58). Queries have none.
    pub(crate) sent_at: Option<Timestamp>,
}

impl<T> From<engine::Response<T, Option<NextKey>>> for Response<T> {
    fn from(response: engine::Response<T, Option<NextKey>>) -> Self {
        Self {
            value: response.value,
            next: response.page,
            sent_at: response.sent_at,
        }
    }
}

/// A response judged successful but not decoded yet.
///
/// It holds the body so that it can be decoded into a type that borrows from the body.
#[derive(Debug)]
pub(crate) struct Raw(engine::Raw<Option<NextKey>>);

impl Raw {
    /// Decodes the body into the caller's type (TRANSPORT-HTTP-35). Strings may be borrowed
    /// from the body.
    pub(crate) fn decode<'a, T: Deserialize<'a>>(&'a self) -> Result<T> {
        self.0.decode()
    }

    /// Where the next page of a paginated query starts, if it has one (KIWOOM-HTTP-36).
    pub(crate) fn next_page(&self) -> Option<&NextKey> {
        self.0.page().as_ref()
    }

    /// The body as Kiwoom Securities sent it (TRANSPORT-HTTP-73).
    pub(crate) fn body(&self) -> &[u8] {
        self.0.body()
    }

    /// When sending the mutation started (TRANSPORT-HTTP-58). Queries have none.
    pub(crate) fn sent_at(&self) -> Option<Timestamp> {
        self.0.sent_at()
    }
}

/// Sends requests to Kiwoom Securities.
///
/// Clones share the connections and settings. The connections close when every clone has been
/// dropped.
#[derive(Clone)]
pub(crate) struct Transport {
    engine: engine::Transport<Kiwoom>,
}

impl Transport {
    pub(crate) fn new(
        config: &HttpConfig,
        tokens: Arc<dyn TokenSource>,
        limiter: Arc<dyn Limiter>,
    ) -> Result<Self> {
        Ok(Self {
            engine: engine::Transport::new(config, Kiwoom, tokens, limiter)?,
        })
    }

    /// Sends a query and decodes the body into the caller's type.
    #[cfg(test)]
    pub(crate) async fn query<T: DeserializeOwned>(
        &self,
        request: Request<Query>,
    ) -> Result<Response<T>> {
        Ok(self.query_raw(request).await?.0.into_response()?.into())
    }

    /// Sends a query, retrying as the policy says (TRANSPORT-HTTP-50 to 53, 59).
    pub(crate) async fn query_raw(&self, request: Request<Query>) -> Result<Raw> {
        let Request {
            path,
            api_id,
            payload,
        } = request;
        let mut headers = HeaderMap::new();
        if let Some(NextKey(key)) = payload.next {
            // Asks for the page that starts at the key (KIWOOM-HTTP-39).
            headers.insert(
                HeaderName::from_static("cont-yn"),
                HeaderValue::from_static("Y"),
            );
            headers.insert(HeaderName::from_static("next-key"), key);
        }
        let query = engine::Query {
            path,
            api: api_id,
            method: Method::POST,
            url: self.engine.base_url().join(path, &[]),
            headers,
            body: Some(payload.body),
        };
        self.engine.query(&query).await.map(Raw)
    }

    /// Sends a mutation exactly once (TRANSPORT-HTTP-43).
    pub(crate) async fn mutate<T: DeserializeOwned>(
        &self,
        request: Request<Mutation>,
    ) -> Result<Response<T>> {
        let mutation = engine::Mutation {
            path: request.path,
            api: request.api_id,
            method: Method::POST,
            url: self.engine.base_url().join(request.path, &[]),
            headers: HeaderMap::new(),
            body: Some(request.payload),
        };
        self.engine.mutate(mutation).await.map(Response::from)
    }

    /// Sends a mutation exactly once and returns the accepted response undecoded
    /// (TRANSPORT-HTTP-74).
    pub(crate) async fn mutate_raw(&self, request: Request<Mutation>) -> Result<Raw> {
        let mutation = engine::Mutation {
            path: request.path,
            api: request.api_id,
            method: Method::POST,
            url: self.engine.base_url().join(request.path, &[]),
            headers: HeaderMap::new(),
            body: Some(request.payload),
        };
        self.engine.mutate_undecoded(mutation).await.map(Raw)
    }
}

/// What the shared transport needs to know about Kiwoom Securities.
struct Kiwoom;

impl engine::Protocol for Kiwoom {
    /// Where the next page starts, when the response says there is one (KIWOOM-HTTP-36).
    type Page = Option<NextKey>;

    const USER_AGENT: &'static str = USER_AGENT;
    const CODE_FIELD: &'static str = "code";

    /// The span of one request (KIWOOM-HTTP-60). Every request is a `POST`, so the method is
    /// left out.
    fn span(
        &self,
        class: RequestClass,
        _method: &Method,
        path: &'static str,
        api_id: &'static str,
        attempt: u32,
    ) -> Span {
        tracing::debug_span!(
            "kiwoom_http",
            path,
            api_id,
            class = class.as_str(),
            attempt,
            http_status = field::Empty,
            code = field::Empty,
            outcome = field::Empty,
            elapsed_ms = field::Empty,
        )
    }

    /// The headers attached to every request (KIWOOM-HTTP-3).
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

    fn page(&self, headers: &HeaderMap) -> Option<NextKey> {
        next_key(headers)
    }

    fn judge(&self, http_status: u16, body: &[u8]) -> Judgement {
        judge(http_status, body)
    }

    fn is_token_rejected(&self, error: &Error) -> bool {
        is_token_rejected(error)
    }

    fn accepted_order_number(&self, body: &[u8]) -> Option<String> {
        accepted_order_number(body)
    }
}

/// The settings common to every client of this crate (TRANSPORT-HTTP-4, 6, 7, 8).
pub(crate) fn client_builder(config: &HttpConfig) -> Result<reqwest::ClientBuilder> {
    engine::client_builder(config, USER_AGENT)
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

/// Where the next page starts: the `next-key` header, when `cont-yn` is `Y` (KIWOOM-HTTP-36).
/// A key that is empty or too long to be one is not a next page.
fn next_key(headers: &HeaderMap) -> Option<NextKey> {
    let more = headers.get("cont-yn")?.as_bytes() == b"Y";
    let key = headers.get("next-key")?;
    (more && (1..=256).contains(&key.len())).then(|| NextKey(key.clone()))
}
