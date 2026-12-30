//! Korean time (KST). Toss Securities writes times in ISO 8601 with an offset; the dates hoga
//! works with are Korean dates (ADR-0015).

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::Date;
use hoga_core::jiff::tz::{self, Offset};

/// Korea Standard Time. It has no daylight saving time, so a fixed offset is enough.
const KST: Offset = tz::offset(9);

/// The instant a Korean date starts. `None` at the edge of what a timestamp can hold.
pub(crate) fn midnight(date: Date) -> Option<Timestamp> {
    KST.to_timestamp(date.to_datetime(hoga_core::jiff::civil::Time::midnight()))
        .ok()
}

/// The start of a Korean date written as Toss Securities takes it:
/// `YYYY-MM-DDT00:00:00+09:00`. `None` when the year does not fit in four digits.
pub(crate) fn midnight_text(date: Date) -> Option<String> {
    (1..=9999).contains(&date.year()).then(|| {
        format!(
            "{:04}-{:02}-{:02}T00:00:00+09:00",
            date.year(),
            date.month(),
            date.day()
        )
    })
}

/// The Korean date at an instant.
pub(crate) fn date_of(at: Timestamp) -> Date {
    KST.to_datetime(at).date()
}

/// Reads an ISO 8601 time with an offset. `None` for anything else, a time without an offset
/// included.
pub(crate) fn instant(text: &str) -> Option<Timestamp> {
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use hoga_core::jiff::civil::date;

    use super::*;

    #[test]
    fn a_korean_date_starts_nine_hours_before_the_utc_date() {
        let day = date(2026, 12, 30);

        let start = midnight(day).unwrap();

        assert_eq!(start.to_string(), "2026-12-29T15:00:00Z");
        assert_eq!(midnight_text(day).unwrap(), "2026-12-30T00:00:00+09:00");
        assert_eq!(instant("2026-12-30T00:00:00+09:00"), Some(start));
        assert_eq!(date_of(start), day);
        assert_eq!(
            date_of(start - std::time::Duration::from_secs(1)),
            date(2026, 12, 29)
        );
    }

    #[test]
    fn a_time_needs_an_offset() {
        assert!(instant("2026-12-30T09:00:00.123+09:00").is_some());
        assert!(instant("2026-12-30T00:00:00Z").is_some());
        for bad in [
            "",
            "2026-12-30",
            "2026-12-30T09:00:00",
            "20261230090000",
            "now",
        ] {
            assert_eq!(instant(bad), None, "{bad}");
        }
        assert_eq!(midnight_text(date(-1, 1, 1)), None);
    }
}
