//! The HTTP layer (`docs/spec/kis-http.md`).
//!
//! The transport itself is shared with the other broker crates (`hoga_transport::http`). This
//! module supplies what is particular to Korea Investment & Securities (KIS): the headers, how
//! a response is judged, and how the next page is asked for.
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

pub(crate) use config::{is_official, official};
use hoga_core::jiff::Timestamp;
use hoga_core::{Error, Result};
use hoga_transport::http as engine;
pub(crate) use hoga_transport::http::{
    BaseUrl, HttpConfig, Judgement, client_error, duration_millis, read_body, transport_error,
};
pub(crate) use hoga_transport::limit::{Limiter, RequestClass};
pub(crate) use hoga_transport::tokens::TokenSource;
pub(crate) use request::{Mutation, Query, Request};
use reqwest::Method;
use reqwest::header::{self, HeaderMap, HeaderName, HeaderValue};
pub(crate) use response::{is_token_rejected, judge};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tracing::{Span, field};

use crate::credentials::Keys;

const USER_AGENT: &str = concat!("hoga-kis/", env!("CARGO_PKG_VERSION"));
const CONTENT_TYPE: &str = "application/json; charset=utf-8";

/// A successful response.
#[derive(Debug)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "no caller reads the paging header or the sending time of a decoded response yet"
    )
)]
pub(crate) struct Response<T> {
    /// The body decoded into the caller's type.
    pub(crate) value: T,
    /// The `tr_cont` header of the response (KIS-HTTP-36). In a paginated query it tells
    /// whether there is a next page.
    pub(crate) tr_cont: Option<String>,
    /// When sending the mutation started (TRANSPORT-HTTP-58). Queries have none.
    pub(crate) sent_at: Option<Timestamp>,
}

impl<T> From<engine::Response<T, Option<String>>> for Response<T> {
    fn from(response: engine::Response<T, Option<String>>) -> Self {
        Self {
            value: response.value,
            tr_cont: response.page,
            sent_at: response.sent_at,
        }
    }
}

/// A response judged successful but not decoded yet.
///
/// It holds the body so that it can be decoded into a type that borrows from the body.
#[derive(Debug)]
pub(crate) struct Raw(engine::Raw<Option<String>>);

impl Raw {
    /// Decodes the body into the caller's type (TRANSPORT-HTTP-35). Strings may be borrowed
    /// from the body.
    pub(crate) fn decode<'a, T: Deserialize<'a>>(&'a self) -> Result<T> {
        self.0.decode()
    }

    /// Whether a paginated query has a next page (KIS-HTTP-36). It has one when `tr_cont` is
    /// `M` or `F`.
    pub(crate) fn has_next_page(&self) -> bool {
        matches!(self.0.page().as_deref(), Some("M" | "F"))
    }

    /// The body as KIS sent it (TRANSPORT-HTTP-73).
    pub(crate) fn body(&self) -> &[u8] {
        self.0.body()
    }

    /// When sending the mutation started (TRANSPORT-HTTP-58). Queries have none.
    pub(crate) fn sent_at(&self) -> Option<Timestamp> {
        self.0.sent_at()
    }
}

/// Sends requests to Korea Investment & Securities (KIS).
///
/// Clones share the connections and settings. The connections close when every clone has been
/// dropped.
#[derive(Clone)]
pub(crate) struct Transport {
    engine: engine::Transport<Kis>,
}

impl Transport {
    pub(crate) fn new(
        config: &HttpConfig,
        keys: Keys,
        tokens: Arc<dyn TokenSource>,
        limiter: Arc<dyn Limiter>,
    ) -> Result<Self> {
        Ok(Self {
            engine: engine::Transport::new(config, Kis { keys }, tokens, limiter)?,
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
            tr_id,
            payload,
        } = request;
        let mut headers = HeaderMap::new();
        if payload.next_page {
            // Asks for the next page (KIS-HTTP-39).
            headers.insert(
                HeaderName::from_static("tr_cont"),
                HeaderValue::from_static("N"),
            );
        }
        let query = engine::Query {
            path,
            api: tr_id,
            method: Method::GET,
            // The URL and query string are built only once.
            url: self.engine.base_url().join(path, &payload.params),
            headers,
            body: None,
        };
        self.engine.query(&query).await.map(Raw)
    }

    /// Downloads a public file from outside the Open API (KIS-SYMBOL-2 to 5).
    #[cfg(feature = "symbols")]
    pub(crate) async fn download(&self, url: &reqwest::Url, limit: usize) -> Result<Vec<u8>> {
        self.engine.download(url, limit).await
    }

    /// Sends a mutation exactly once (TRANSPORT-HTTP-43).
    pub(crate) async fn mutate<T: DeserializeOwned>(
        &self,
        request: Request<Mutation>,
    ) -> Result<Response<T>> {
        let mutation = engine::Mutation {
            path: request.path,
            api: request.tr_id,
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
            api: request.tr_id,
            method: Method::POST,
            url: self.engine.base_url().join(request.path, &[]),
            headers: HeaderMap::new(),
            body: Some(request.payload),
        };
        self.engine.mutate_undecoded(mutation).await.map(Raw)
    }
}

/// What the shared transport needs to know about KIS.
struct Kis {
    keys: Keys,
}

impl engine::Protocol for Kis {
    /// The `tr_cont` header of the response (KIS-HTTP-36).
    type Page = Option<String>;

    const USER_AGENT: &'static str = USER_AGENT;
    const CODE_FIELD: &'static str = "msg_cd";

    /// The span of one request (KIS-HTTP-60).
    fn span(
        &self,
        class: RequestClass,
        method: &Method,
        path: &'static str,
        tr_id: &'static str,
        attempt: u32,
    ) -> Span {
        tracing::debug_span!(
            "kis_http",
            method = method.as_str(),
            path,
            tr_id,
            class = class.as_str(),
            attempt,
            http_status = field::Empty,
            rt_cd = field::Empty,
            msg_cd = field::Empty,
            gt_uid = field::Empty,
            outcome = field::Empty,
            elapsed_ms = field::Empty,
        )
    }

    /// The headers attached to every request (KIS-HTTP-3).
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

    fn page(&self, headers: &HeaderMap) -> Option<String> {
        if let Some(gt_uid) = short_header(headers, "gt_uid") {
            Span::current().record("gt_uid", gt_uid);
        }
        short_header(headers, "tr_cont").map(str::to_owned)
    }

    fn judge(&self, http_status: u16, body: &[u8]) -> Judgement {
        let judgement = judge(http_status, body);
        if matches!(judgement, Judgement::Success) {
            Span::current().record("rt_cd", "0");
        }
        judgement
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
    let number = body.get("output")?.get("ODNO")?.as_str()?;
    let plausible =
        (1..=20).contains(&number.len()) && number.bytes().all(|byte| byte.is_ascii_digit());
    plausible.then(|| number.to_owned())
}

/// Reads only short ASCII header values, so that a value sent by the server is not trusted
/// and logged as is.
fn short_header<'a>(headers: &'a HeaderMap, name: &'static str) -> Option<&'a str> {
    let value = headers.get(name)?.to_str().ok()?;
    (value.len() <= 64).then_some(value)
}
