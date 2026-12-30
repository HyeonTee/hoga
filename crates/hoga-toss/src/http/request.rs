//! The representation of a request. Queries and mutations are distinct types (TRANSPORT-HTTP-40).

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the features that build requests come after the HTTP layer"
    )
)]

use std::fmt::Write as _;

use hoga_core::broker::ErrorExt;
use hoga_core::{Error, ErrorKind, Result};
use serde::Serialize;

use super::Group;
use crate::account::AccountSeq;

/// The longest value placed in a path, in bytes (TOSS-HTTP-67).
const MAX_PATH_VALUE_BYTES: usize = 256;

/// The kind of a request. Only [`Query`] and [`Mutation`] implement it.
///
/// The path that retries takes only `Request<Query>`, so code that passes a mutation to it
/// does not compile.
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
    /// The parameters sent in the query string (TOSS-HTTP-5).
    type Payload = Vec<(&'static str, String)>;
}

impl Kind for Mutation {
    /// The JSON sent as the body (TOSS-HTTP-5).
    type Payload = Vec<u8>;
}

/// Where a request goes: the template that is logged, and the path that is sent when a value
/// was placed in the template (TOSS-HTTP-65, 67).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Path {
    template: &'static str,
    filled: Option<String>,
}

impl Path {
    /// A path without values in it.
    pub(crate) const fn fixed(path: &'static str) -> Self {
        Self {
            template: path,
            filled: None,
        }
    }

    /// A path with `value` in place of `placeholder` (such as `{orderId}`), percent-encoded
    /// as one path segment (TOSS-HTTP-67).
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::InvalidRequest`] when the value is empty, longer than 256 bytes or
    /// a dot segment (`.`, `..`), or when the template does not hold the placeholder.
    pub(crate) fn with_value(
        template: &'static str,
        placeholder: &'static str,
        value: &str,
    ) -> Result<Self> {
        if value.is_empty() || value.len() > MAX_PATH_VALUE_BYTES {
            // The value is not shown: an order ID is not logged (TOSS-HTTP-61).
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "a value placed in the request path must be 1 to 256 bytes long",
            ));
        }
        if matches!(value, "." | "..") {
            // A URL reads these as "this directory" and "the parent", encoded or not, so the
            // request would go to another path.
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "a value placed in the request path must not be a dot segment",
            ));
        }
        let Some((before, after)) = template.split_once(placeholder) else {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "the request path has no place for the value",
            ));
        };
        let mut filled = String::with_capacity(template.len().saturating_add(value.len()));
        filled.push_str(before);
        for byte in value.bytes() {
            // The unreserved characters of RFC 3986 go as they are; anything else, `/`
            // included, is encoded so that the value stays one segment.
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
                filled.push(char::from(byte));
            } else {
                // Writing to a `String` does not fail.
                let _ = write!(filled, "%{byte:02X}");
            }
        }
        filled.push_str(after);
        Ok(Self {
            template,
            filled: Some(filled),
        })
    }

    /// The template, which is what logs and errors show.
    pub(crate) fn template(&self) -> &'static str {
        self.template
    }

    /// The path that is sent.
    pub(super) fn actual(&self) -> &str {
        self.filled.as_deref().unwrap_or(self.template)
    }
}

/// One request.
///
/// `K` is [`Query`] or [`Mutation`].
#[derive(Debug)]
pub(crate) struct Request<K: Kind> {
    pub(super) path: Path,
    pub(super) group: Group,
    /// The account the request is on (TOSS-HTTP-66).
    pub(super) account: Option<AccountSeq>,
    pub(super) payload: K::Payload,
}

impl<K: Kind> Request<K> {
    /// Names the account the request is on (TOSS-HTTP-66).
    #[must_use]
    pub(crate) fn on_account(mut self, seq: AccountSeq) -> Self {
        self.account = Some(seq);
        self
    }
}

impl Request<Query> {
    /// Creates a query. The parameters are sent in the query string.
    pub(crate) fn get(path: Path, group: Group, parameters: Vec<(&'static str, String)>) -> Self {
        Self {
            path,
            group,
            account: None,
            payload: parameters,
        }
    }
}

impl Request<Mutation> {
    /// Creates a mutation. The parameters are sent as a JSON body.
    pub(crate) fn post(path: Path, group: Group, body: &impl Serialize) -> Result<Self> {
        let body = serde_json::to_vec(body).map_err(|_| {
            Error::new(
                ErrorKind::InvalidRequest,
                "cannot serialize the request body as JSON",
            )
            .order_not_placed()
        })?;
        Ok(Self {
            path,
            group,
            account: None,
            payload: body,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANCEL: &str = "/api/v1/orders/{orderId}/cancel";

    #[test]
    fn toss_http_67_a_value_in_a_path_is_one_encoded_segment() {
        let plain = Path::with_value(CANCEL, "{orderId}", "ord_01HZX-abc.9~").unwrap();
        assert_eq!(plain.actual(), "/api/v1/orders/ord_01HZX-abc.9~/cancel");
        assert_eq!(plain.template(), CANCEL);

        let odd = Path::with_value(CANCEL, "{orderId}", "a/b?c#d e%+한").unwrap();
        assert_eq!(
            odd.actual(),
            "/api/v1/orders/a%2Fb%3Fc%23d%20e%25%2B%ED%95%9C/cancel"
        );
    }

    #[test]
    fn toss_http_67_an_empty_or_long_value_is_refused_without_being_shown() {
        let long = "x".repeat(257);
        // `.` and `..` would send the request to another path.
        for bad in ["", long.as_str(), ".", ".."] {
            let error = Path::with_value(CANCEL, "{orderId}", bad).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidRequest);
            assert!(!error.to_string().contains("xxxx"));
        }
        assert!(Path::with_value(CANCEL, "{orderId}", &"x".repeat(256)).is_ok());
        // A template without the placeholder is a mistake in hoga, reported, not sent.
        let error = Path::with_value("/api/v1/orders", "{orderId}", "1").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    }
}
