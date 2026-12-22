//! Judges responses and classifies errors (KIWOOM-HTTP-30 to KIWOOM-HTTP-34).
//!
//! This module only interprets the status code and body it is given.

use std::fmt;

use hoga_core::broker::ErrorExt;
use hoga_core::{BrokerError, Error, ErrorKind};
use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::wire::Text;

/// The result of judging one response.
#[derive(Debug)]
pub(crate) enum Judgement {
    /// Success (KIWOOM-HTTP-30).
    Success,
    /// The broker answered with an error (KIWOOM-HTTP-31). The request was not processed.
    Rejected(Error),
    /// Whether it is a success or an error cannot be judged (KIWOOM-HTTP-34).
    Unjudged(Error),
}

/// The fields used for judging. Parsing does not fail when a type is not the expected one.
#[derive(Deserialize)]
struct Envelope<'a> {
    return_code: Option<ReturnCode>,
    #[serde(borrow)]
    return_msg: Option<Text<'a>>,
}

/// `return_code`: a JSON number, or a string of digits. Anything else is not a code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReturnCode {
    Code(u64),
    NotACode,
}

impl<'de> Deserialize<'de> for ReturnCode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ReturnCodeVisitor)
    }
}

struct ReturnCodeVisitor;

impl<'de> Visitor<'de> for ReturnCodeVisitor {
    type Value = ReturnCode;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_u64<E>(self, value: u64) -> Result<ReturnCode, E> {
        Ok(ReturnCode::Code(value))
    }

    fn visit_str<E>(self, value: &str) -> Result<ReturnCode, E> {
        let digits = !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
        Ok(match value.parse() {
            Ok(code) if digits => ReturnCode::Code(code),
            Ok(_) | Err(_) => ReturnCode::NotACode,
        })
    }

    fn visit_bool<E>(self, _: bool) -> Result<ReturnCode, E> {
        Ok(ReturnCode::NotACode)
    }

    fn visit_i64<E>(self, _: i64) -> Result<ReturnCode, E> {
        Ok(ReturnCode::NotACode)
    }

    fn visit_f64<E>(self, _: f64) -> Result<ReturnCode, E> {
        Ok(ReturnCode::NotACode)
    }

    fn visit_unit<E>(self) -> Result<ReturnCode, E> {
        Ok(ReturnCode::NotACode)
    }

    fn visit_none<E>(self) -> Result<ReturnCode, E> {
        Ok(ReturnCode::NotACode)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<ReturnCode, D::Error> {
        ReturnCode::deserialize(deserializer)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<ReturnCode, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(ReturnCode::NotACode)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<ReturnCode, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(ReturnCode::NotACode)
    }
}

/// Judges one response. Queries, mutations and token issuance all use this table.
pub(crate) fn judge(http_status: u16, body: &[u8]) -> Judgement {
    let Some(envelope) = parse_object(body) else {
        return unjudged(http_status);
    };
    match envelope.return_code {
        Some(ReturnCode::Code(0)) => {
            // A success-shaped body is still not a success unless the HTTP status is 200.
            if http_status == 200 {
                Judgement::Success
            } else {
                unjudged(http_status)
            }
        }
        Some(ReturnCode::Code(category)) => {
            rejected(http_status, category, as_str(&envelope.return_msg))
        }
        Some(ReturnCode::NotACode) | None => unjudged(http_status),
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

/// The detailed code Kiwoom Securities embeds in the message, as in
/// `인증에 실패했습니다[8005:Token이 유효하지 않습니다]`: the digits between the last `[` that
/// is followed by digits and a `:`.
fn embedded_code(message: &str) -> Option<&str> {
    message.rmatch_indices('[').find_map(|(at, _)| {
        let rest = message.get(at.saturating_add(1)..)?;
        let (code, _) = rest.split_once(':')?;
        let is_code = (3..=5).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_digit());
        is_code.then_some(code)
    })
}

fn rejected(http_status: u16, category: u64, message: Option<&str>) -> Judgement {
    let message = message.unwrap_or_default();
    let category = category.to_string();
    let (code, kind) = match embedded_code(message) {
        Some(code) => (code, classify(code)),
        // Without a detailed code only the HTTP status says anything about the cause.
        None if http_status == 429 => (category.as_str(), ErrorKind::RateLimited),
        None => (category.as_str(), ErrorKind::Other),
    };
    Judgement::Rejected(
        Error::new(kind, "the broker rejected the request").with_broker(BrokerError::new(
            "kiwoom",
            code,
            message,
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

/// Whether the broker rejected the token sent with the request (KIWOOM-AUTH-50).
///
/// `8005` is an invalid token and `8103` is a failed token or device authentication.
pub(crate) fn is_token_rejected(error: &Error) -> bool {
    error
        .broker()
        .is_some_and(|broker| matches!(broker.code(), "8005" | "8103"))
}

/// Classifies the broker error codes common to all requests (KIWOOM-HTTP-33). A code not in
/// the table is `Other`.
fn classify(code: &str) -> ErrorKind {
    match code {
        "1700" | "1701" | "1702" => ErrorKind::RateLimited,
        "8001" | "8002" | "8003" | "8005" | "8006" | "8009" | "8010" | "8015" | "8030" | "8031"
        | "8040" | "8050" | "8103" => ErrorKind::Auth,
        "8104" | "8200" => ErrorKind::Unsupported,
        "1501" | "1504" | "1505" | "1511" | "1512" | "1513" | "1514" | "1515" | "1516" | "1517"
        | "1901" | "1902" | "1903" | "8011" | "8012" | "8016" | "8020" => ErrorKind::InvalidRequest,
        _ => ErrorKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INVALID_TOKEN: &str =
        r#"{"return_msg":"인증에 실패했습니다[8005:Token이 유효하지 않습니다]","return_code":3}"#;
    const LIMITED: &str = r#"{"return_msg":"허용된 요청 개수를 초과하였습니다[1700:허용된 API 요청 개수를 초과하였습니다. 유량=1, API ID=ka10001]","return_code":5}"#;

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
    fn kiwoom_http_30_success_needs_http_200_an_object_and_return_code_zero() {
        for body in [
            r#"{"acctNo":"0000000011","return_code":0,"return_msg":"정상적으로 처리되었습니다"}"#,
            r#"  {"oso":[],"return_code":0}"#,
            r#"{"return_code":"0","return_msg":null}"#,
            r#"{"return_code":"0000","return_msg":7}"#,
        ] {
            assert!(
                matches!(judge(200, body.as_bytes()), Judgement::Success),
                "{body}"
            );
        }
    }

    #[test]
    fn kiwoom_http_38_broker_errors_say_they_come_from_kiwoom() {
        let error = rejected_error(200, INVALID_TOKEN);

        assert_eq!(error.broker().unwrap().broker(), "kiwoom");
    }

    #[test]
    fn kiwoom_http_31_a_non_zero_return_code_is_a_broker_error_whatever_the_status() {
        let limited = rejected_error(429, LIMITED);
        let invalid_token = rejected_error(200, INVALID_TOKEN);

        assert_eq!(limited.kind(), ErrorKind::RateLimited);
        let broker = limited.broker().unwrap();
        assert_eq!(broker.code(), "1700");
        assert_eq!(limited.http_status(), Some(429));
        assert!(
            broker
                .message()
                .starts_with("허용된 요청 개수를 초과하였습니다[1700:")
        );
        assert_eq!(broker.http_status(), Some(429));

        assert_eq!(invalid_token.kind(), ErrorKind::Auth);
        assert_eq!(invalid_token.broker().unwrap().code(), "8005");
        assert_eq!(invalid_token.broker().unwrap().http_status(), Some(200));
    }

    #[test]
    fn kiwoom_http_31_a_numeric_string_return_code_is_read_like_a_number() {
        let error = rejected_error(
            200,
            r#"{"return_code":"3","return_msg":"인증에 실패했습니다[8005:Token이 유효하지 않습니다]"}"#,
        );

        assert_eq!(error.broker().unwrap().code(), "8005");
    }

    #[test]
    fn kiwoom_http_32_without_an_embedded_code_the_return_code_is_the_code() {
        let plain = rejected_error(
            200,
            r#"{"return_code":20,"return_msg":"주문이 거부되었습니다"}"#,
        );
        let bare = rejected_error(500, r#"{"return_code":1}"#);
        let limited = rejected_error(429, r#"{"return_code":5,"return_msg":"잠시 후"}"#);

        assert_eq!(plain.kind(), ErrorKind::Other);
        assert_eq!(plain.broker().unwrap().code(), "20");
        assert_eq!(plain.broker().unwrap().message(), "주문이 거부되었습니다");
        assert_eq!(bare.kind(), ErrorKind::Other);
        assert_eq!(bare.broker().unwrap().code(), "1");
        assert_eq!(bare.broker().unwrap().message(), "");
        assert_eq!(limited.kind(), ErrorKind::RateLimited);
        assert_eq!(limited.broker().unwrap().code(), "5");
    }

    #[test]
    fn kiwoom_http_32_only_bracketed_digits_before_a_colon_are_an_embedded_code() {
        assert_eq!(
            embedded_code("실패[8005:Token이 유효하지 않습니다]"),
            Some("8005")
        );
        assert_eq!(
            embedded_code("잘못된 요청입니다[1504:지원하는 API ID가 아닙니다. API ID=zz, URI=/a]"),
            Some("1504")
        );
        // The last bracket that holds a code wins.
        assert_eq!(
            embedded_code("[삼성전자] 실패[1902:종목 정보가 없습니다]"),
            Some("1902")
        );
        assert_eq!(embedded_code("[1700:a] then [text]"), Some("1700"));
        for message in [
            "",
            "정상적으로 처리되었습니다",
            "[삼성전자] 주문 거부",
            "[12:too short]",
            "[123456:too long]",
            "[80a5:not digits]",
            "[8005 no colon]",
            "8005:no bracket",
            "[",
        ] {
            assert_eq!(embedded_code(message), None, "{message}");
        }
    }

    #[test]
    fn kiwoom_http_33_codes_are_classified_as_the_spec_table_says() {
        let cases = [
            ("1700", ErrorKind::RateLimited),
            ("1701", ErrorKind::RateLimited),
            ("1702", ErrorKind::RateLimited),
            ("8001", ErrorKind::Auth),
            ("8002", ErrorKind::Auth),
            ("8003", ErrorKind::Auth),
            ("8005", ErrorKind::Auth),
            ("8006", ErrorKind::Auth),
            ("8009", ErrorKind::Auth),
            ("8010", ErrorKind::Auth),
            ("8015", ErrorKind::Auth),
            ("8030", ErrorKind::Auth),
            ("8031", ErrorKind::Auth),
            ("8040", ErrorKind::Auth),
            ("8050", ErrorKind::Auth),
            ("8103", ErrorKind::Auth),
            ("8104", ErrorKind::Unsupported),
            ("8200", ErrorKind::Unsupported),
            ("1501", ErrorKind::InvalidRequest),
            ("1504", ErrorKind::InvalidRequest),
            ("1505", ErrorKind::InvalidRequest),
            ("1511", ErrorKind::InvalidRequest),
            ("1512", ErrorKind::InvalidRequest),
            ("1513", ErrorKind::InvalidRequest),
            ("1514", ErrorKind::InvalidRequest),
            ("1515", ErrorKind::InvalidRequest),
            ("1516", ErrorKind::InvalidRequest),
            ("1517", ErrorKind::InvalidRequest),
            ("1901", ErrorKind::InvalidRequest),
            ("1902", ErrorKind::InvalidRequest),
            ("1903", ErrorKind::InvalidRequest),
            ("8011", ErrorKind::InvalidRequest),
            ("8012", ErrorKind::InvalidRequest),
            ("8016", ErrorKind::InvalidRequest),
            ("8020", ErrorKind::InvalidRequest),
            ("1687", ErrorKind::Other),
            ("1999", ErrorKind::Other),
            ("9999", ErrorKind::Other),
        ];
        for (code, kind) in cases {
            let body = format!(r#"{{"return_code":1,"return_msg":"실패[{code}:사유]"}}"#);
            assert_eq!(rejected_error(200, &body).kind(), kind, "{code}");
        }
    }

    #[test]
    fn kiwoom_http_34_everything_else_is_classified_by_http_status() {
        let cases = [
            (200, "not json", ErrorKind::Decode),
            (200, r#"{"stk_cd":"005930"}"#, ErrorKind::Decode),
            (200, r"[]", ErrorKind::Decode),
            (200, "", ErrorKind::Decode),
            (401, "", ErrorKind::Auth),
            (403, "<html>forbidden</html>", ErrorKind::Auth),
            (429, "", ErrorKind::RateLimited),
            (500, "", ErrorKind::Transport),
            (502, "<html>bad gateway</html>", ErrorKind::Transport),
            (302, "", ErrorKind::Other),
            (404, r#"{"message":"not found"}"#, ErrorKind::Other),
        ];
        for (status, body, kind) in cases {
            let error = unjudged_error(status, body);
            assert_eq!(error.kind(), kind, "{status} {body}");
            assert_eq!(error.http_status(), Some(status));
            assert!(error.broker().is_none());
        }
    }

    #[test]
    fn kiwoom_http_34_a_return_code_that_is_not_a_code_is_not_judged() {
        for body in [
            r#"{"return_code":null}"#,
            r#"{"return_code":"abc","return_msg":"x"}"#,
            r#"{"return_code":"","return_msg":"x"}"#,
            r#"{"return_code":"+1"}"#,
            r#"{"return_code":-1}"#,
            r#"{"return_code":1.5}"#,
            r#"{"return_code":true}"#,
            r#"{"return_code":[0]}"#,
            r#"{"return_code":{"a":0}}"#,
        ] {
            assert_eq!(
                unjudged_error(200, body).kind(),
                ErrorKind::Decode,
                "{body}"
            );
        }
    }

    #[test]
    fn kiwoom_http_34_a_success_shaped_body_with_another_status_is_not_a_success() {
        let error = unjudged_error(500, r#"{"return_code":0}"#);

        assert_eq!(error.kind(), ErrorKind::Transport);
    }

    #[test]
    fn kiwoom_auth_50_only_the_token_codes_count_as_a_rejected_token() {
        assert!(is_token_rejected(&rejected_error(200, INVALID_TOKEN)));
        assert!(is_token_rejected(&rejected_error(
            200,
            r#"{"return_code":3,"return_msg":"실패[8103:토큰 인증 또는 단말기인증에 실패했습니다. 실패사유=x]"}"#
        )));
        assert!(!is_token_rejected(&rejected_error(429, LIMITED)));
        assert!(!is_token_rejected(&rejected_error(
            200,
            r#"{"return_code":3,"return_msg":"실패[8001:App Key와 Secret Key 검증에 실패했습니다]"}"#
        )));
        assert!(!is_token_rejected(&unjudged_error(401, "")));
    }
}
