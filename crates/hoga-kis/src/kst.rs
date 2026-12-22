//! Date and time strings written in Korean time (KST).
//!
//! Korea Investment & Securities (KIS) exchanges dates as `YYYYMMDD` and times as `HHMMSS`, with
//! no time zone. All of them are Korean time (ADR-0015).

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::{Date, DateTime, Time};
use hoga_core::jiff::tz::{self, Offset};

/// Korea Standard Time. It has no daylight saving time, so a fixed offset is enough.
pub(crate) const KST: Offset = tz::offset(9);

/// Writes a date as `YYYYMMDD`. Returns `None` when the year does not fit in four digits
/// (outside 1 to 9999).
pub(crate) fn compact(date: Date) -> Option<String> {
    (1..=9999)
        .contains(&date.year())
        .then(|| format!("{:04}{:02}{:02}", date.year(), date.month(), date.day()))
}

/// Writes a time as `HHMMSS`.
pub(crate) fn compact_time(at: DateTime) -> String {
    format!("{:02}{:02}{:02}", at.hour(), at.minute(), at.second())
}

/// Reads `YYYYMMDD` as a date. Returns `None` when the text is not eight digits or the day is
/// not on the calendar.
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

/// Reads `HHMMSS` on the given date as a timestamp. Returns `None` when the text is not six
/// digits or the time does not exist.
pub(crate) fn timestamp(date: Date, time: &str) -> Option<Timestamp> {
    if !digits(time, 6) {
        return None;
    }
    // `Date::at` panics on a time that does not exist. Use the constructor that returns the
    // failure instead.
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

/// Whether the text is exactly `length` ASCII digits.
pub(crate) fn digits(text: &str, length: usize) -> bool {
    text.len() == length && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Today's date in Korean time.
pub(crate) fn today() -> Date {
    tz::offset(9).to_datetime(Timestamp::now()).date()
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
