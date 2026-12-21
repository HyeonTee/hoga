//! The representation of a request. Queries and mutations are distinct types (KIS-HTTP-40).

use hoga_core::broker::ErrorExt;
use hoga_core::{Error, ErrorKind, Result};
use serde::Serialize;

use super::RequestClass;

/// The kind of a request. Only [`Query`] and [`Mutation`] implement it.
///
/// Each kind fixes its payload, priority and HTTP method. Code that attaches a query's
/// parameters to a mutation, or the reverse, does not compile.
pub(crate) trait Kind {
    /// What the request carries.
    type Payload: std::fmt::Debug + Send;
    /// The class used by the rate limiter and in logs.
    const CLASS: RequestClass;
    /// The name of the HTTP method.
    const METHOD: &'static str;
}

/// Marker for a query. The type has no values.
#[derive(Debug)]
pub(crate) enum Query {}

/// Marker for a mutation (order, amend, cancel). The type has no values.
#[derive(Debug)]
pub(crate) enum Mutation {}

impl Kind for Query {
    type Payload = QueryPayload;
    const CLASS: RequestClass = RequestClass::Query;
    const METHOD: &'static str = "GET";
}

impl Kind for Mutation {
    /// The JSON sent as the `POST` body.
    type Payload = Vec<u8>;
    const CLASS: RequestClass = RequestClass::Mutation;
    const METHOD: &'static str = "POST";
}

/// What a query carries.
#[derive(Debug, Default)]
pub(crate) struct QueryPayload {
    /// The parameters sent in the `GET` query string.
    pub(super) params: Vec<(&'static str, String)>,
    /// Whether this asks for the next page of a paginated query (KIS-HTTP-39).
    pub(super) next_page: bool,
}

/// One request.
///
/// `K` is [`Query`] or [`Mutation`]. The path that retries takes only `Request<Query>`, so
/// code that passes a mutation to it does not compile.
#[derive(Debug)]
pub(crate) struct Request<K: Kind> {
    pub(super) path: &'static str,
    pub(super) tr_id: &'static str,
    pub(super) payload: K::Payload,
}

impl Request<Query> {
    /// Creates a `GET` query.
    pub(crate) fn get(path: &'static str, tr_id: &'static str) -> Self {
        Self {
            path,
            tr_id,
            payload: QueryPayload::default(),
        }
    }

    /// Adds a query parameter.
    #[must_use]
    pub(crate) fn param(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.payload.params.push((name, value.into()));
        self
    }

    /// Asks for the next page of a paginated query (KIS-HTTP-39).
    #[must_use]
    pub(crate) fn next_page(mut self) -> Self {
        self.payload.next_page = true;
        self
    }
}

impl Request<Mutation> {
    /// Creates a `POST` mutation. The parameters are sent as a JSON body.
    pub(crate) fn post(
        path: &'static str,
        tr_id: &'static str,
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
            tr_id,
            payload: body,
        })
    }
}
