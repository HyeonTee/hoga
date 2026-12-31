//! The representation of a request. Queries and mutations are distinct types (TRANSPORT-HTTP-40).

use std::fmt::{self, Write as _};

use hoga_core::broker::ErrorExt;
use hoga_core::{Error, ErrorKind, Result};
use serde::Serialize;

use super::ApiGroup;
use crate::account::AccountSeq;

/// The longest value placed in a path, in bytes (TOSS-HTTP-67).
const MAX_PATH_VALUE_BYTES: usize = 256;

/// The kind of a request. Only [`Query`] and [`Mutation`] implement it.
///
/// The path that retries takes only `Request<Query>`, so code that passes a mutation to it
/// does not compile.
pub(crate) trait Kind {
    /// What the request carries.
    type Payload: fmt::Debug + Send;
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
    type Payload = Payload;
}

/// What a mutation carries.
pub(crate) enum Payload {
    /// A `POST` with this JSON as the body (TOSS-HTTP-5).
    Post(Vec<u8>),
    /// A `DELETE` without a body (TOSS-RAW-3).
    Delete,
}

impl Payload {
    /// A `POST` with `body` as JSON.
    ///
    /// # Errors
    ///
    /// An `InvalidRequest` error marked as definitely not placed if the body cannot be
    /// serialized.
    pub(crate) fn post(body: &impl Serialize) -> Result<Self> {
        serde_json::to_vec(body).map(Self::Post).map_err(|_| {
            // serde's message can hold values of the body, so it is not kept.
            invalid("cannot serialize the request body as JSON").order_not_placed()
        })
    }

    /// The method the request is sent with.
    pub(crate) const fn method(&self) -> &'static str {
        match self {
            Self::Post(_) => "POST",
            Self::Delete => "DELETE",
        }
    }
}

impl fmt::Debug for Payload {
    /// Does not show the body (ADR-0011).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.method())
    }
}

/// Where a request goes: the template that is logged, and the path that is sent when values
/// were placed in the template (TOSS-HTTP-65, 67).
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

    /// A path with `value` in the place `{name}`, percent-encoded as one path segment
    /// (TOSS-HTTP-67).
    ///
    /// # Errors
    ///
    /// As [`Path::fill`].
    pub(crate) fn with_value(
        template: &'static str,
        name: &'static str,
        value: &str,
    ) -> Result<Self> {
        Self::fill(template, &[(name, value)])
    }

    /// A path with every place `{name}` of the template filled by the value of that name,
    /// each percent-encoded as one path segment (TOSS-HTTP-67, TOSS-RAW-4).
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::InvalidRequest`] when a value is empty, longer than 256 bytes or a
    /// dot segment (`.`, `..`), when the names of the places and of the values do not match one
    /// to one, or when the template would be read as another path (TOSS-RAW-5). The error
    /// names the place and never shows the value: an order ID is not logged (TOSS-HTTP-61).
    pub(crate) fn fill(template: &'static str, values: &[(&'static str, &str)]) -> Result<Self> {
        for (name, _) in values {
            let known = template
                .split('{')
                .skip(1)
                .filter_map(|part| part.split_once('}'))
                .any(|(place, _)| place == *name);
            if !known {
                return Err(invalid(format!(
                    "the path {template} has no place named {name}"
                )));
            }
        }

        let mut filled = String::with_capacity(template.len());
        let mut rest = template;
        while let Some((before, after)) = rest.split_once('{') {
            let Some((place, after)) = after.split_once('}') else {
                break;
            };
            push_literal(&mut filled, template, before)?;
            let mut given = values.iter().filter(|(name, _)| *name == place);
            let value = match (given.next(), given.next()) {
                (Some((_, value)), None) => value,
                (None, _) => {
                    return Err(invalid(format!(
                        "the path {template} has no value for {place}"
                    )));
                }
                (Some(_), Some(_)) => {
                    return Err(invalid(format!(
                        "the path {template} was given more than one value for {place}"
                    )));
                }
            };
            push_value(&mut filled, value)?;
            rest = after;
        }
        push_literal(&mut filled, template, rest)?;

        // A URL reads these as "this directory" and "the parent", so the request would go to
        // another path.
        if filled
            .split('/')
            .any(|segment| matches!(segment, "." | ".."))
        {
            return Err(invalid("the request path must not have a dot segment"));
        }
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

/// Adds a part of the template between places. Anything a URL would read as something other
/// than itself (`?`, `%`, `\`, a brace without its pair) is refused (TOSS-RAW-5).
fn push_literal(filled: &mut String, template: &str, literal: &str) -> Result<()> {
    if literal
        .bytes()
        .all(|byte| byte == b'/' || is_unreserved(byte))
    {
        filled.push_str(literal);
        Ok(())
    } else {
        Err(invalid(format!(
            "the path {template} holds a character a path cannot; parameters are added with `param` and values with `path_value`"
        )))
    }
}

/// Adds a value, percent-encoded so that it stays one segment (TOSS-HTTP-67).
fn push_value(filled: &mut String, value: &str) -> Result<()> {
    if value.is_empty() || value.len() > MAX_PATH_VALUE_BYTES {
        return Err(invalid(
            "a value placed in the request path must be 1 to 256 bytes long",
        ));
    }
    for byte in value.bytes() {
        if is_unreserved(byte) {
            filled.push(char::from(byte));
        } else {
            // Writing to a `String` does not fail.
            let _ = write!(filled, "%{byte:02X}");
        }
    }
    Ok(())
}

/// The unreserved characters of RFC 3986, which go into a path as they are.
const fn is_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidRequest, message.into())
}

/// One request.
///
/// `K` is [`Query`] or [`Mutation`].
#[derive(Debug)]
pub(crate) struct Request<K: Kind> {
    pub(super) path: Path,
    pub(super) group: ApiGroup,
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
    pub(crate) fn get(
        path: Path,
        group: ApiGroup,
        parameters: Vec<(&'static str, String)>,
    ) -> Self {
        Self {
            path,
            group,
            account: None,
            payload: parameters,
        }
    }
}

impl Request<Mutation> {
    /// Creates a mutation.
    pub(crate) fn mutation(path: Path, group: ApiGroup, payload: Payload) -> Self {
        Self {
            path,
            group,
            account: None,
            payload,
        }
    }

    /// Creates a mutation that is a `POST`. The parameters are sent as a JSON body.
    pub(crate) fn post(path: Path, group: ApiGroup, body: &impl Serialize) -> Result<Self> {
        Ok(Self::mutation(path, group, Payload::post(body)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANCEL: &str = "/api/v1/orders/{orderId}/cancel";

    #[test]
    fn toss_http_67_a_value_in_a_path_is_one_encoded_segment() {
        let plain = Path::with_value(CANCEL, "orderId", "ord_01HZX-abc.9~").unwrap();
        assert_eq!(plain.actual(), "/api/v1/orders/ord_01HZX-abc.9~/cancel");
        assert_eq!(plain.template(), CANCEL);

        let odd = Path::with_value(CANCEL, "orderId", "a/b?c#d e%+한").unwrap();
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
            let error = Path::with_value(CANCEL, "orderId", bad).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidRequest);
            assert!(!error.to_string().contains("xxxx"));
        }
        assert!(Path::with_value(CANCEL, "orderId", &"x".repeat(256)).is_ok());
        // A template without the placeholder is a mistake in hoga, reported, not sent.
        let error = Path::with_value("/api/v1/orders", "orderId", "1").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    }
}
