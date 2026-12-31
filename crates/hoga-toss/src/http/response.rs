//! Judges responses and classifies errors (TOSS-HTTP-30 to TOSS-HTTP-34).
//!
//! This module only interprets the status code and body it is given.

use hoga_core::{BrokerError, Error, ErrorKind};
use hoga_transport::http::Judgement;
use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny};

/// The name recorded as the broker of an error (TOSS-HTTP-38).
pub(crate) const BROKER: &str = "toss";

/// The members used for judging. `result` is not read, only noticed.
#[derive(Deserialize)]
struct Envelope {
    #[serde(default, deserialize_with = "present")]
    result: bool,
    #[serde(default)]
    error: Option<ErrorMember>,
}

/// The `error` member: the error object of the API, or anything else. The token endpoint
/// puts a string there, which only the issuance request reads (TOSS-AUTH-64).
#[derive(Deserialize)]
#[serde(untagged)]
enum ErrorMember {
    Api(ApiError),
    Other(IgnoredAny),
}

/// The error object of the API. `data` is not kept: it can repeat values of the request
/// (TOSS-HTTP-62).
#[derive(Deserialize)]
struct ApiError {
    code: String,
    #[serde(default)]
    message: Option<String>,
}

/// Notes that a member is there, whatever its value is, `null` included.
fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    IgnoredAny::deserialize(deserializer)?;
    Ok(true)
}

/// Judges one response of the API. Queries and mutations use this table.
pub(crate) fn judge(http_status: u16, body: &[u8]) -> Judgement {
    if http_status == 204 && body.is_empty() {
        // How the `DELETE` APIs answer (TOSS-HTTP-69).
        return Judgement::Success;
    }
    let Some(envelope) = parse_object(body) else {
        return Judgement::unjudged(http_status);
    };
    match envelope.error {
        Some(ErrorMember::Api(error)) => broker_error(http_status, &error),
        Some(ErrorMember::Other(_)) => Judgement::unjudged(http_status),
        // A success-shaped body is still not a success unless the HTTP status is 200.
        None if envelope.result && http_status == 200 => Judgement::Success,
        None => Judgement::unjudged(http_status),
    }
}

/// Returns the members used for judging only when the body is a JSON object.
fn parse_object(body: &[u8]) -> Option<Envelope> {
    // An array can also deserialize into a struct, so first check that the body starts as an
    // object.
    let first = body.iter().find(|byte| !byte.is_ascii_whitespace())?;
    if *first != b'{' {
        return None;
    }
    serde_json::from_slice(body).ok()
}

fn broker_error(http_status: u16, error: &ApiError) -> Judgement {
    let broker = BrokerError::new(
        BROKER,
        &error.code,
        error.message.as_deref().unwrap_or_default(),
        Some(http_status),
    );
    if http_status >= 500 {
        // The server did not say what became of the request (TOSS-HTTP-32): a query may be
        // asked again, and the outcome of a mutation is unknown.
        return Judgement::Unjudged(
            Error::new(
                ErrorKind::Transport,
                "the broker answered with a server error",
            )
            .with_broker(broker),
        );
    }
    Judgement::Rejected(
        Error::new(
            classify(&error.code, http_status),
            "the broker rejected the request",
        )
        .with_broker(broker),
    )
}

/// Whether the broker rejected the token sent with the request (TOSS-AUTH-50).
pub(crate) fn is_token_rejected(error: &Error) -> bool {
    error.broker().is_some_and(|broker| {
        broker.http_status() == Some(401)
            && matches!(
                broker.code(),
                "invalid-token" | "expired-token" | "token-revoked"
            )
    })
}

/// Classifies a broker error code (TOSS-HTTP-33). The broker says its codes may grow, so a
/// code that is not in the table is classified by the HTTP status.
fn classify(code: &str, http_status: u16) -> ErrorKind {
    match code {
        "invalid-request"
        | "confirm-high-value-required"
        | "unsupported-content-type"
        | "account-header-required" => ErrorKind::InvalidRequest,
        // One code with several meanings; the status tells them apart.
        "edge-blocked" => match http_status {
            401 | 403 => ErrorKind::Auth,
            _ => ErrorKind::InvalidRequest,
        },
        "unsupported-market" => ErrorKind::Unsupported,
        "invalid-token"
        | "expired-token"
        | "token-revoked"
        | "login-user-not-found"
        | "ip-not-allowed"
        | "forbidden" => ErrorKind::Auth,
        "stock-not-found" | "account-not-found" | "order-not-found" => ErrorKind::NotFound,
        "order-hours-closed" => ErrorKind::MarketClosed,
        "already-filled"
        | "already-canceled"
        | "already-modified"
        | "already-rejected"
        | "already-processing"
        | "opposite-pending-order-exists"
        | "insufficient-buying-power"
        | "insufficient-sellable-quantity"
        | "price-out-of-range"
        | "stock-restricted"
        | "order-type-not-allowed"
        | "prerequisite-required"
        | "market-not-supported-for-stock"
        | "investor-exchange-not-integrated"
        | "modify-restricted"
        | "cancel-restricted"
        | "order-limit-exceeded"
        | "account-restricted"
        | "max-order-amount-exceeded" => ErrorKind::OrderRejected,
        "rate-limit-exceeded" | "edge-rate-limit-exceeded" => ErrorKind::RateLimited,
        _ => by_status(http_status),
    }
}

/// The kind of an error whose code says nothing hoga knows.
pub(crate) fn by_status(http_status: u16) -> ErrorKind {
    match http_status {
        400 => ErrorKind::InvalidRequest,
        401 | 403 => ErrorKind::Auth,
        404 => ErrorKind::NotFound,
        429 => ErrorKind::RateLimited,
        _ => ErrorKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error_body(code: &str) -> String {
        format!(
            r#"{{"error":{{"requestId":"req-1","code":"{code}","message":"사유","data":{{"field":"price","value":"70000"}}}}}}"#
        )
    }

    fn rejected(http_status: u16, code: &str) -> Error {
        match judge(http_status, error_body(code).as_bytes()) {
            Judgement::Rejected(error) => error,
            other => panic!("{code} at {http_status} was judged {other:?}"),
        }
    }

    fn unjudged(http_status: u16, body: &str) -> Error {
        match judge(http_status, body.as_bytes()) {
            Judgement::Unjudged(error) => error,
            other => panic!("{body} at {http_status} was judged {other:?}"),
        }
    }

    #[test]
    fn toss_http_30_success_needs_status_200_and_a_result() {
        for body in [
            r#"{"result":{"n":1}}"#,
            r#"{"result":[]}"#,
            r#"{"result":null}"#,
            r#"  {"extra":1,"result":"x"}"#,
        ] {
            assert!(
                matches!(judge(200, body.as_bytes()), Judgement::Success),
                "{body}"
            );
        }
        // The same body under another status is not a success.
        for status in [201, 204, 400, 500] {
            unjudged(status, r#"{"result":{"n":1}}"#);
        }
        // A body with both is an error.
        let both = r#"{"result":{},"error":{"code":"invalid-request","message":"m"}}"#;
        assert!(matches!(
            judge(200, both.as_bytes()),
            Judgement::Rejected(_)
        ));
    }

    #[test]
    fn toss_http_69_status_204_without_a_body_is_a_success() {
        assert!(matches!(judge(204, b""), Judgement::Success));
        // Neither half is enough alone.
        unjudged(200, "");
        unjudged(202, "");
        unjudged(204, "deleted");
    }

    #[test]
    fn toss_http_31_a_broker_error_keeps_the_code_and_the_message_and_drops_the_data() {
        let error = rejected(422, "price-out-of-range");

        let broker = error.broker().unwrap();
        assert_eq!(broker.code(), "price-out-of-range");
        assert_eq!(broker.message(), "사유");
        assert_eq!(broker.http_status(), Some(422));
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("70000"), "{shown}");
        assert!(!shown.contains("req-1"), "{shown}");

        // A missing message is an empty one.
        let bare = r#"{"error":{"code":"forbidden"}}"#;
        let Judgement::Rejected(error) = judge(403, bare.as_bytes()) else {
            panic!("not rejected");
        };
        assert_eq!(error.broker().unwrap().message(), "");
    }

    #[test]
    fn toss_http_32_a_server_error_does_not_judge_the_request() {
        for code in ["internal-error", "maintenance", "something-new"] {
            let error = unjudged(500, &error_body(code));

            assert_eq!(error.kind(), ErrorKind::Transport);
            assert!(error.is_retryable());
            assert_eq!(error.broker().unwrap().code(), code);
        }
        assert_eq!(
            unjudged(503, &error_body("maintenance")).kind(),
            ErrorKind::Transport
        );
    }

    #[test]
    fn toss_http_33_codes_are_classified_by_the_table() {
        let cases: &[(u16, &str, ErrorKind)] = &[
            (400, "invalid-request", ErrorKind::InvalidRequest),
            (
                400,
                "confirm-high-value-required",
                ErrorKind::InvalidRequest,
            ),
            (415, "unsupported-content-type", ErrorKind::InvalidRequest),
            (400, "account-header-required", ErrorKind::InvalidRequest),
            (400, "edge-blocked", ErrorKind::InvalidRequest),
            (404, "edge-blocked", ErrorKind::InvalidRequest),
            (414, "edge-blocked", ErrorKind::InvalidRequest),
            (401, "edge-blocked", ErrorKind::Auth),
            (403, "edge-blocked", ErrorKind::Auth),
            (400, "unsupported-market", ErrorKind::Unsupported),
            (401, "invalid-token", ErrorKind::Auth),
            (401, "expired-token", ErrorKind::Auth),
            (401, "token-revoked", ErrorKind::Auth),
            (401, "login-user-not-found", ErrorKind::Auth),
            (403, "ip-not-allowed", ErrorKind::Auth),
            (403, "forbidden", ErrorKind::Auth),
            (404, "stock-not-found", ErrorKind::NotFound),
            (404, "account-not-found", ErrorKind::NotFound),
            (404, "order-not-found", ErrorKind::NotFound),
            (409, "already-filled", ErrorKind::OrderRejected),
            (409, "already-canceled", ErrorKind::OrderRejected),
            (409, "already-modified", ErrorKind::OrderRejected),
            (409, "already-rejected", ErrorKind::OrderRejected),
            (409, "already-processing", ErrorKind::OrderRejected),
            (
                409,
                "opposite-pending-order-exists",
                ErrorKind::OrderRejected,
            ),
            (422, "order-hours-closed", ErrorKind::MarketClosed),
            (422, "insufficient-buying-power", ErrorKind::OrderRejected),
            (
                422,
                "insufficient-sellable-quantity",
                ErrorKind::OrderRejected,
            ),
            (422, "price-out-of-range", ErrorKind::OrderRejected),
            (422, "stock-restricted", ErrorKind::OrderRejected),
            (422, "order-type-not-allowed", ErrorKind::OrderRejected),
            (422, "prerequisite-required", ErrorKind::OrderRejected),
            (
                422,
                "market-not-supported-for-stock",
                ErrorKind::OrderRejected,
            ),
            (
                422,
                "investor-exchange-not-integrated",
                ErrorKind::OrderRejected,
            ),
            (422, "modify-restricted", ErrorKind::OrderRejected),
            (422, "cancel-restricted", ErrorKind::OrderRejected),
            (422, "order-limit-exceeded", ErrorKind::OrderRejected),
            (422, "account-restricted", ErrorKind::OrderRejected),
            (422, "max-order-amount-exceeded", ErrorKind::OrderRejected),
            (429, "rate-limit-exceeded", ErrorKind::RateLimited),
            (429, "edge-rate-limit-exceeded", ErrorKind::RateLimited),
        ];
        for (status, code, kind) in cases {
            assert_eq!(rejected(*status, code).kind(), *kind, "{code} at {status}");
        }
    }

    #[test]
    fn toss_http_33_an_unknown_code_is_classified_by_the_status() {
        let cases = [
            (400, ErrorKind::InvalidRequest),
            (401, ErrorKind::Auth),
            (403, ErrorKind::Auth),
            (404, ErrorKind::NotFound),
            (429, ErrorKind::RateLimited),
            (409, ErrorKind::Other),
            (422, ErrorKind::Other),
            (200, ErrorKind::Other),
        ];
        for (status, kind) in cases {
            let error = rejected(status, "a-code-added-later");
            assert_eq!(error.kind(), kind, "{status}");
            assert_eq!(error.broker().unwrap().code(), "a-code-added-later");
        }
    }

    #[test]
    fn toss_http_34_a_body_that_says_neither_is_classified_by_the_status() {
        let bodies = [
            "",
            "not json",
            "[]",
            r#"[{"result":1}]"#,
            "{}",
            r#"{"data":1}"#,
            r#"{"error":"invalid_client","error_description":"d"}"#,
            r#"{"error":{"message":"no code"}}"#,
            r#"{"error":{"code":7}}"#,
            r#"{"error":{"code":"x","message":{"nested":true}}}"#,
            r#"{"result":1"#,
        ];
        let cases = [
            (200, ErrorKind::Decode),
            (401, ErrorKind::Auth),
            (403, ErrorKind::Auth),
            (429, ErrorKind::RateLimited),
            (500, ErrorKind::Transport),
            (502, ErrorKind::Transport),
            (404, ErrorKind::Other),
        ];
        for body in bodies {
            for (status, kind) in cases {
                let error = unjudged(status, body);
                assert_eq!(error.kind(), kind, "{body} at {status}");
                assert_eq!(error.http_status(), Some(status));
                assert!(error.broker().is_none());
            }
        }
    }

    #[test]
    fn toss_http_38_a_broker_error_names_the_broker() {
        assert_eq!(
            rejected(404, "stock-not-found").broker().unwrap().broker(),
            "toss"
        );
    }

    #[test]
    fn toss_auth_50_only_the_three_codes_at_401_are_a_token_rejection() {
        for code in ["invalid-token", "expired-token", "token-revoked"] {
            assert!(is_token_rejected(&rejected(401, code)), "{code}");
            // The same code under another status is not one.
            assert!(!is_token_rejected(&rejected(403, code)), "{code}");
        }
        for (status, code) in [
            (401, "edge-blocked"),
            (401, "login-user-not-found"),
            (403, "ip-not-allowed"),
            (403, "forbidden"),
            (429, "rate-limit-exceeded"),
        ] {
            assert!(!is_token_rejected(&rejected(status, code)), "{code}");
        }
        assert!(!is_token_rejected(&unjudged(401, "{}")));
        assert!(!is_token_rejected(&Error::new(ErrorKind::Auth, "local")));
    }
}
