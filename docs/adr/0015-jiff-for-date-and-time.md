# ADR-0015: Represent dates and times with jiff types

- Status: Accepted
- Date: 2026-12-17

## Context

Dates and times appear in the public API: trading days, the dates of daily candles, order times, fill times and token expiry times. Brokers give these values as Korean time (KST) strings with no time zone marker (for example `2026-12-18 14:35:11`). Reading one as UTC by mistake is off by nine hours.

Korean time is fixed at UTC+9, but overseas stocks bring in time zones with daylight saving time, so a time zone database is needed.

The types used here appear in the public API, so they are hard to change after 1.0. The latest versions checked on 2026-12-17 were `jiff` 1.1.1, `chrono` 0.4.46 and `time` 0.3.55.

## Decision

- Dates and times are represented with `jiff` types, which appear in the public API.
- The type depends on the meaning.

| Meaning | Type | Examples |
|---|---|---|
| An instant, independent of time zone | `jiff::Timestamp` | Fill time, order time, token expiry time |
| A calendar date | `jiff::civil::Date` | Trading day, the date of a daily candle |
| A time with a time zone attached | `jiff::ZonedDateTime` | Showing a time in the venue's local time |

- A string with no time zone from a broker has that broker's time zone attached and is converted straight to a `Timestamp`. A time without a time zone (`civil::DateTime`) is never returned through the public API.
- Durations (settings such as timeouts and retry intervals) are taken as `std::time::Duration`.
- Internal code that needs the current time takes the time as an argument or allows it to be injected, so that tests do not depend on the real clock.

## Alternatives considered

- **`chrono`**: the most widely used, so it is likely to be in user code already. But it is still 0.x, so if its major version changes, hoga's major version has to go up too.
- **`time`**: lightweight, but it is 0.x and needs a time zone database attached separately.
- **Exposing only our own types, with conversions behind feature flags**: not tied to an external crate, but either hoga reimplements date arithmetic or users convert every time. Rejected for the same reason `Decimal` is not hidden (ADR-0005).
- **Only `SystemTime` from the standard library**: no dependency, but it cannot express calendar dates or time zones.

## Consequences

- `jiff` becomes a dependency that appears in the public API. When that crate's major version goes up, hoga's major version must go up too.
- `jiff` 1.1.1 is licensed `Unlicense OR MIT` and requires Rust 1.85. hoga's MSRV cannot be lower than that.
- Users of `chrono` or `time` have to convert. If there is demand, conversions are added behind feature flags.
- Code that parsed Korean time strings by hand goes away.
