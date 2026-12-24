//! Judges responses and classifies errors (KIS-HTTP-30 to KIS-HTTP-34).
//!
//! This module only interprets the status code and body it is given.

use hoga_core::broker::ErrorExt;
use hoga_core::{BrokerError, Error, ErrorKind};
use serde::Deserialize;

use crate::wire::Text;

/// The result of judging one response.
#[derive(Debug)]
pub(crate) enum Judgement {
    /// Success (KIS-HTTP-30).
    Success,
    /// The broker answered with an error (KIS-HTTP-31, 32). The request was not processed.
    Rejected(Error),
    /// Whether it is a success or an error cannot be judged (KIS-HTTP-34).
    Unjudged(Error),
}

/// The fields used for judging. Parsing does not fail when a type is not the expected one.
/// Strings are borrowed from the body.
#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(borrow)]
    rt_cd: Option<Text<'a>>,
    #[serde(borrow)]
    msg_cd: Option<Text<'a>>,
    #[serde(borrow)]
    msg1: Option<Text<'a>>,
    #[serde(borrow)]
    error_code: Option<Text<'a>>,
    #[serde(borrow)]
    error_description: Option<Text<'a>>,
}

/// Judges one response. Queries, mutations and token issuance all use this table.
pub(crate) fn judge(http_status: u16, body: &[u8]) -> Judgement {
    let Some(envelope) = parse_object(body) else {
        return unjudged(http_status);
    };

    match (as_str(&envelope.rt_cd), as_str(&envelope.error_code)) {
        (Some("0"), _) => {
            // A success-shaped body is still not a success unless the HTTP status is 200.
            if http_status == 200 {
                Judgement::Success
            } else {
                unjudged(http_status)
            }
        }
        (Some(_), _) => rejected(http_status, &envelope.msg_cd, &envelope.msg1),
        (None, Some(_)) if envelope.rt_cd.is_none() => rejected(
            http_status,
            &envelope.error_code,
            &envelope.error_description,
        ),
        (None, _) => unjudged(http_status),
    }
}

fn as_str<'b>(value: &'b Option<Text<'_>>) -> Option<&'b str> {
    value.as_ref().and_then(Text::as_str)
}

/// Returns the fields used for judging only when the body is a JSON object.
fn parse_object(body: &[u8]) -> Option<Envelope<'_>> {
    // An array can also deserialize into a struct, so first check that the body starts as an
    // object.
    let first = body.iter().find(|byte| !byte.is_ascii_whitespace())?;
    if *first != b'{' {
        return None;
    }
    serde_json::from_slice(body).ok()
}

fn rejected(http_status: u16, code: &Option<Text<'_>>, message: &Option<Text<'_>>) -> Judgement {
    let code = as_str(code).unwrap_or_default();
    let kind = classify(code);
    Judgement::Rejected(
        Error::new(kind, "the broker rejected the request").with_broker(BrokerError::new(
            "kis",
            code,
            as_str(message).unwrap_or_default(),
            Some(http_status),
        )),
    )
}

fn unjudged(http_status: u16) -> Judgement {
    let kind = match http_status {
        200 => ErrorKind::Decode,
        401 | 403 => ErrorKind::Auth,
        429 => ErrorKind::RateLimited,
        500..=599 => ErrorKind::Transport,
        _ => ErrorKind::Other,
    };
    Judgement::Unjudged(
        Error::new(
            kind,
            format!("cannot judge the broker response (HTTP {http_status})"),
        )
        .with_http_status(http_status),
    )
}

/// Whether the broker rejected the token sent with the request (KIS-AUTH-50).
///
/// `EGW00121` is an invalid token and `EGW00123` is an expired token.
pub(crate) fn is_token_rejected(error: &Error) -> bool {
    error
        .broker()
        .is_some_and(|broker| matches!(broker.code(), "EGW00121" | "EGW00123"))
}

/// Classifies the broker error codes common to all requests (KIS-HTTP-33). A code not in the
/// table is `Other`.
fn classify(code: &str) -> ErrorKind {
    match code {
        "EGW00201" | "EGW00133" => ErrorKind::RateLimited,
        "EGW00121" | "EGW00123" | "EGW00102" | "EGW00103" | "EGW00104" | "EGW00105"
        | "EGW00304" | "EGW00205" => ErrorKind::Auth,
        "EGW02006" => ErrorKind::Unsupported,
        "EGW00101" | "OPSQ2000" | "OPSQ2001" => ErrorKind::InvalidRequest,
        _ => ErrorKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rejected_error(http_status: u16, body: &str) -> Error {
        match judge(http_status, body.as_bytes()) {
            Judgement::Rejected(error) => error,
            other => panic!("expected a rejection: {other:?}"),
        }
    }

    fn unjudged_error(http_status: u16, body: &str) -> Error {
        match judge(http_status, body.as_bytes()) {
            Judgement::Unjudged(error) => error,
            other => panic!("expected an unjudged response: {other:?}"),
        }
    }

    #[test]
    fn kis_http_30_success_needs_http_200_an_object_and_rt_cd_zero() {
        for body in [
            r#"{"rt_cd":"0","msg_cd":"MCA00000","msg1":"정상처리 되었습니다.","output":{}}"#,
            r#"  {"output":{"a":"1"},"rt_cd":"0"}"#,
            r#"{"rt_cd":"0","msg_cd":0,"msg1":null}"#,
        ] {
            assert!(
                matches!(judge(200, body.as_bytes()), Judgement::Success),
                "{body}"
            );
        }
    }

    #[test]
    fn kis_http_38_broker_errors_say_they_come_from_kis() {
        let api = rejected_error(500, r#"{"rt_cd":"1","msg_cd":"EGW00201","msg1":"초과"}"#);
        let issue = rejected_error(
            403,
            r#"{"error_code":"EGW00133","error_description":"잠시 후 다시 시도하세요"}"#,
        );

        assert_eq!(api.broker().unwrap().broker(), "kis");
        assert_eq!(issue.broker().unwrap().broker(), "kis");
    }

    #[test]
    fn kis_http_31_rt_cd_other_than_zero_is_a_broker_error_whatever_the_status() {
        let limited = rejected_error(
            500,
            r#"{"rt_cd":"1","msg_cd":"EGW00201","msg1":"초당 거래건수를 초과하였습니다."}"#,
        );
        let missing_param = rejected_error(
            200,
            r#"{"rt_cd":"2","msg_cd":"OPSQ2001","msg1":"ERROR : INPUT INVALID_CHECK_ACNO"}"#,
        );

        assert_eq!(limited.kind(), ErrorKind::RateLimited);
        let broker = limited.broker().unwrap();
        assert_eq!(broker.code(), "EGW00201");
        assert_eq!(broker.broker(), "kis");
        assert_eq!(limited.http_status(), Some(500));
        assert_eq!(broker.message(), "초당 거래건수를 초과하였습니다.");
        assert_eq!(broker.http_status(), Some(500));

        assert_eq!(missing_param.kind(), ErrorKind::InvalidRequest);
        assert_eq!(missing_param.broker().unwrap().http_status(), Some(200));
    }

    #[test]
    fn kis_http_31_broker_error_without_a_code_is_other() {
        let error = rejected_error(500, r#"{"rt_cd":"1"}"#);

        assert_eq!(error.kind(), ErrorKind::Other);
        assert_eq!(error.broker().unwrap().code(), "");
        assert_eq!(error.broker().unwrap().message(), "");
    }

    #[test]
    fn kis_http_32_error_code_without_rt_cd_is_a_broker_error() {
        let error = rejected_error(
            403,
            r#"{"error_description":"유효하지 않은 AppKey입니다.","error_code":"EGW00103"}"#,
        );

        assert_eq!(error.kind(), ErrorKind::Auth);
        let broker = error.broker().unwrap();
        assert_eq!(broker.code(), "EGW00103");
        assert_eq!(broker.message(), "유효하지 않은 AppKey입니다.");
        assert_eq!(broker.http_status(), Some(403));
    }

    #[test]
    fn kis_http_33_codes_are_classified_as_the_spec_table_says() {
        let cases = [
            ("EGW00201", ErrorKind::RateLimited),
            ("EGW00133", ErrorKind::RateLimited),
            ("EGW00121", ErrorKind::Auth),
            ("EGW00123", ErrorKind::Auth),
            ("OPSQ2000", ErrorKind::InvalidRequest),
            ("EGW00102", ErrorKind::Auth),
            ("EGW00103", ErrorKind::Auth),
            ("EGW00104", ErrorKind::Auth),
            ("EGW00105", ErrorKind::Auth),
            ("EGW00304", ErrorKind::Auth),
            ("EGW00205", ErrorKind::Auth),
            ("EGW02006", ErrorKind::Unsupported),
            ("EGW00101", ErrorKind::InvalidRequest),
            ("OPSQ2001", ErrorKind::InvalidRequest),
            ("EGW00203", ErrorKind::Other),
            ("EGW99999", ErrorKind::Other),
            ("", ErrorKind::Other),
        ];

        for (code, kind) in cases {
            let body = format!(r#"{{"rt_cd":"1","msg_cd":"{code}","msg1":"x"}}"#);
            assert_eq!(rejected_error(500, &body).kind(), kind, "{code}");
        }
    }

    #[test]
    fn kis_http_34_unjudged_responses_are_classified_by_http_status() {
        let cases = [
            (200, ErrorKind::Decode),
            (401, ErrorKind::Auth),
            (403, ErrorKind::Auth),
            (429, ErrorKind::RateLimited),
            (500, ErrorKind::Transport),
            (502, ErrorKind::Transport),
            (599, ErrorKind::Transport),
            (302, ErrorKind::Other),
            (404, ErrorKind::Other),
            (400, ErrorKind::Other),
        ];

        for (status, kind) in cases {
            let error = unjudged_error(status, "");
            assert_eq!(error.kind(), kind, "{status}");
            assert!(error.broker().is_none());
            assert_eq!(error.http_status(), Some(status));
            assert!(error.to_string().contains(&status.to_string()));
        }
    }

    #[test]
    fn kis_http_34_bodies_that_are_not_a_judgeable_object_are_unjudged() {
        for body in [
            "",
            "   ",
            "<html>502 Bad Gateway</html>",
            "[]",
            r#"["0"]"#,
            r#"[{"rt_cd":"0"}]"#,
            r#""0""#,
            "{}",
            r#"{"output":{}}"#,
            r#"{"rt_cd":0}"#,
            r#"{"rt_cd":null}"#,
            r#"{"rt_cd":["0"]}"#,
            r#"{"rt_cd":"0""#,
            r#"{"error_code":7}"#,
            r#"{"msg_cd":"EGW00201","msg1":"no rt_cd"}"#,
        ] {
            assert_eq!(
                unjudged_error(200, body).kind(),
                ErrorKind::Decode,
                "{body}"
            );
        }
        assert_eq!(
            unjudged_error(200, "\u{feff}{\"rt_cd\":\"0\"}").kind(),
            ErrorKind::Decode
        );
        assert!(matches!(
            judge(200, &[0xff, 0xfe, b'{', b'}']),
            Judgement::Unjudged(_)
        ));
    }

    #[test]
    fn kis_http_34_success_shaped_body_with_another_status_is_not_success() {
        for status in [201, 204, 302, 500] {
            assert!(
                matches!(judge(status, br#"{"rt_cd":"0"}"#), Judgement::Unjudged(_)),
                "{status}"
            );
        }
    }

    #[test]
    fn errors_never_contain_the_body() {
        let secret_looking = r#"{"rt_cd":0,"output":{"account":"12345678-01"}}"#;

        let error = unjudged_error(200, secret_looking);

        assert!(!format!("{error} {error:?}").contains("12345678"));
    }

    #[test]
    fn kis_auth_50_only_the_token_codes_count_as_a_rejected_token() {
        for code in ["EGW00121", "EGW00123"] {
            let body = format!(r#"{{"rt_cd":"1","msg_cd":"{code}","msg1":"x"}}"#);
            assert!(is_token_rejected(&rejected_error(500, &body)), "{code}");
        }
        for code in ["EGW00205", "EGW00201", "EGW00105"] {
            let body = format!(r#"{{"rt_cd":"1","msg_cd":"{code}","msg1":"x"}}"#);
            assert!(!is_token_rejected(&rejected_error(500, &body)), "{code}");
        }
        assert!(!is_token_rejected(&unjudged_error(401, "")));
    }
}
