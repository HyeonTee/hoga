//! Parses token issuance responses (TOSS-AUTH-11 to TOSS-AUTH-13, TOSS-AUTH-54, TOSS-AUTH-64).
//!
//! This module only parses a body it is given; it sends no requests.

use hoga_core::broker::ErrorExt;
use hoga_core::{BrokerError, Error, ErrorKind, Result, Secret, StoredToken};
use hoga_transport::tokens::latest_expiry;
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;

use crate::http::{self, Judgement};

/// The fields read from an issuance response (TOSS-AUTH-11). `token_type` is not read.
#[derive(Deserialize)]
struct IssueResponse {
    access_token: Option<String>,
    expires_in: Option<serde_json::Value>,
}

/// A refusal in the OAuth form (TOSS-AUTH-64).
#[derive(Deserialize)]
struct OAuthError {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

/// Extracts the token and its expiry from an issuance response that came with HTTP 200.
///
/// `sent_at` is when the request went out and `now` is when the response arrived. Errors
/// never carry the response body, because the body contains the token.
pub(super) fn parse_issue_response(
    body: &[u8],
    sent_at: Timestamp,
    now: Timestamp,
) -> Result<StoredToken> {
    let response: IssueResponse = serde_json::from_slice(body).map_err(|error| {
        decode_error(format!(
            "token issuance response is not the expected JSON (line {}, column {})",
            error.line(),
            error.column()
        ))
    })?;

    let token = Secret::new(response.access_token.unwrap_or_default());
    if token.expose().is_empty() {
        return Err(decode_error("token issuance response has no access_token"));
    }
    let lifetime = response
        .expires_in
        .as_ref()
        .and_then(serde_json::Value::as_u64)
        .filter(|seconds| *seconds > 0)
        .and_then(|seconds| i64::try_from(seconds).ok())
        .ok_or_else(|| {
            decode_error("token issuance response: expires_in is not a positive integer")
        })?;
    // The lifetime runs from when the request was sent (TOSS-AUTH-12).
    let expires_at = sent_at
        .checked_add(SignedDuration::from_secs(lifetime))
        .map_err(|_| decode_error("token issuance response: expires_in does not fit a time"))?;
    if expires_at <= now {
        return Err(decode_error(
            "token issuance response: the token had expired when it arrived",
        ));
    }
    // An absurdly distant expiry is not trusted and is cut short (TOSS-AUTH-54). This prevents
    // using an invalidated token until that time without ever refreshing it.
    let expires_at = expires_at.min(latest_expiry(now));
    StoredToken::from_secret(token, expires_at).map_err(|_| {
        decode_error("token issuance response: access_token cannot be used in an HTTP header")
    })
}

/// The error of an issuance response that came with another status than 200 (TOSS-AUTH-64).
pub(super) fn parse_refusal(http_status: u16, body: &[u8]) -> Error {
    if let Ok(refusal) = serde_json::from_slice::<OAuthError>(body) {
        let kind = match http_status {
            500..=599 => ErrorKind::Transport,
            _ => http::by_status(http_status),
        };
        return Error::new(kind, "the broker refused to issue a token").with_broker(
            BrokerError::new(
                http::BROKER,
                &refusal.error,
                refusal.error_description.as_deref().unwrap_or_default(),
                Some(http_status),
            ),
        );
    }
    // A refusal from in front of the server comes in the form of the other APIs, or in none.
    match http::judge(http_status, body) {
        Judgement::Rejected(error) | Judgement::Unjudged(error) => error,
        Judgement::Success => Error::new(
            ErrorKind::Other,
            format!("cannot judge the token issuance response (HTTP {http_status})"),
        )
        .with_http_status(http_status),
    }
}

fn decode_error(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Decode, message)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const TOKEN: &str = "tsat_live_token-body-that-must-never-be-logged";
    const DAY: i64 = 86_400;

    fn at(unix_seconds: i64) -> Timestamp {
        Timestamp::from_second(unix_seconds).unwrap()
    }

    /// When the request went out.
    fn sent() -> Timestamp {
        at(1_798_600_000)
    }

    /// When the response arrived, two seconds later.
    fn arrived() -> Timestamp {
        at(1_798_600_002)
    }

    fn body(token: &str, expires_in: &str) -> Vec<u8> {
        format!(r#"{{"access_token":"{token}","token_type":"Bearer","expires_in":{expires_in}}}"#)
            .into_bytes()
    }

    fn parse(body: &[u8]) -> Result<StoredToken> {
        parse_issue_response(body, sent(), arrived())
    }

    fn assert_decode_error(result: Result<StoredToken>) -> Error {
        let error = result.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Decode);
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("tsat_live"), "{shown}");
        error
    }

    #[test]
    fn toss_auth_11_the_access_token_is_used_and_the_token_type_is_not_read() {
        let token = parse(&body(TOKEN, "86400")).unwrap();
        assert_eq!(token.expose_token(), TOKEN);

        for other in [
            format!(r#"{{"access_token":"{TOKEN}","expires_in":86400}}"#),
            format!(
                r#"{{"access_token":"{TOKEN}","token_type":7,"expires_in":86400,"scope":"x"}}"#
            ),
        ] {
            assert_eq!(parse(other.as_bytes()).unwrap().expose_token(), TOKEN);
        }
    }

    #[test]
    fn toss_auth_12_the_lifetime_runs_from_when_the_request_was_sent() {
        let token = parse(&body(TOKEN, "86400")).unwrap();

        assert_eq!(token.expires_at(), at(1_798_600_000 + DAY));

        let short = parse(&body(TOKEN, "600")).unwrap();
        assert_eq!(short.expires_at(), at(1_798_600_600));
    }

    #[test]
    fn toss_auth_13_a_success_without_a_usable_token_is_a_decode_error() {
        for bad in [
            br#"{"token_type":"Bearer","expires_in":86400}"#.to_vec(),
            br#"{"access_token":null,"expires_in":86400}"#.to_vec(),
            body("", "86400"),
            body("line\\nbreak", "86400"),
            body("\\u0007bell", "86400"),
            b"not json".to_vec(),
            b"[]".to_vec(),
            Vec::new(),
        ] {
            assert_decode_error(parse(&bad));
        }
    }

    #[test]
    fn toss_auth_13_a_success_without_a_usable_lifetime_is_a_decode_error() {
        for bad in [
            "0",
            "-1",
            "86400.5",
            "\"86400\"",
            "null",
            "true",
            "[86400]",
            "18446744073709551615",
            "9223372036854775807",
        ] {
            assert_decode_error(parse(&body(TOKEN, bad)));
        }
        let missing = format!(r#"{{"access_token":"{TOKEN}"}}"#);
        assert_decode_error(parse(missing.as_bytes()));
        // A lifetime that ended before the response arrived.
        assert_decode_error(parse(&body(TOKEN, "1")));
        assert_decode_error(parse(&body(TOKEN, "2")));
        assert!(parse(&body(TOKEN, "3")).is_ok());
    }

    #[test]
    fn toss_auth_54_a_distant_expiry_is_cut_to_25_hours_from_now() {
        let cap = arrived() + Duration::from_secs(25 * 60 * 60);

        let year = parse(&body(TOKEN, "31536000")).unwrap();
        assert_eq!(year.expires_at(), cap);

        // 25 hours from the send time is within 25 hours of now, and is kept.
        let within = parse(&body(TOKEN, "90000")).unwrap();
        assert_eq!(within.expires_at(), at(1_798_600_000 + 90_000));
        let over = parse(&body(TOKEN, "90003")).unwrap();
        assert_eq!(over.expires_at(), cap);
    }

    #[test]
    fn toss_auth_64_a_refusal_is_read_in_the_oauth_form() {
        let cases: &[(u16, &str, ErrorKind)] = &[
            (401, "invalid_client", ErrorKind::Auth),
            (400, "invalid_request", ErrorKind::InvalidRequest),
            (403, "access_denied", ErrorKind::Auth),
            (429, "slow_down", ErrorKind::RateLimited),
            (500, "server_error", ErrorKind::Transport),
            (503, "temporarily_unavailable", ErrorKind::Transport),
            (418, "something_else", ErrorKind::Other),
        ];
        for (status, code, kind) in cases {
            let body = format!(
                r#"{{"error":"{code}","error_description":"client_secret 이 올바르지 않습니다"}}"#
            );

            let error = parse_refusal(*status, body.as_bytes());

            assert_eq!(error.kind(), *kind, "{code}");
            let broker = error.broker().unwrap();
            assert_eq!(broker.broker(), "toss");
            assert_eq!(broker.code(), *code);
            assert_eq!(broker.message(), "client_secret 이 올바르지 않습니다");
            assert_eq!(broker.http_status(), Some(*status));
        }

        // The description is optional.
        let bare = parse_refusal(401, br#"{"error":"invalid_client"}"#);
        assert_eq!(bare.broker().unwrap().message(), "");
    }

    #[test]
    fn toss_auth_64_a_refusal_in_another_form_is_classified_like_any_response() {
        // The form of the other APIs.
        let api = br#"{"error":{"requestId":"r","code":"edge-blocked","message":"blocked"}}"#;
        let error = parse_refusal(403, api);
        assert_eq!(error.kind(), ErrorKind::Auth);
        assert_eq!(error.broker().unwrap().code(), "edge-blocked");

        // No form at all: by the HTTP status.
        for (status, kind) in [
            (403, ErrorKind::Auth),
            (429, ErrorKind::RateLimited),
            (502, ErrorKind::Transport),
            (404, ErrorKind::Other),
        ] {
            let error = parse_refusal(status, b"<html>gateway</html>");
            assert_eq!(error.kind(), kind);
            assert_eq!(error.http_status(), Some(status));
            assert!(error.broker().is_none());
            assert!(!format!("{error:?}").contains("gateway"));
        }
    }
}
