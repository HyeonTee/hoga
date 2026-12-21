//! Parses token issuance responses (KIS-AUTH-11 to KIS-AUTH-13, KIS-AUTH-54).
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

/// The furthest expiry that is trusted for a token. Korea Investment & Securities (KIS) tokens
/// are valid for 24 hours; one more hour allows for clock differences (KIS-AUTH-54,
/// KIS-AUTH-55).
pub(crate) const MAX_TOKEN_LIFETIME: Duration = Duration::from_secs(25 * 60 * 60);

/// The fields read from an issuance response. `expires_in` is not read because it is not the
/// remaining lifetime (KIS-AUTH-11).
#[derive(Deserialize)]
struct IssueResponse {
    access_token: Option<String>,
    access_token_token_expired: Option<String>,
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

    let token = Secret::new(response.access_token.unwrap_or_default());
    if token.expose().is_empty() {
        return Err(decode_error("token issuance response has no access_token"));
    }
    let Some(expires_at) = response
        .access_token_token_expired
        .as_deref()
        .and_then(parse_kst)
    else {
        return Err(decode_error(
            "token issuance response: cannot parse access_token_token_expired",
        ));
    };
    if expires_at <= now {
        return Err(decode_error(
            "token issuance response: the expiry is earlier than the current time",
        ));
    }
    // An absurdly distant expiry is not trusted and is cut short (KIS-AUTH-54). This prevents
    // using an invalidated token until that time without ever refreshing it.
    let expires_at = expires_at.min(latest_expiry(now));
    StoredToken::from_secret(token, expires_at).map_err(|_| {
        decode_error("token issuance response: access_token cannot be used in an HTTP header")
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

/// Converts Korean time (KST) in the form `YYYY-MM-DD HH:MM:SS` to a timestamp (KIS-AUTH-12).
///
/// Returns `None` if the form is not exact or the date is not on the calendar. Digit counts
/// and separators are checked here; calendar arithmetic and time zone conversion are left to
/// jiff (ADR-0015).
fn parse_kst(text: &str) -> Option<Timestamp> {
    let (date, time) = text.split_once(' ')?;
    let [year, month, day] = fields(date, '-', [4, 2, 2])?;
    let [hour, minute, second] = fields(time, ':', [2, 2, 2])?;

    let local = DateTime::new(
        year,
        i8::try_from(month).ok()?,
        i8::try_from(day).ok()?,
        i8::try_from(hour).ok()?,
        i8::try_from(minute).ok()?,
        i8::try_from(second).ok()?,
        0,
    )
    .ok()?;
    tz::offset(KST_OFFSET_HOURS).to_timestamp(local).ok()
}

/// Reads three numbers split by a separator. Each number must have the given number of digits.
fn fields(text: &str, separator: char, widths: [usize; 3]) -> Option<[i16; 3]> {
    let mut parts = text.split(separator);
    let mut values = [0_i16; 3];
    for (value, width) in values.iter_mut().zip(widths) {
        let part = parts.next()?;
        if part.len() != width || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *value = part.parse().ok()?;
    }
    parts.next().is_none().then_some(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzUxMiJ9.token-body.signature";

    fn at(unix_seconds: i64) -> Timestamp {
        Timestamp::from_second(unix_seconds).unwrap()
    }

    /// 2026-12-17 14:35:06 KST, the measured time of issuance.
    fn now() -> Timestamp {
        at(1_797_485_706)
    }

    fn body(token: &str, expired: &str) -> Vec<u8> {
        format!(
            r#"{{"access_token":"{token}","access_token_token_expired":"{expired}","token_type":"Bearer","expires_in":86400}}"#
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
    fn kis_auth_11_reads_the_token_and_its_expiry_from_the_measured_response() {
        let token = parse_issue_response(&body(TOKEN, "2026-12-18 14:35:11"), now()).unwrap();

        assert_eq!(token.expose_token(), TOKEN);
        assert_eq!(token.expires_at(), at(1_797_572_111));
    }

    #[test]
    fn kis_auth_11_ignores_expires_in() {
        // When an existing token is returned again, 86400 comes back whatever lifetime remains.
        let one_hour_left = br#"{"access_token":"t","access_token_token_expired":"2026-12-17 15:35:06","expires_in":86400}"#;
        let without_it =
            br#"{"access_token":"t","access_token_token_expired":"2026-12-17 15:35:06"}"#;

        let with = parse_issue_response(one_hour_left, now()).unwrap();
        let without = parse_issue_response(without_it, now()).unwrap();

        assert_eq!(with.expires_at(), at(1_797_485_706 + 3600));
        assert_eq!(without.expires_at(), with.expires_at());
    }

    #[test]
    fn kis_auth_11_ignores_fields_it_does_not_know() {
        let extra = br#"{"access_token":"t","access_token_token_expired":"2026-12-18 14:35:11","new_field":{"nested":true}}"#;

        assert!(parse_issue_response(extra, now()).is_ok());
    }

    #[test]
    fn kis_auth_12_reads_the_expiry_as_korea_standard_time() {
        let cases = [
            ("1970-01-01 09:00:00", 0_i64),
            ("1970-01-01 09:00:01", 1),
            ("2000-03-01 09:00:00", 951_868_800),
            ("2024-02-29 09:00:00", 1_709_164_800),
            ("2024-12-31 23:59:59", 1_735_657_199),
            ("2025-01-01 00:00:00", 1_735_657_200),
            ("2026-12-18 14:35:11", 1_797_572_111),
        ];

        for (text, unix_seconds) in cases {
            assert_eq!(parse_kst(text), Some(at(unix_seconds)), "{text}");
        }
    }

    #[test]
    fn kis_auth_12_rejects_anything_but_the_exact_format() {
        for text in [
            "",
            "2026-12-18",
            "14:35:11",
            "2026-12-18T14:35:11",
            "2026-12-18 14:35:11 ",
            " 2026-12-18 14:35:11",
            "2026-12-18  14:35:11",
            "2026-12-18 14:35:11.000",
            "2026-12-18 14:35:11+09:00",
            "2026-12-18 14:35",
            "2026-12-18 14:35:11:00",
            "2026-12-18-01 14:35:11",
            "26-12-18 14:35:11",
            "2026-1-18 14:35:11",
            "2026-12-18 4:35:11",
            "2026/12/18 14:35:11",
            "2026-12-18 14-35-11",
            "+026-12-18 14:35:11",
            "2026-12-18 14:35:-1",
            "２０２６-12-18 14:35:11",
            "20261218143511",
        ] {
            assert_eq!(parse_kst(text), None, "{text:?}");
        }
    }

    #[test]
    fn kis_auth_12_rejects_dates_and_times_that_do_not_exist() {
        for text in [
            "2026-00-18 14:35:11",
            "2026-13-18 14:35:11",
            "2026-12-00 14:35:11",
            "2026-12-32 14:35:11",
            "2026-11-31 14:35:11",
            "2026-02-29 14:35:11",
            "2100-02-29 14:35:11",
            "2026-12-18 24:00:00",
            "2026-12-18 14:60:11",
            "2026-12-18 14:35:60",
        ] {
            assert_eq!(parse_kst(text), None, "{text}");
        }
        assert!(parse_kst("2000-02-29 14:35:11").is_some());
    }

    #[test]
    fn kis_auth_12_reads_times_before_the_unix_epoch_as_they_are() {
        // Such an expiry is earlier than the current time, so KIS-AUTH-13 filters it out.
        assert_eq!(parse_kst("1970-01-01 08:59:59"), Some(at(-1)));
        assert_eq!(parse_kst("1969-12-31 09:00:00"), Some(at(-86_400)));
    }

    #[test]
    fn kis_auth_13_missing_or_empty_token_is_a_decode_error() {
        assert_decode_error(parse_issue_response(
            br#"{"access_token_token_expired":"2026-12-18 14:35:11"}"#,
            now(),
        ));
        assert_decode_error(parse_issue_response(
            br#"{"access_token":null,"access_token_token_expired":"2026-12-18 14:35:11"}"#,
            now(),
        ));
        assert_decode_error(parse_issue_response(
            &body("", "2026-12-18 14:35:11"),
            now(),
        ));
    }

    #[test]
    fn kis_auth_13_missing_or_unreadable_expiry_is_a_decode_error() {
        let missing = format!(r#"{{"access_token":"{TOKEN}","expires_in":86400}}"#);

        assert_decode_error(parse_issue_response(missing.as_bytes(), now()));
        assert_decode_error(parse_issue_response(&body(TOKEN, ""), now()));
        assert_decode_error(parse_issue_response(&body(TOKEN, "tomorrow"), now()));
        assert_decode_error(parse_issue_response(
            &body(TOKEN, "2026-02-30 00:00:00"),
            now(),
        ));
    }

    #[test]
    fn kis_auth_13_expiry_that_is_not_in_the_future_is_a_decode_error() {
        // The current time is 2026-12-17 14:35:06 KST.
        assert_decode_error(parse_issue_response(
            &body(TOKEN, "2026-12-17 14:35:05"),
            now(),
        ));
        assert_decode_error(parse_issue_response(
            &body(TOKEN, "2026-12-17 14:35:06"),
            now(),
        ));
        assert!(parse_issue_response(&body(TOKEN, "2026-12-17 14:35:07"), now()).is_ok());
    }

    #[test]
    fn kis_auth_13_body_that_is_not_the_expected_json_is_a_decode_error() {
        let wrong_type = format!(
            r#"{{"access_token":["{TOKEN}"],"access_token_token_expired":"2026-12-18 14:35:11"}}"#
        );
        let truncated = format!(r#"{{"access_token":"{TOKEN}","access_token_tok"#);

        assert_decode_error(parse_issue_response(b"", now()));
        assert_decode_error(parse_issue_response(b"<html>502</html>", now()));
        assert_decode_error(parse_issue_response(b"[]", now()));
        assert_decode_error(parse_issue_response(wrong_type.as_bytes(), now()));
        assert_decode_error(parse_issue_response(truncated.as_bytes(), now()));
    }

    #[test]
    fn kis_auth_13_a_token_that_cannot_be_a_header_is_a_decode_error() {
        assert_decode_error(parse_issue_response(
            &body("bad token", "2026-12-18 14:35:11"),
            now(),
        ));
        assert_decode_error(parse_issue_response(
            &body("bad\\u0001token", "2026-12-18 14:35:11"),
            now(),
        ));
    }

    #[test]
    fn kis_auth_54_an_expiry_too_far_ahead_is_cut_to_25_hours() {
        let measured = parse_issue_response(&body(TOKEN, "2026-12-18 14:35:11"), now()).unwrap();
        let far = parse_issue_response(&body(TOKEN, "2036-12-18 14:35:11"), now()).unwrap();

        assert_eq!(
            measured.expires_at(),
            at(1_797_572_111),
            "the measured 24 hours stay as they are"
        );
        assert_eq!(far.expires_at(), at(1_797_485_706 + 25 * 3600));
    }
}
