//! The representation of a request. Queries and mutations are distinct types (TRANSPORT-HTTP-40).

use hoga_core::broker::ErrorExt;
use hoga_core::{Error, ErrorKind, Result};
use reqwest::header::HeaderValue;
use serde::Serialize;

/// The kind of a request. Only [`Query`] and [`Mutation`] implement it.
///
/// Kiwoom Securities sends every request as a `POST` with a JSON body, so the HTTP method does
/// not tell a query from an order. The kind does: the path that retries takes only
/// `Request<Query>`, so code that passes a mutation to it does not compile.
pub(crate) trait Kind {
    /// What the request carries.
    type Payload: std::fmt::Debug + Send;
}

/// Marker for a query. The type has no values.
#[derive(Debug)]
pub(crate) enum Query {}

/// Marker for a mutation (order, amend, cancel). The type has no values.
#[derive(Debug)]
pub(crate) enum Mutation {}

impl Kind for Query {
    type Payload = QueryPayload;
}

impl Kind for Mutation {
    /// The JSON sent as the body.
    type Payload = Vec<u8>;
}

/// What a query carries.
#[derive(Debug)]
pub(crate) struct QueryPayload {
    /// The JSON sent as the body. A request for the next page sends the same body.
    pub(super) body: Vec<u8>,
    /// Where the next page starts, when this asks for one (KIWOOM-HTTP-39).
    pub(super) next: Option<NextKey>,
}

/// The value of the `next-key` response header: where the next page of a query starts.
///
/// It is only ever obtained from a response, so a request for the next page cannot be built
/// from a made-up key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NextKey(pub(super) HeaderValue);

/// One request.
///
/// `K` is [`Query`] or [`Mutation`].
#[derive(Debug)]
pub(crate) struct Request<K: Kind> {
    pub(super) path: &'static str,
    pub(super) api_id: &'static str,
    pub(super) payload: K::Payload,
}

impl<K: Kind> Request<K> {
    /// The path the request goes to.
    pub(crate) fn path(&self) -> &'static str {
        self.path
    }

    /// The API ID of the request.
    pub(crate) fn api_id(&self) -> &'static str {
        self.api_id
    }
}

impl Request<Query> {
    /// Creates a query. The parameters are sent as a JSON body.
    pub(crate) fn query(
        path: &'static str,
        api_id: &'static str,
        body: &impl Serialize,
    ) -> Result<Self> {
        let body = serde_json::to_vec(body).map_err(|_| {
            Error::new(
                ErrorKind::InvalidRequest,
                "cannot serialize the request body as JSON",
            )
        })?;
        Ok(Self {
            path,
            api_id,
            payload: QueryPayload { body, next: None },
        })
    }

    /// Asks for the page that starts at `next` (KIWOOM-HTTP-39).
    #[must_use]
    pub(crate) fn next_page(mut self, next: NextKey) -> Self {
        self.payload.next = Some(next);
        self
    }
}

impl Request<Mutation> {
    /// Creates a mutation. The parameters are sent as a JSON body.
    pub(crate) fn post(
        path: &'static str,
        api_id: &'static str,
        body: &impl Serialize,
    ) -> Result<Self> {
        let body = serde_json::to_vec(body).map_err(|_| {
            Error::new(
                ErrorKind::InvalidRequest,
                "cannot serialize the request body as JSON",
            )
            .order_not_placed()
        })?;
        Ok(Self {
            path,
            api_id,
            payload: body,
        })
    }
}
