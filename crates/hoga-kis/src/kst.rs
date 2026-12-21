//! 한국 시각으로 적힌 날짜와 시각의 문자열.
//!
//! 한국투자증권은 날짜를 `YYYYMMDD`, 시각을 `HHMMSS`로 주고받으며 시간대를 적지 않는다.
//! 모두 한국 시각이다 (ADR-0015).

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::{Date, DateTime, Time};
use hoga_core::jiff::tz::{self, Offset};

/// 한국 표준시. 일광 절약 시간이 없어 고정된 차이로 충분하다.
pub(crate) const KST: Offset = tz::offset(9);

/// 날짜를 `YYYYMMDD`로 적는다. 연도가 네 자리로 적히지 않으면(1~9999 밖) `None`이다.
pub(crate) fn compact(date: Date) -> Option<String> {
    (1..=9999)
        .contains(&date.year())
        .then(|| format!("{:04}{:02}{:02}", date.year(), date.month(), date.day()))
}

/// 시각을 `HHMMSS`로 적는다.
pub(crate) fn compact_time(at: DateTime) -> String {
    format!("{:02}{:02}{:02}", at.hour(), at.minute(), at.second())
}

/// `YYYYMMDD`를 날짜로 읽는다. 숫자 여덟 자가 아니거나 달력에 없는 날이면 `None`이다.
pub(crate) fn date(text: &str) -> Option<Date> {
    if !digits(text, 8) {
        return None;
    }
    Date::new(
        text.get(0..4)?.parse().ok()?,
        text.get(4..6)?.parse().ok()?,
        text.get(6..8)?.parse().ok()?,
    )
    .ok()
}

/// 그 날짜의 `HHMMSS`를 시점으로 읽는다. 숫자 여섯 자가 아니거나 없는 시각이면 `None`이다.
pub(crate) fn timestamp(date: Date, time: &str) -> Option<Timestamp> {
    if !digits(time, 6) {
        return None;
    }
    // `Date::at`은 없는 시각에서 패닉한다. 실패를 돌려주는 생성자를 쓴다.
    let time = Time::new(
        time.get(0..2)?.parse().ok()?,
        time.get(2..4)?.parse().ok()?,
        time.get(4..6)?.parse().ok()?,
        0,
    )
    .ok()?;
    let at = date.to_datetime(time);
    KST.to_timestamp(at).ok()
}

/// ASCII 숫자만으로 된 그 길이의 문자열인지.
pub(crate) fn digits(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip_through_the_compact_form() {
        let day = Date::new(2026, 12, 21).unwrap();
        assert_eq!(compact(day).as_deref(), Some("20261221"));
        assert_eq!(date("20261221"), Some(day));
        assert_eq!(compact(Date::new(-1, 1, 1).unwrap()), None);
        assert_eq!(compact(Date::new(0, 1, 1).unwrap()), None);
        for bad in [
            "",
            "2026122",
            "202612211",
            "2026-12-",
            "20261301",
            "20260230",
            "+0261221",
        ] {
            assert_eq!(date(bad), None, "{bad}");
        }
    }

    #[test]
    fn times_are_read_as_korean_time() {
        let day = Date::new(2026, 12, 21).unwrap();
        let at = timestamp(day, "090000").unwrap();
        assert_eq!(at.to_string(), "2026-12-21T00:00:00Z");
        assert_eq!(compact_time(KST.to_datetime(at)), "090000");
        for bad in ["", "0900", "0900000", "240000", "096000", "09:00:"] {
            assert_eq!(timestamp(day, bad), None, "{bad}");
        }
    }
}
