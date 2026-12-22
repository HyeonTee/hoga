//! Parses token issuance responses (KIWOOM-AUTH-11 to KIWOOM-AUTH-13, KIWOOM-AUTH-54).
//!
//! This module only parses a body it is given; it sends no requests. Rejections are classified
//! with the same table as other requests (`http::judge`).

use std::time::Duration;

use hoga_core::{Error, ErrorKind, Result, Secret, StoredToken};
use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz;
use serde::Deserialize;

/// The offset of Korean time (KST) from UTC, in hours. Korea does not observe daylight saving
/// time.
const KST_OFFSET_HOURS: i8 = 9;

/// The furthest expiry that is trusted for a token. Kiwoom Securities tokens
/// are valid for 24 hours; one more hour allows for clock differences (KIWOOM-AUTH-54,
/// KIWOOM-AUTH-55).
pub(crate) const MAX_TOKEN_LIFETIME: Duration = Duration::from_secs(25 * 60 * 60);

/// The fields read from an issuance response (KIWOOM-AUTH-11).
#[derive(Deserialize)]
struct IssueResponse {
    token: Option<String>,
    expires_dt: Option<String>,
}

/// Extracts the token and its expiry from an issuance response that came with HTTP 200.
///
/// Errors never carry the response body, because the body contains the token.
pub(crate) fn parse_issue_response(body: &[u8], now: Timestamp) -> Result<StoredToken> {
    let response: IssueResponse = serde_json::from_slice(body).map_err(|error| {
        decode_error(format!(
            "token issuance response is not the expected JSON (line {}, column {})",
            error.line(),
            error.column()
        ))
    })?;

    let token = Secret::new(response.token.unwrap_or_default());
    if token.expose().is_empty() {
        return Err(decode_error("token issuance response has no token"));
    }
    let Some(expires_at) = response.expires_dt.as_deref().and_then(parse_kst) else {
        return Err(decode_error(
            "token issuance response: cannot parse expires_dt",
        ));
    };
    if expires_at <= now {
        return Err(decode_error(
            "token issuance response: the expiry is earlier than the current time",
        ));
    }
    // An absurdly distant expiry is not trusted and is cut short (KIWOOM-AUTH-54). This prevents
    // using an invalidated token until that time without ever refreshing it.
    let expires_at = expires_at.min(latest_expiry(now));
    StoredToken::from_secret(token, expires_at).map_err(|_| {
        decode_error("token issuance response: token cannot be used in an HTTP header")
    })
}

/// The furthest expiry that is trusted for a token received now.
pub(crate) fn latest_expiry(now: Timestamp) -> Timestamp {
    jiff::SignedDuration::try_from(MAX_TOKEN_LIFETIME)
        .ok()
        .and_then(|lifetime| now.checked_add(lifetime).ok())
        .unwrap_or(Timestamp::MAX)
}

fn decode_error(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Decode, message)
}

/// Converts Korean time (KST) in the form `YYYYMMDDHHmmss` to a timestamp (KIWOOM-AUTH-12).
///
/// Returns `None` if the form is not exact or the date is not on the calendar. The digits are
/// checked here; calendar arithmetic and time zone conversion are left to jiff (ADR-0015).
fn parse_kst(text: &str) -> Option<Timestamp> {
    if text.len() != 14 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i16>().ok();
    let small = |range: std::ops::Range<usize>| i8::try_from(number(range)?).ok();
    let local = DateTime::new(
        number(0..4)?,
        small(4..6)?,
        small(6..8)?,
        small(8..10)?,
        small(10..12)?,
        small(12..14)?,
        0,
    )
    .ok()?;
    tz::offset(KST_OFFSET_HOURS).to_timestamp(local).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzUxMiJ9.token-body.signature";

    fn at(unix_seconds: i64) -> Timestamp {
        Timestamp::from_second(unix_seconds).unwrap()
    }

    /// 20261217143506 KST, the measured time of issuance.
    fn now() -> Timestamp {
        at(1_797_485_706)
    }

    fn body(token: &str, expired: &str) -> Vec<u8> {
        format!(
            r#"{{"expires_dt":"{expired}","token_type":"Bearer","token":"{token}","return_code":0,"return_msg":"정상적으로 처리되었습니다"}}"#
        )
        .into_bytes()
    }

    fn assert_decode_error(result: Result<StoredToken>) -> Error {
        let error = result.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Decode);
        assert!(!error.is_retryable());
        assert!(!format!("{error} {error:?}").contains(TOKEN));
        error
    }

    #[test]
    fn kiwoom_auth_11_reads_the_token_and_its_expiry_from_the_measured_response() {
        let token = parse_issue_response(&body(TOKEN, "20261218143511"), now()).unwrap();

        assert_eq!(token.expose_token(), TOKEN);
        assert_eq!(token.expires_at(), at(1_797_572_111));
    }

    #[test]
    fn kiwoom_auth_11_ignores_fields_it_does_not_know() {
        let extra = br#"{"token":"t","expires_dt":"20261218143511","new_field":{"nested":true}}"#;

        assert!(parse_issue_response(extra, now()).is_ok());
    }

    #[test]
    fn kiwoom_auth_12_reads_the_expiry_as_korea_standard_time() {
        let cases = [
            ("19700101090000", 0_i64),
            ("19700101090001", 1),
            ("20000301090000", 951_868_800),
            ("20240229090000", 1_709_164_800),
            ("20241231235959", 1_735_657_199),
            ("20250101000000", 1_735_657_200),
            ("20261218143511", 1_797_572_111),
        ];

        for (text, unix_seconds) in cases {
            assert_eq!(parse_kst(text), Some(at(unix_seconds)), "{text}");
        }
    }

    #[test]
    fn kiwoom_auth_12_rejects_anything_but_the_exact_format() {
        for text in [
            "",
            "20261218",
            "143511",
            "2026121814351",
            "202612181435110",
            "20261218143511 ",
            " 20261218143511",
            "2026-12-18 14:35:11",
            "20261218T143511",
            "2026121814351a",
            "+0261218143511",
            "2026121814351-",
            "２０２６1218143511",
        ] {
            assert_eq!(parse_kst(text), None, "{text:?}");
        }
    }

    #[test]
    fn kiwoom_auth_12_rejects_dates_and_times_that_do_not_exist() {
        for text in [
            "20260018143511",
            "20261318143511",
            "20261200143511",
            "20261232143511",
            "20261131143511",
            "20260229143511",
            "21000229143511",
            "20261218240000",
            "20261218146011",
            "20261218143560",
        ] {
            assert_eq!(parse_kst(text), None, "{text}");
        }
        assert!(parse_kst("20000229143511").is_some());
    }

    #[test]
    fn kiwoom_auth_12_reads_times_before_the_unix_epoch_as_they_are() {
        // Such an expiry is earlier than the current time, so KIWOOM-AUTH-13 filters it out.
        assert_eq!(parse_kst("19700101085959"), Some(at(-1)));
        assert_eq!(parse_kst("19691231090000"), Some(at(-86_400)));
    }

    #[test]
    fn kiwoom_auth_13_missing_or_empty_token_is_a_decode_error() {
        assert_decode_error(parse_issue_response(
            br#"{"expires_dt":"20261218143511"}"#,
            now(),
        ));
        assert_decode_error(parse_issue_response(
            br#"{"token":null,"expires_dt":"20261218143511"}"#,
            now(),
        ));
        assert_decode_error(parse_issue_response(&body("", "20261218143511"), now()));
    }

    #[test]
    fn kiwoom_auth_13_missing_or_unreadable_expiry_is_a_decode_error() {
        let missing = format!(r#"{{"token":"{TOKEN}","return_code":0}}"#);

        assert_decode_error(parse_issue_response(missing.as_bytes(), now()));
        assert_decode_error(parse_issue_response(&body(TOKEN, ""), now()));
        assert_decode_error(parse_issue_response(&body(TOKEN, "tomorrow"), now()));
        assert_decode_error(parse_issue_response(&body(TOKEN, "20260230000000"), now()));
    }

    #[test]
    fn kiwoom_auth_13_expiry_that_is_not_in_the_future_is_a_decode_error() {
        // The current time is 20261217143506 KST.
        assert_decode_error(parse_issue_response(&body(TOKEN, "20261217143505"), now()));
        assert_decode_error(parse_issue_response(&body(TOKEN, "20261217143506"), now()));
        assert!(parse_issue_response(&body(TOKEN, "20261217143507"), now()).is_ok());
    }

    #[test]
    fn kiwoom_auth_13_body_that_is_not_the_expected_json_is_a_decode_error() {
        let wrong_type = format!(r#"{{"token":["{TOKEN}"],"expires_dt":"20261218143511"}}"#);
        let truncated = format!(r#"{{"token":"{TOKEN}","expires_"#);

        assert_decode_error(parse_issue_response(b"", now()));
        assert_decode_error(parse_issue_response(b"<html>502</html>", now()));
        assert_decode_error(parse_issue_response(b"[]", now()));
        assert_decode_error(parse_issue_response(wrong_type.as_bytes(), now()));
        assert_decode_error(parse_issue_response(truncated.as_bytes(), now()));
    }

    #[test]
    fn kiwoom_auth_13_a_token_that_cannot_be_a_header_is_a_decode_error() {
        assert_decode_error(parse_issue_response(
            &body("bad token", "20261218143511"),
            now(),
        ));
        assert_decode_error(parse_issue_response(
            &body("bad\\u0001token", "20261218143511"),
            now(),
        ));
    }

    #[test]
    fn kiwoom_auth_54_an_expiry_too_far_ahead_is_cut_to_25_hours() {
        let measured = parse_issue_response(&body(TOKEN, "20261218143511"), now()).unwrap();
        let far = parse_issue_response(&body(TOKEN, "20361218143511"), now()).unwrap();

        assert_eq!(
            measured.expires_at(),
            at(1_797_572_111),
            "the measured 24 hours stay as they are"
        );
        assert_eq!(far.expires_at(), at(1_797_485_706 + 25 * 3600));
    }
}
