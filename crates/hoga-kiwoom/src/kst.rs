//! Date and time strings written in Korean time (KST).
//!
//! Kiwoom Securities exchanges dates as `YYYYMMDD` and instants as `YYYYMMDDHHmmss`, with no
//! time zone. All of them are Korean time (ADR-0015).

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::{Date, Time};
use hoga_core::jiff::tz::{self, Offset};

/// Korea Standard Time. It has no daylight saving time, so a fixed offset is enough.
const KST: Offset = tz::offset(9);

/// Writes a date as `YYYYMMDD`. Returns `None` when the year does not fit in four digits
/// (outside 1 to 9999).
pub(crate) fn compact(date: Date) -> Option<String> {
    (1..=9999)
        .contains(&date.year())
        .then(|| format!("{:04}{:02}{:02}", date.year(), date.month(), date.day()))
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

/// Reads `YYYYMMDDHHmmss` as a date and the instant on it. Returns `None` when the text is not
/// fourteen digits, or the day or the time does not exist.
pub(crate) fn instant(text: &str) -> Option<(Date, Timestamp)> {
    if !digits(text, 14) {
        return None;
    }
    let date = date(text.get(0..8)?)?;
    // `Date::at` panics on a time that does not exist. Use the constructor that returns the
    // failure instead.
    let time = Time::new(
        text.get(8..10)?.parse().ok()?,
        text.get(10..12)?.parse().ok()?,
        text.get(12..14)?.parse().ok()?,
        0,
    )
    .ok()?;
    let at = KST.to_timestamp(date.to_datetime(time)).ok()?;
    Some((date, at))
}

/// The Korean date at the given instant.
pub(crate) fn today(now: Timestamp) -> Date {
    KST.to_datetime(now).date()
}

/// Reads `HH:mm:ss` as the instant at that time on the given Korean date. Returns `None` when
/// the text has another shape or the time does not exist.
pub(crate) fn on(date: Date, time: &str) -> Option<Timestamp> {
    let mut parts = time.split(':');
    let mut part = || parts.next().filter(|part| digits(part, 2))?.parse().ok();
    let time = Time::new(part()?, part()?, part()?, 0).ok()?;
    if parts.next().is_some() {
        return None;
    }
    KST.to_timestamp(date.to_datetime(time)).ok()
}

/// Reads `HHmmss` as the instant at that time on the given Korean date. Returns `None` when
/// the text is not six digits or the time does not exist.
pub(crate) fn at(date: Date, time: &str) -> Option<Timestamp> {
    if !digits(time, 6) {
        return None;
    }
    let time = Time::new(
        time.get(0..2)?.parse().ok()?,
        time.get(2..4)?.parse().ok()?,
        time.get(4..6)?.parse().ok()?,
        0,
    )
    .ok()?;
    KST.to_timestamp(date.to_datetime(time)).ok()
}

/// Whether the text is exactly `length` ASCII digits.
fn digits(text: &str, length: usize) -> bool {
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
    fn a_time_of_day_is_read_on_a_korean_date() {
        let day = Date::new(2026, 12, 23).unwrap();
        let at = on(day, "09:37:37").unwrap();

        assert_eq!(at.to_string(), "2026-12-23T00:37:37Z");
        assert_eq!(today(at), day);
        // Early in the Korean morning it is still the day before in UTC.
        assert_eq!(today("2026-12-22T15:00:00Z".parse().unwrap()), day);
        assert_eq!(
            today("2026-12-22T14:59:59Z".parse().unwrap()),
            Date::new(2026, 12, 22).unwrap()
        );
        for bad in [
            "",
            "093737",
            "09:37",
            "09:37:37:00",
            "24:00:00",
            "09:60:00",
            "9:37:37",
            "09:37:3x",
        ] {
            assert_eq!(on(day, bad), None, "{bad}");
        }
    }

    #[test]
    fn a_compact_time_of_day_is_read_on_a_korean_date() {
        let date = Date::new(2026, 12, 23).unwrap();
        // 17:06:41 in Korea is 08:06:41 UTC.
        assert_eq!(
            at(date, "170641").unwrap().to_string(),
            "2026-12-23T08:06:41Z"
        );
        for wrong in [
            "", "17064", "1706411", "17:06:41", "250000", "126000", "12006a",
        ] {
            assert!(at(date, wrong).is_none(), "{wrong}");
        }
    }

    #[test]
    fn instants_are_read_as_korean_time() {
        let (day, at) = instant("20261221090000").unwrap();

        assert_eq!(day, Date::new(2026, 12, 21).unwrap());
        assert_eq!(at.to_string(), "2026-12-21T00:00:00Z");
        for bad in [
            "",
            "2026122109000",
            "202612210900000",
            "20261221240000",
            "20261221096000",
            "20261301090000",
            "2026-12-21 09:0",
        ] {
            assert_eq!(instant(bad), None, "{bad}");
        }
    }
}
