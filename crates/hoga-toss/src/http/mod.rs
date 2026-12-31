//! The HTTP layer (`docs/spec/toss-http.md`).
//!
//! The transport itself is shared with the other broker crates (`hoga_transport::http`). This
//! module supplies what is particular to Toss Securities: the method, address and headers of
//! a request, how a response is judged, and a rate limiter per group of APIs.
//!
//! A test named `toss_http_N` refers to requirement `TOSS-HTTP-N` of the spec.

mod config;
mod group;
mod request;
mod response;
#[cfg(test)]
pub(crate) mod test_server;
#[cfg(test)]
pub(crate) mod tests;

use std::sync::Arc;

pub(crate) use config::official;
pub use group::ApiGroup;
pub(crate) use group::{Group, GroupLimiters};
use hoga_core::jiff::Timestamp;
use hoga_core::{Error, Result};
use hoga_transport::http as engine;
pub(crate) use hoga_transport::http::{
    BaseUrl, HttpConfig, Judgement, client_error, duration_millis, read_body, transport_error,
};
pub(crate) use hoga_transport::limit::{Limiter, RequestClass};
pub(crate) use hoga_transport::tokens::TokenSource;
pub(crate) use request::{Mutation, Path, Payload, Query, Request};
use reqwest::Method;
use reqwest::header::{self, HeaderMap, HeaderName, HeaderValue};
pub(crate) use response::{BROKER, by_status, is_token_rejected, judge};
use serde::Deserialize;
use tracing::{Span, field};

use crate::account::AccountSeq;

pub(crate) const USER_AGENT: &str = concat!("hoga-toss/", env!("CARGO_PKG_VERSION"));
const CONTENT_TYPE: &str = "application/json";

/// The header that names the account a request is on (TOSS-HTTP-66).
const ACCOUNT_HEADER: HeaderName = HeaderName::from_static("x-tossinvest-account");
/// The header in which the broker returns the ID of a request (TOSS-HTTP-60).
const REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");
/// The longest request ID that is logged.
const MAX_REQUEST_ID_BYTES: usize = 128;

/// The `result` member of a successful body.
#[derive(Deserialize)]
struct Body<T> {
    result: T,
}

/// A response judged successful but not decoded yet.
///
/// It holds the body so that it can be decoded into a type that borrows from the body.
#[derive(Debug)]
pub(crate) struct Raw(engine::Raw<()>);

impl Raw {
    /// Decodes the `result` member into the caller's type (TRANSPORT-HTTP-35). Strings may
    /// be borrowed from the body.
    pub(crate) fn result<'a, T: Deserialize<'a>>(&'a self) -> Result<T> {
        self.0.decode::<Body<T>>().map(|body| body.result)
    }

    /// The body as Toss Securities sent it (TRANSPORT-HTTP-73).
    pub(crate) fn body(&self) -> &[u8] {
        self.0.body()
    }

    /// When sending the mutation started (TRANSPORT-HTTP-58). Queries have none.
    pub(crate) fn sent_at(&self) -> Option<Timestamp> {
        self.0.sent_at()
    }
}

/// Sends requests to Toss Securities.
///
/// Clones share the connections and settings. The connections close when every clone has been
/// dropped.
#[derive(Clone)]
pub(crate) struct Transport {
    engine: engine::Transport<Toss>,
}

impl Transport {
    pub(crate) fn new(
        config: &HttpConfig,
        tokens: Arc<dyn TokenSource>,
        limiter: Arc<dyn Limiter>,
    ) -> Result<Self> {
        Ok(Self {
            engine: engine::Transport::new(config, Toss, tokens, limiter)?,
        })
    }

    /// Sends a query, retrying as the policy says (TRANSPORT-HTTP-50 to 53, 59).
    pub(crate) async fn query(&self, request: Request<Query>) -> Result<Raw> {
        let Request {
            path,
            group,
            account,
            payload,
        } = request;
        let query = engine::Query {
            path: path.template(),
            api: group.name(),
            method: Method::GET,
            url: self.engine.base_url().join(path.actual(), &payload),
            headers: account_header(account),
            body: None,
        };
        self.engine.query(&query).await.map(Raw)
    }

    /// Sends a mutation exactly once and returns the accepted response undecoded
    /// (TRANSPORT-HTTP-43, 74).
    pub(crate) async fn mutate(&self, request: Request<Mutation>) -> Result<Raw> {
        let Request {
            path,
            group,
            account,
            payload,
        } = request;
        let mut headers = account_header(account);
        let (method, body) = match payload {
            Payload::Post(body) => {
                headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(CONTENT_TYPE));
                (Method::POST, Some(body))
            }
            Payload::Delete => (Method::DELETE, None),
        };
        let mutation = engine::Mutation {
            path: path.template(),
            api: group.name(),
            method,
            url: self.engine.base_url().join(path.actual(), &[]),
            headers,
            body,
        };
        self.engine.mutate_undecoded(mutation).await.map(Raw)
    }
}

/// The header naming the account, for a request on one (TOSS-HTTP-66).
fn account_header(account: Option<AccountSeq>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Some(seq) = account {
        let mut value = HeaderValue::from(seq.get());
        // Kept out of the debug output of a request.
        value.set_sensitive(true);
        headers.insert(ACCOUNT_HEADER, value);
    }
    headers
}

/// What the shared transport needs to know about Toss Securities.
struct Toss;

impl engine::Protocol for Toss {
    /// The next page is named in the body, where each feature reads it.
    type Page = ();

    const USER_AGENT: &'static str = USER_AGENT;
    const CODE_FIELD: &'static str = "code";

    /// The span of one request (TOSS-HTTP-60). An API is identified by its method and path
    /// template; `group` is the group it is limited in.
    fn span(
        &self,
        class: RequestClass,
        method: &Method,
        path: &'static str,
        group: &'static str,
        attempt: u32,
    ) -> Span {
        tracing::debug_span!(
            "toss_http",
            method = method.as_str(),
            path,
            group,
            class = class.as_str(),
            attempt,
            http_status = field::Empty,
            code = field::Empty,
            request_id = field::Empty,
            outcome = field::Empty,
            elapsed_ms = field::Empty,
        )
    }

    /// The header attached to every request (TOSS-HTTP-3).
    fn headers(&self, _group: &'static str, authorization: HeaderValue) -> HeaderMap {
        let mut headers = HeaderMap::with_capacity(4);
        headers.insert(header::AUTHORIZATION, authorization);
        headers
    }

    /// Nothing is read for paging. The transport calls this inside the span of the request
    /// as soon as the response headers arrive, so the request ID is recorded here
    /// (TOSS-HTTP-60).
    fn page(&self, headers: &HeaderMap) {
        if let Some(id) = request_id(headers) {
            Span::current().record("request_id", id);
        }
    }

    fn judge(&self, http_status: u16, body: &[u8]) -> Judgement {
        judge(http_status, body)
    }

    fn is_token_rejected(&self, error: &Error) -> bool {
        is_token_rejected(error)
    }

    /// Order IDs are not logged (TOSS-HTTP-61).
    fn accepted_order_number(&self, _body: &[u8]) -> Option<String> {
        None
    }
}

/// The request ID of a response, when it looks like one. Anything long or unprintable is
/// left out of the log.
fn request_id(headers: &HeaderMap) -> Option<&str> {
    let id = headers.get(REQUEST_ID_HEADER)?.to_str().ok()?;
    let plausible = (1..=MAX_REQUEST_ID_BYTES).contains(&id.len())
        && id.bytes().all(|byte| byte.is_ascii_graphic());
    plausible.then_some(id)
}

/// The settings common to every client of this crate (TRANSPORT-HTTP-4, 6, 7, 8).
pub(crate) fn client_builder(config: &HttpConfig) -> Result<reqwest::ClientBuilder> {
    engine::client_builder(config, USER_AGENT)
}
