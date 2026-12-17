//! 토큰 발급 응답의 해석 (KIS-AUTH-11 ~ KIS-AUTH-13)과 발급 오류의 분류.
//!
//! 이 모듈은 받은 본문을 해석하기만 하고 요청을 보내지 않는다.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::error::{BrokerError, Error, ErrorKind, Result};
use crate::secret::Secret;
use crate::token::StoredToken;

/// 한국 표준시와 UTC의 차이(초). 한국은 일광 절약 시간을 쓰지 않는다.
const KST_OFFSET_SECONDS: i64 = 9 * 3600;

const SECONDS_PER_DAY: i64 = 86_400;

/// 발급 응답에서 읽는 항목. `expires_in`은 남은 시간이 아니므로 읽지 않는다 (KIS-AUTH-11).
#[derive(Deserialize)]
struct IssueResponse {
    access_token: Option<String>,
    access_token_token_expired: Option<String>,
}

#[derive(Deserialize)]
struct IssueErrorResponse {
    error_code: Option<String>,
    error_description: Option<String>,
}

/// HTTP 200으로 온 발급 응답에서 토큰과 만료 시각을 꺼낸다.
///
/// 오류에는 응답 본문을 담지 않는다. 본문에 토큰이 들어 있기 때문이다.
pub(crate) fn parse_issue_response(body: &[u8], now: SystemTime) -> Result<StoredToken> {
    let response: IssueResponse = serde_json::from_slice(body).map_err(|error| {
        decode_error(format!(
            "토큰 발급 응답이 예상한 JSON 형식이 아닙니다 ({}행 {}열)",
            error.line(),
            error.column()
        ))
    })?;

    let token = Secret::new(response.access_token.unwrap_or_default());
    if token.expose().is_empty() {
        return Err(decode_error("토큰 발급 응답에 access_token이 없습니다"));
    }
    let Some(expires_at) = response
        .access_token_token_expired
        .as_deref()
        .and_then(parse_kst)
    else {
        return Err(decode_error(
            "토큰 발급 응답의 access_token_token_expired를 해석할 수 없습니다",
        ));
    };
    if expires_at <= now {
        return Err(decode_error(
            "토큰 발급 응답의 만료 시각이 현재 시각보다 이릅니다",
        ));
    }
    Ok(StoredToken::from_secret(token, expires_at))
}

/// 발급 요청이 거부된 응답을 오류로 바꾼다. 증권사의 코드와 메시지는 그대로 보존한다.
pub(crate) fn classify_issue_error(http_status: u16, body: &[u8]) -> Error {
    let parsed = serde_json::from_slice::<IssueErrorResponse>(body).ok();
    let Some(IssueErrorResponse {
        error_code: Some(code),
        error_description,
    }) = parsed
    else {
        return decode_error(format!(
            "토큰 발급 오류 응답을 해석할 수 없습니다 (HTTP {http_status})"
        ));
    };

    let kind = match code.as_str() {
        "EGW00103" | "EGW00104" | "EGW00105" => ErrorKind::Auth,
        "EGW00101" => ErrorKind::InvalidRequest,
        "EGW00133" => ErrorKind::RateLimited,
        _ => ErrorKind::Other,
    };
    Error::new(kind, "토큰 발급이 거부되었습니다").with_broker(BrokerError::new(
        code,
        error_description.unwrap_or_default(),
        Some(http_status),
    ))
}

fn decode_error(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Decode, message)
}

/// `YYYY-MM-DD HH:MM:SS` 형식의 한국 표준시를 시각으로 바꾼다 (KIS-AUTH-12).
///
/// 형식이 정확히 맞지 않거나 달력에 없는 날짜면 `None`이다.
fn parse_kst(text: &str) -> Option<SystemTime> {
    let (date, time) = text.split_once(' ')?;
    let [year, month, day] = fields(date, '-', [4, 2, 2])?;
    let [hour, minute, second] = fields(time, ':', [2, 2, 2])?;

    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }

    let local =
        days_from_civil(year, month, day) * SECONDS_PER_DAY + hour * 3600 + minute * 60 + second;
    let unix_seconds = u64::try_from(local - KST_OFFSET_SECONDS).ok()?;
    UNIX_EPOCH.checked_add(Duration::from_secs(unix_seconds))
}

/// 구분자로 나뉜 숫자 세 개를 읽는다. 각 숫자는 정해진 자릿수여야 한다.
fn fields(text: &str, separator: char, widths: [usize; 3]) -> Option<[i64; 3]> {
    let mut parts = text.split(separator);
    let mut values = [0_i64; 3];
    for (value, width) in values.iter_mut().zip(widths) {
        let part = parts.next()?;
        if part.len() != width || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *value = part.parse().ok()?;
    }
    parts.next().is_none().then_some(values)
}

const fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

const fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// 1970-01-01부터 주어진 날짜까지의 날수. 그레고리력 기준이다.
///
/// 3월을 한 해의 시작으로 보고 400년 주기로 계산하는 널리 쓰이는 방법이다.
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzUxMiJ9.token-body.signature";

    fn at(unix_seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(unix_seconds)
    }

    /// 2026-12-17 14:35:06 KST. 실측한 발급 시각이다.
    fn now() -> SystemTime {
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
        // 기존 토큰을 다시 받으면 남은 시간과 무관하게 86400이 온다.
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
            ("1970-01-01 09:00:00", 0),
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
    fn kis_auth_12_consecutive_days_are_86400_seconds_apart() {
        let mut previous = parse_kst("2023-12-31 12:00:00").unwrap();
        for month in 1..=12_i64 {
            for day in 1..=days_in_month(2024, month) {
                let text = format!("2024-{month:02}-{day:02} 12:00:00");
                let current = parse_kst(&text).unwrap();

                assert_eq!(
                    current.duration_since(previous).unwrap(),
                    Duration::from_secs(86_400),
                    "{text}"
                );
                previous = current;
            }
        }
        assert_eq!(
            parse_kst("2025-01-01 12:00:00")
                .unwrap()
                .duration_since(previous)
                .unwrap(),
            Duration::from_secs(86_400)
        );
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
    fn kis_auth_12_rejects_times_before_the_unix_epoch() {
        assert_eq!(parse_kst("1970-01-01 08:59:59"), None);
        assert_eq!(parse_kst("1969-12-31 23:59:59"), None);
        assert_eq!(parse_kst("0000-01-01 00:00:00"), None);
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
        // 2026-12-17 14:35:06 KST가 현재 시각이다.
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
    fn issue_errors_are_classified_as_the_spec_table_says() {
        let cases = [
            (
                "EGW00103",
                "유효하지 않은 AppKey입니다.",
                ErrorKind::Auth,
                false,
            ),
            (
                "EGW00104",
                "AppSecret은 필수입니다.",
                ErrorKind::Auth,
                false,
            ),
            (
                "EGW00105",
                "유효하지 않은 AppSecret입니다.",
                ErrorKind::Auth,
                false,
            ),
            (
                "EGW00101",
                "유효하지 않은 요청입니다.",
                ErrorKind::InvalidRequest,
                false,
            ),
            (
                "EGW00133",
                "접근토큰 발급 잠시 후 다시 시도하세요(1분당 1회)",
                ErrorKind::RateLimited,
                true,
            ),
            ("EGW99999", "처음 보는 오류", ErrorKind::Other, false),
        ];

        for (code, description, kind, retryable) in cases {
            let body = format!(r#"{{"error_description":"{description}","error_code":"{code}"}}"#);

            let error = classify_issue_error(403, body.as_bytes());

            assert_eq!(error.kind(), kind, "{code}");
            assert_eq!(error.is_retryable(), retryable, "{code}");
            let broker = error.broker().unwrap();
            assert_eq!(broker.code(), code);
            assert_eq!(broker.message(), description);
            assert_eq!(broker.http_status(), Some(403));
        }
    }

    #[test]
    fn issue_error_without_a_description_keeps_the_code() {
        let error = classify_issue_error(403, br#"{"error_code":"EGW00133"}"#);

        assert_eq!(error.kind(), ErrorKind::RateLimited);
        assert_eq!(error.broker().unwrap().message(), "");
    }

    #[test]
    fn issue_error_that_cannot_be_read_is_a_decode_error() {
        for body in [
            &b""[..],
            b"<html>Bad Gateway</html>",
            b"{}",
            br#"{"error_description":"no code"}"#,
            br#"{"rt_cd":"1","msg_cd":"EGW00201"}"#,
        ] {
            let error = classify_issue_error(502, body);

            assert_eq!(error.kind(), ErrorKind::Decode);
            assert!(error.broker().is_none());
            assert!(error.to_string().contains("502"));
        }
    }
}
