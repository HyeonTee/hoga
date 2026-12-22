//! Market calendar query (`docs/spec/kis-calendar.md`).

use std::ops::RangeInclusive;

use hoga_core::jiff::civil::Date;
use hoga_core::mode::LiveEnvironment;
use hoga_core::{Error, ErrorKind, Mode, Result};
use serde::Deserialize;

use crate::client::Kis;
use crate::http::Request;
use crate::kst;
use crate::wire::{Object, Text};

const PATH: &str = "/uapi/domestic-stock/v1/quotations/chk-holiday";
const TR_ID: &str = "CTCA0903R";

/// The most days one call covers (KIS-CAL-3).
const MAX_DAYS: i32 = 366;
/// The most requests one call sends. A response holds 24 days, so 16 cover `MAX_DAYS`; the rest
/// is room for a server that answers with fewer.
const MAX_REQUESTS: usize = 32;

/// One day of the market calendar.
///
/// The values are exactly what Korea Investment & Securities (KIS) sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct MarketDay {
    /// The date.
    pub date: Date,
    /// Whether the market opens, so that orders can be placed. This is the flag to read to know
    /// whether a day is a trading day.
    pub open: bool,
    /// Whether it is a business day. The year-end closing day is a business day on which the
    /// market does not open.
    pub business_day: bool,
    /// Whether trades are settled on this day.
    pub settlement_day: bool,
}

impl<M: Mode<Environment = LiveEnvironment>> Kis<M> {
    /// Queries the market calendar for a range of dates: one [`MarketDay`] per calendar day,
    /// weekends and holidays included, oldest first.
    ///
    /// KIS answers this query only on the live server, so a paper client does not have the
    /// method (KIS-CAL-1). The calendar rarely changes and KIS asks that it be queried about
    /// once a day: keep the result instead of asking again before every order.
    ///
    /// ```compile_fail
    /// use hoga_kis::{Kis, Paper, jiff::civil::Date};
    ///
    /// async fn example(kis: &Kis<Paper>, day: Date) {
    ///     // KIS-CAL-1: the paper server has no market calendar.
    ///     let _ = kis.market_days(day..=day).await;
    /// }
    /// ```
    ///
    /// ```no_run
    /// use hoga_kis::jiff::{Timestamp, ToSpan, tz};
    /// use hoga_kis::Kis;
    ///
    /// # async fn example() -> Result<(), Box<dyn std::error::Error>> {
    /// let kis = Kis::builder()
    ///     .live()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    ///
    /// let today = tz::offset(9).to_datetime(Timestamp::now()).date();
    /// let days = kis.market_days(today..=today.checked_add(2.weeks())?).await?;
    /// let next_open = days.iter().find(|day| day.open).map(|day| day.date);
    /// println!("the market next opens on {next_open:?}");
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`]: the range covers more than 366 days, or a year outside
    ///   1 to 9999. No request is sent.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape.
    /// - Any other reason the request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn market_days(&self, dates: RangeInclusive<Date>) -> Result<Vec<MarketDay>> {
        let (from, to) = (*dates.start(), *dates.end());
        if from > to {
            return Ok(Vec::new());
        }
        if kst::compact(to).is_none() {
            return Err(year_out_of_range());
        }
        let span = from
            .until(to)
            .map(|span| span.get_days())
            .unwrap_or(i32::MAX);
        if span >= MAX_DAYS {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                format!("a market calendar query covers at most {MAX_DAYS} days"),
            ));
        }

        let mut days = Vec::with_capacity(usize::try_from(span).unwrap_or(0).saturating_add(1));
        let mut next = from;
        for _ in 0..MAX_REQUESTS {
            // Each request starts at the next date wanted, rather than following the
            // continuation position: KIS reports a next page forever (KIS-CAL-4).
            let request = Request::get(PATH, TR_ID)
                .param("BASS_DT", kst::compact(next).ok_or_else(year_out_of_range)?)
                .param("CTX_AREA_NK", "")
                .param("CTX_AREA_FK", "");
            let raw = self.query(request).await?;
            match raw.decode::<Wire<'_>>()?.collect(next, to, &mut days)? {
                Some(after) => next = after,
                None => return Ok(days),
            }
        }
        Err(Error::new(
            ErrorKind::Decode,
            format!("market calendar response: not finished after {MAX_REQUESTS} requests"),
        ))
    }
}

fn year_out_of_range() -> Error {
    Error::new(
        ErrorKind::InvalidRequest,
        "the year of a date must be between 1 and 9999",
    )
}

#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(borrow)]
    output: Option<Vec<Object<Day<'a>>>>,
}

#[derive(Deserialize)]
struct Day<'a> {
    #[serde(borrow)]
    bass_dt: Option<Text<'a>>,
    #[serde(borrow)]
    bzdy_yn: Option<Text<'a>>,
    #[serde(borrow)]
    opnd_yn: Option<Text<'a>>,
    #[serde(borrow)]
    sttl_day_yn: Option<Text<'a>>,
}

impl Wire<'_> {
    /// Adds the days of this response, which must run from `first` without a break, up to
    /// `last`. Returns the date the next request starts at, or `None` when `last` is reached.
    fn collect(&self, first: Date, last: Date, days: &mut Vec<MarketDay>) -> Result<Option<Date>> {
        let rows = self.output.as_deref().unwrap_or_default();
        if rows.is_empty() {
            return Err(Error::new(
                ErrorKind::Decode,
                "market calendar response: `output` is missing or empty",
            ));
        }
        let mut expected = first;
        for row in rows {
            let Object::Present(row) = row else {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "market calendar response: `output` has an element that is not an object",
                ));
            };
            let day = row.to_day()?;
            if day.date != expected {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "market calendar response: the days do not follow the date asked for",
                ));
            }
            days.push(day);
            if expected == last {
                return Ok(None);
            }
            expected = expected.tomorrow().map_err(|_| year_out_of_range())?;
        }
        Ok(Some(expected))
    }
}

impl Day<'_> {
    fn to_day(&self) -> Result<MarketDay> {
        let unreadable = |name: &'static str| {
            Error::new(
                ErrorKind::Decode,
                format!("market calendar response: field `{name}` is missing or unreadable"),
            )
        };
        let flag = |name: &'static str, value: &Option<Text<'_>>| match value
            .as_ref()
            .and_then(Text::as_str)
        {
            Some("Y") => Ok(true),
            Some("N") => Ok(false),
            _ => Err(unreadable(name)),
        };
        Ok(MarketDay {
            date: self
                .bass_dt
                .as_ref()
                .and_then(Text::as_str)
                .and_then(kst::date)
                .ok_or_else(|| unreadable("bass_dt"))?,
            open: flag("opnd_yn", &self.opnd_yn)?,
            business_day: flag("bzdy_yn", &self.bzdy_yn)?,
            settlement_day: flag("sttl_day_yn", &self.sttl_day_yn)?,
        })
    }
}

#[cfg(test)]
mod tests;
