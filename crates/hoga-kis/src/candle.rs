//! Candle queries (`docs/spec/kis-candle.md`).

use std::ops::RangeInclusive;
use std::str::FromStr;

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::Date;
use hoga_core::{
    Amount, Error, ErrorKind, Mode, Price, Quantity, QuoteSource, Result, Symbol, Venue,
};
use serde::Deserialize;

use crate::client::Kis;
use crate::http::Request;
use crate::kst::{self, KST};
use crate::quote::division;
use crate::wire::{Object, Text};

const PERIOD_PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice";
const PERIOD_TR_ID: &str = "FHKST03010100";
const MINUTE_PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-time-dailychartprice";
const MINUTE_TR_ID: &str = "FHKST03010230";

/// The most requests one query sends. Past this, the response is taken to never end.
const MAX_REQUESTS: usize = 200;
/// The most candles one minute candle response holds. Fewer means there are no earlier candles.
const MINUTE_PAGE: usize = 120;
/// The time the first minute candle request asks from. Fetching starts at the day's last candle.
const END_OF_DAY: &str = "235959";

/// The period one candle covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CandlePeriod {
    /// One day.
    Day,
    /// One week.
    Week,
    /// One month.
    Month,
    /// One year.
    Year,
}

impl CandlePeriod {
    /// The value of `FID_PERIOD_DIV_CODE`.
    const fn code(self) -> &'static str {
        match self {
            Self::Day => "D",
            Self::Week => "W",
            Self::Month => "M",
            Self::Year => "Y",
        }
    }
}

/// One daily, weekly, monthly or yearly candle.
///
/// Prices are adjusted prices. Candles from before a stock split or an ex-rights date are
/// adjusted to the current share count. A candle for a period that has not ended (today's daily
/// candle, this month's monthly candle) holds the values up to the time of the query.
///
/// hoga does not check that `low <= open, close <= high`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Candle {
    /// The candle's date. For a daily candle it is that day. For a weekly candle it is the first
    /// trading day of the week. For a monthly or yearly candle it is the last trading day of the
    /// period, or the most recent trading day if the period has not ended.
    pub date: Date,
    /// Open.
    pub open: Price,
    /// High.
    pub high: Price,
    /// Low.
    pub low: Price,
    /// Close.
    pub close: Price,
    /// Volume.
    pub volume: Quantity,
    /// Turnover.
    pub turnover: Amount,
}

/// One one-minute candle.
///
/// There is no turnover. For minute candles, Korea Investment & Securities (KIS) gives only the
/// day's cumulative turnover.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct MinuteCandle {
    /// When the candle starts. A candle that starts at `09:00:00` holds the trades up to
    /// `09:00:59`.
    pub start: Timestamp,
    /// Open.
    pub open: Price,
    /// High.
    pub high: Price,
    /// Low.
    pub low: Price,
    /// Close.
    pub close: Price,
    /// Volume.
    pub volume: Quantity,
}

impl<M: Mode> Kis<M> {
    /// Queries daily, weekly, monthly or yearly candles on KRX.
    ///
    /// Returns the candles whose date is within `dates`, oldest first. A long range takes several
    /// requests, and they are sent until the whole range has been fetched. The rate limit applies
    /// between requests, so a long range takes correspondingly longer.
    ///
    /// ```no_run
    /// use hoga_kis::jiff::civil::date;
    /// use hoga_kis::{CandlePeriod, Kis, Symbol};
    ///
    /// # async fn example() -> hoga_kis::Result<()> {
    /// let kis = Kis::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    ///
    /// let samsung = Symbol::kr("005930")?;
    /// let candles = kis
    ///     .candles(samsung, CandlePeriod::Day, date(2026, 12, 1)..=date(2026, 12, 21))
    ///     .await?;
    /// for candle in &candles {
    ///     println!("{} close {} volume {}", candle.date, candle.close, candle.volume);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The same as [`candles_on`](Self::candles_on).
    pub async fn candles(
        &self,
        symbol: Symbol,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>> {
        self.candles_on(symbol, Venue::Krx, period, dates).await
    }

    /// Queries daily, weekly, monthly or yearly candles on the chosen venue, or from consolidated
    /// data.
    ///
    /// ```no_run
    /// use hoga_kis::jiff::civil::date;
    /// use hoga_kis::{CandlePeriod, Kis, QuoteSource, Symbol};
    ///
    /// # async fn example(kis: Kis) -> hoga_kis::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    /// let year = date(2026, 1, 1)..=date(2026, 12, 31);
    /// let weeks = kis
    ///     .candles_on(samsung, QuoteSource::Consolidated, CandlePeriod::Week, year)
    ///     .await?;
    /// assert!(weeks.windows(2).all(|pair| pair[0].date < pair[1].date));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::NotFound`]: there is no such symbol, or it does not trade on the chosen
    ///   venue.
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market, or this version does
    ///   not know the venue. No request is sent.
    /// - [`ErrorKind::InvalidRequest`]: the year of a date is outside 1 to 9999. No request is
    ///   sent.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape, or the query has
    ///   not finished after 200 requests.
    /// - Any other reason a request failed. Transport failures and rate limits are reported after
    ///   the configured policy has retried. If any one of the requests fails, the candles
    ///   received so far are discarded and that error is returned.
    pub async fn candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>> {
        let division = division(symbol, source.into())?;
        let (from, to) = (*dates.start(), *dates.end());
        let from_text = kst::compact(from).ok_or_else(year_out_of_range)?;
        if kst::compact(to).is_none() {
            return Err(year_out_of_range());
        }

        // Fetch newest first. Reverse once everything has arrived.
        let mut candles: Vec<Candle> = Vec::new();
        let mut end = to;
        for _ in 0..MAX_REQUESTS {
            if end < from {
                candles.reverse();
                return Ok(candles);
            }
            let end_text = kst::compact(end).ok_or_else(year_out_of_range)?;
            let request = Request::get(PERIOD_PATH, PERIOD_TR_ID)
                .param("FID_COND_MRKT_DIV_CODE", division)
                .param("FID_INPUT_ISCD", symbol.code())
                .param("FID_INPUT_DATE_1", from_text.as_str())
                .param("FID_INPUT_DATE_2", end_text)
                .param("FID_PERIOD_DIV_CODE", period.code())
                .param("FID_ORG_ADJ_PRC", "0");
            let raw = self.query(request).await?;
            let earliest = raw
                .decode::<PeriodWire<'_>>()?
                .collect(symbol, &dates, &mut candles)?;
            // The query ends only on a response with no candle inside the range. A response
            // holding fewer candles than one response can hold does not end it: the oldest
            // candle is sometimes left out.
            let next = earliest.and_then(|date| date.yesterday().ok());
            match next {
                Some(next) => end = next,
                None => {
                    candles.reverse();
                    return Ok(candles);
                }
            }
        }
        Err(endless("candle"))
    }

    /// Queries every one-minute candle of the given day on KRX.
    ///
    /// Returns them oldest first. A day with no trading (a market holiday, a day that has not
    /// come yet) gives an empty list. One day takes several requests, and the rate limit applies
    /// between them.
    ///
    /// ```no_run
    /// use hoga_kis::jiff::civil::date;
    /// use hoga_kis::{Kis, Symbol};
    ///
    /// # async fn example(kis: Kis) -> hoga_kis::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    /// let minutes = kis.minute_candles(samsung, date(2026, 12, 18)).await?;
    /// if let Some(first) = minutes.first() {
    ///     println!("{} open {}", first.start, first.open);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The same as [`minute_candles_on`](Self::minute_candles_on).
    pub async fn minute_candles(&self, symbol: Symbol, date: Date) -> Result<Vec<MinuteCandle>> {
        self.minute_candles_on(symbol, Venue::Krx, date).await
    }

    /// Queries every one-minute candle of the given day on the chosen venue, or from consolidated
    /// data.
    ///
    /// ```no_run
    /// use hoga_kis::jiff::civil::date;
    /// use hoga_kis::{Kis, Symbol, Venue};
    ///
    /// # async fn example(kis: Kis) -> hoga_kis::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    /// let minutes = kis
    ///     .minute_candles_on(samsung, Venue::Nxt, date(2026, 12, 18))
    ///     .await?;
    /// println!("{} one-minute candles on NXT", minutes.len());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::NotFound`]: there is no such symbol.
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market, or this version does
    ///   not know the venue. No request is sent.
    /// - [`ErrorKind::InvalidRequest`]: the year of the date is outside 1 to 9999. No request is
    ///   sent.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape, or the query has
    ///   not finished after 200 requests.
    /// - Any other reason a request failed. If any one of the requests fails, the candles
    ///   received so far are discarded and that error is returned.
    pub async fn minute_candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
        date: Date,
    ) -> Result<Vec<MinuteCandle>> {
        let division = division(symbol, source.into())?;
        let date_text = kst::compact(date).ok_or_else(year_out_of_range)?;

        // Fetch newest first. Reverse once everything has arrived.
        let mut candles: Vec<MinuteCandle> = Vec::new();
        let mut until = END_OF_DAY.to_owned();
        for _ in 0..MAX_REQUESTS {
            let request = Request::get(MINUTE_PATH, MINUTE_TR_ID)
                .param("FID_COND_MRKT_DIV_CODE", division)
                .param("FID_INPUT_ISCD", symbol.code())
                .param("FID_INPUT_HOUR_1", until)
                .param("FID_INPUT_DATE_1", date_text.as_str())
                .param("FID_PW_DATA_INCU_YN", "N")
                .param("FID_FAKE_TICK_INCU_YN", "");
            let raw = self.query(request).await?;
            let page = raw
                .decode::<MinuteWire<'_>>()?
                .collect(date, &mut candles)?;
            // A response that is not full, or that mixes in candles of another day, means the
            // day has no more candles.
            let next = (page.rows == MINUTE_PAGE && page.kept == MINUTE_PAGE)
                .then(|| candles.last())
                .flatten()
                .and_then(|earliest| minute_before(earliest.start, date));
            match next {
                Some(next) => until = next,
                None => {
                    candles.reverse();
                    return Ok(candles);
                }
            }
        }
        Err(endless("minute candle"))
    }
}

/// Writes the time one minute before `start` as `HHMMSS`. Returns `None` when that minute falls
/// on another day.
fn minute_before(start: Timestamp, date: Date) -> Option<String> {
    let before = Timestamp::from_second(start.as_second().checked_sub(60)?).ok()?;
    let at = KST.to_datetime(before);
    (at.date() == date).then(|| kst::compact_time(at))
}

fn year_out_of_range() -> Error {
    Error::new(
        ErrorKind::InvalidRequest,
        "the year of a candle query date must be between 1 and 9999",
    )
}

fn endless(what: &str) -> Error {
    Error::new(
        ErrorKind::Decode,
        format!("{what} response: not finished after {MAX_REQUESTS} requests"),
    )
}

/// The body of a period candle response. The HTTP layer has already looked at the fields that
/// decide the outcome (`rt_cd` and the like).
///
/// Deserializing does not fail here even when a field has the wrong shape, so that the error can
/// name the field at fault and the response for a missing symbol can be recognized first. Strings
/// borrow from the body.
#[derive(Deserialize)]
struct PeriodWire<'a> {
    #[serde(borrow)]
    output1: Option<Object<PeriodSummary<'a>>>,
    #[serde(borrow)]
    output2: Option<Vec<Object<PeriodRow<'a>>>>,
}

#[derive(Deserialize)]
struct PeriodSummary<'a> {
    #[serde(borrow)]
    stck_shrn_iscd: Option<Text<'a>>,
}

#[derive(Deserialize)]
struct PeriodRow<'a> {
    #[serde(borrow)]
    stck_bsop_date: Option<Text<'a>>,
    #[serde(borrow)]
    stck_oprc: Option<Text<'a>>,
    #[serde(borrow)]
    stck_hgpr: Option<Text<'a>>,
    #[serde(borrow)]
    stck_lwpr: Option<Text<'a>>,
    #[serde(borrow)]
    stck_clpr: Option<Text<'a>>,
    #[serde(borrow)]
    acml_vol: Option<Text<'a>>,
    #[serde(borrow)]
    acml_tr_pbmn: Option<Text<'a>>,
}

impl PeriodWire<'_> {
    /// Appends this response's candles that fall inside the range. Returns the earliest date
    /// among the appended candles, or `None` if none was appended.
    fn collect(
        &self,
        symbol: Symbol,
        dates: &RangeInclusive<Date>,
        candles: &mut Vec<Candle>,
    ) -> Result<Option<Date>> {
        let Some(Object::Present(summary)) = &self.output1 else {
            return Err(Error::new(
                ErrorKind::Decode,
                "candle response: the `output1` object is missing",
            ));
        };
        // A missing symbol also gets a success response, with only the symbol code field left
        // out. Check it before any other field.
        match summary.stck_shrn_iscd.as_ref().and_then(Text::as_str) {
            None | Some("") => return Err(not_found()),
            Some(code) if code != symbol.code() => {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "candle response: it is not for the requested symbol",
                ));
            }
            Some(_) => {}
        }
        let Some(rows) = &self.output2 else {
            return Err(Error::new(
                ErrorKind::Decode,
                "candle response: field `output2` is missing",
            ));
        };

        let mut earliest = None;
        candles.reserve(rows.len());
        for row in rows {
            let Object::Present(row) = row else {
                return Err(not_an_object());
            };
            let candle = row.to_candle()?;
            // Candles outside the range do arrive. Asking for a period that has not come yet
            // returns the candle of the most recent trading day.
            if !dates.contains(&candle.date) {
                continue;
            }
            if candles.last().is_some_and(|last| last.date <= candle.date) {
                return Err(out_of_order());
            }
            earliest = Some(candle.date);
            candles.push(candle);
        }
        Ok(earliest)
    }
}

impl PeriodRow<'_> {
    fn to_candle(&self) -> Result<Candle> {
        let date = text("stck_bsop_date", &self.stck_bsop_date)
            .and_then(|text| kst::date(text).ok_or_else(|| unreadable("stck_bsop_date")))?;
        Ok(Candle {
            date,
            open: field("stck_oprc", &self.stck_oprc)?,
            high: field("stck_hgpr", &self.stck_hgpr)?,
            low: field("stck_lwpr", &self.stck_lwpr)?,
            close: field("stck_clpr", &self.stck_clpr)?,
            volume: field("acml_vol", &self.acml_vol)?,
            turnover: field("acml_tr_pbmn", &self.acml_tr_pbmn)?,
        })
    }
}

/// The body of a minute candle response.
#[derive(Deserialize)]
struct MinuteWire<'a> {
    #[serde(borrow)]
    output1: Option<Object<MinuteSummary<'a>>>,
    #[serde(borrow)]
    output2: Option<Vec<Object<MinuteRow<'a>>>>,
}

#[derive(Deserialize)]
struct MinuteSummary<'a> {
    #[serde(borrow)]
    hts_kor_isnm: Option<Text<'a>>,
}

#[derive(Deserialize)]
struct MinuteRow<'a> {
    #[serde(borrow)]
    stck_bsop_date: Option<Text<'a>>,
    #[serde(borrow)]
    stck_cntg_hour: Option<Text<'a>>,
    #[serde(borrow)]
    stck_oprc: Option<Text<'a>>,
    #[serde(borrow)]
    stck_hgpr: Option<Text<'a>>,
    #[serde(borrow)]
    stck_lwpr: Option<Text<'a>>,
    #[serde(borrow)]
    stck_prpr: Option<Text<'a>>,
    #[serde(borrow)]
    cntg_vol: Option<Text<'a>>,
}

/// What was counted in one minute candle response.
struct MinutePage {
    /// The number of rows in the response.
    rows: usize,
    /// How many of them were candles of the requested day and were appended to the result.
    kept: usize,
}

impl MinuteWire<'_> {
    /// Appends this response's candles of the given day.
    fn collect(&self, date: Date, candles: &mut Vec<MinuteCandle>) -> Result<MinutePage> {
        let Some(Object::Present(summary)) = &self.output1 else {
            return Err(Error::new(
                ErrorKind::Decode,
                "candle response: the `output1` object is missing",
            ));
        };
        // A missing symbol also gets a success response, with the symbol name field left out.
        // This response has no symbol code, so the name is what tells.
        if matches!(
            summary.hts_kor_isnm.as_ref().and_then(Text::as_str),
            None | Some("")
        ) {
            return Err(not_found());
        }
        let Some(rows) = &self.output2 else {
            return Err(Error::new(
                ErrorKind::Decode,
                "candle response: field `output2` is missing",
            ));
        };

        let mut kept = 0;
        candles.reserve(rows.len());
        for row in rows {
            let Object::Present(row) = row else {
                return Err(not_an_object());
            };
            // Candles of another day do arrive. Asking for a market holiday returns the candles
            // of the previous trading day.
            let Some(candle) = row.to_candle(date)? else {
                continue;
            };
            if candles
                .last()
                .is_some_and(|last| last.start <= candle.start)
            {
                return Err(out_of_order());
            }
            kept += 1;
            candles.push(candle);
        }
        Ok(MinutePage {
            rows: rows.len(),
            kept,
        })
    }
}

impl MinuteRow<'_> {
    /// Converts the row into a candle if it belongs to the given day. Returns `None` for a
    /// candle of another day.
    fn to_candle(&self, date: Date) -> Result<Option<MinuteCandle>> {
        let day = text("stck_bsop_date", &self.stck_bsop_date)
            .and_then(|text| kst::date(text).ok_or_else(|| unreadable("stck_bsop_date")))?;
        let start = text("stck_cntg_hour", &self.stck_cntg_hour).and_then(|time| {
            kst::timestamp(day, time).ok_or_else(|| unreadable("stck_cntg_hour"))
        })?;
        let candle = MinuteCandle {
            start,
            open: field("stck_oprc", &self.stck_oprc)?,
            high: field("stck_hgpr", &self.stck_hgpr)?,
            low: field("stck_lwpr", &self.stck_lwpr)?,
            close: field("stck_prpr", &self.stck_prpr)?,
            volume: field("cntg_vol", &self.cntg_vol)?,
        };
        Ok((day == date).then_some(candle))
    }
}

fn not_found() -> Error {
    Error::new(
        ErrorKind::NotFound,
        "no such symbol, or the symbol does not trade on the chosen venue",
    )
}

fn not_an_object() -> Error {
    Error::new(
        ErrorKind::Decode,
        "candle response: `output2` has an element that is not an object",
    )
}

fn out_of_order() -> Error {
    Error::new(
        ErrorKind::Decode,
        "candle response: the candles are not newest first, or the same candle came twice",
    )
}

/// One string field. The error carries only the field's name.
fn text<'a>(name: &'static str, value: &'a Option<Text<'_>>) -> Result<&'a str> {
    value
        .as_ref()
        .and_then(Text::as_str)
        .ok_or_else(|| unreadable(name))
}

/// Parses one field into a decimal type.
fn field<T: FromStr>(name: &'static str, value: &Option<Text<'_>>) -> Result<T> {
    text(name, value)?.parse().map_err(|_| unreadable(name))
}

fn unreadable(name: &'static str) -> Error {
    Error::new(
        ErrorKind::Decode,
        format!("candle response: field `{name}` is missing or unreadable"),
    )
}

#[cfg(test)]
mod tests;
