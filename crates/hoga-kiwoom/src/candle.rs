//! Candle queries (`docs/spec/kiwoom-candle.md`).

use std::ops::RangeInclusive;

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::Date;
use hoga_core::{
    Amount, Error, ErrorKind, Mode, Price, Quantity, QuoteSource, Result, Symbol, Venue,
};
use serde::Deserialize;

use crate::client::Kiwoom;
use crate::http::{NextKey, Request};
use crate::kst;
use crate::quote::wire_code;
use crate::wire::{Fields, Object, Text, text};

const PATH: &str = "/api/dostk/chart";
const MINUTE_API_ID: &str = "ka10080";
const FIELDS: Fields = Fields("candle");

/// `upd_stkpc_tp`: adjusted prices.
const ADJUSTED: &str = "1";

/// `tic_scope`: one-minute candles.
const ONE_MINUTE: &str = "1";

/// The most requests one query sends. A response that keeps offering a next page is cut off
/// here.
const MAX_REQUESTS: usize = 200;

/// The span one candle covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CandlePeriod {
    /// One trading day.
    Day,
    /// One week.
    Week,
    /// One month.
    Month,
    /// One year.
    Year,
}

impl CandlePeriod {
    /// The API that serves candles of this period.
    const fn api_id(self) -> &'static str {
        match self {
            Self::Day => "ka10081",
            Self::Week => "ka10082",
            Self::Month => "ka10083",
            Self::Year => "ka10094",
        }
    }
}

/// A daily, weekly, monthly or yearly candle.
///
/// The values are what Kiwoom Securities sent. Prices are adjusted prices. hoga does not check
/// that `low <= open, close <= high`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Candle {
    /// The candle's date. For a daily candle it is that day; for a weekly, monthly or yearly
    /// candle it is the first trading day of the period.
    pub date: Date,
    /// Open.
    pub open: Price,
    /// High.
    pub high: Price,
    /// Low.
    pub low: Price,
    /// Close. For a period that has not ended, the last price so far.
    pub close: Price,
    /// Volume.
    pub volume: Quantity,
    /// Turnover. Kiwoom Securities reports the turnover of a daily candle in millions of won,
    /// so for [`CandlePeriod::Day`] the last six digits are always zero.
    pub turnover: Amount,
}

/// A one-minute candle.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct MinuteCandle {
    /// The time the candle starts.
    pub start: Timestamp,
    /// Open.
    pub open: Price,
    /// High.
    pub high: Price,
    /// Low.
    pub low: Price,
    /// Close.
    pub close: Price,
    /// Volume traded in that minute.
    pub volume: Quantity,
}

impl<M: Mode> Kiwoom<M> {
    /// Queries the KRX candles whose date falls in `dates`, oldest first.
    ///
    /// Use [`candles_on`](Self::candles_on) for NXT (Nextrade) or consolidated candles.
    ///
    /// ```no_run
    /// use hoga_kiwoom::jiff::civil::date;
    /// use hoga_kiwoom::{CandlePeriod, Kiwoom, Symbol};
    ///
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    /// let days = date(2026, 12, 1)..=date(2026, 12, 22);
    /// for candle in kiwoom.candles(samsung, CandlePeriod::Day, days).await? {
    ///     println!("{} close {}", candle.date, candle.close);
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

    /// Queries the candles of the chosen venue, or consolidated candles, whose date falls in
    /// `dates`, oldest first.
    ///
    /// A range that does not fit in one response is fetched with several requests. A range
    /// without trading gives an empty list.
    ///
    /// A weekly candle whose week runs past the end of `dates` holds only the trading up to
    /// that end. End the range on the last day of a week to get whole weeks.
    ///
    /// ```no_run
    /// use hoga_kiwoom::jiff::civil::date;
    /// use hoga_kiwoom::{CandlePeriod, Kiwoom, QuoteSource, Symbol};
    ///
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    /// let year = date(2026, 1, 1)..=date(2026, 12, 31);
    /// let months = kiwoom
    ///     .candles_on(samsung, QuoteSource::Consolidated, CandlePeriod::Month, year)
    ///     .await?;
    /// println!("{} monthly candles", months.len());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::NotFound`]: there is no such symbol, or it does not trade on the chosen
    ///   venue.
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market, or this version
    ///   does not know the venue or the period. No request is sent.
    /// - [`ErrorKind::InvalidRequest`]: the year of a date is outside 1 to 9999. No request is
    ///   sent.
    /// - [`ErrorKind::Decode`]: a response does not have the expected shape.
    /// - Any other reason a request failed. The candles received before it are not returned.
    pub async fn candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>> {
        let source = source.into();
        let code = wire_code(symbol, source)?;
        let (from, to) = (*dates.start(), *dates.end());
        if kst::compact(from).is_none() {
            return Err(year_out_of_range());
        }
        let base = kst::compact(to).ok_or_else(year_out_of_range)?;
        if from > to {
            return Ok(Vec::new());
        }
        let body = PeriodBody {
            stk_cd: &code,
            base_dt: &base,
            upd_stkpc_tp: ADJUSTED,
        };

        // The pages arrive newest first. Reverse once everything has arrived.
        let mut scan = Scan::new();
        let mut next: Option<NextKey> = None;
        for _ in 0..MAX_REQUESTS {
            let mut request = Request::query(PATH, period.api_id(), &body)?;
            if let Some(key) = next.take() {
                request = request.next_page(key);
            }
            let raw = self.query(request).await?;
            let wire: PeriodWire<'_> = raw.decode()?;
            let finished = wire.collect(&code, period, &dates, &mut scan)?;
            match raw.next_page().filter(|_| !finished) {
                Some(key) => next = Some(key.clone()),
                None => return self.finish(symbol, source, scan.candles).await,
            }
        }
        Err(endless())
    }

    /// Queries all one-minute candles of that day on KRX, oldest first.
    ///
    /// Use [`minute_candles_on`](Self::minute_candles_on) for NXT (Nextrade) or consolidated
    /// candles.
    ///
    /// ```no_run
    /// use hoga_kiwoom::jiff::civil::date;
    /// use hoga_kiwoom::{Kiwoom, Symbol};
    ///
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let candles = kiwoom
    ///     .minute_candles(Symbol::kr("005930")?, date(2026, 12, 22))
    ///     .await?;
    /// if let Some(first) = candles.first() {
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

    /// Queries all one-minute candles of that day on the chosen venue, or consolidated,
    /// oldest first.
    ///
    /// A day without trading gives an empty list. During market hours the last candle of
    /// today is still forming.
    ///
    /// # Errors
    ///
    /// The same as [`candles_on`](Self::candles_on).
    pub async fn minute_candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
        date: Date,
    ) -> Result<Vec<MinuteCandle>> {
        let source = source.into();
        let code = wire_code(symbol, source)?;
        let base = kst::compact(date).ok_or_else(year_out_of_range)?;
        let body = MinuteBody {
            stk_cd: &code,
            tic_scope: ONE_MINUTE,
            upd_stkpc_tp: ADJUSTED,
            base_dt: &base,
        };

        // The pages arrive newest first. Reverse once everything has arrived.
        let mut scan = Scan::new();
        let mut next: Option<NextKey> = None;
        for _ in 0..MAX_REQUESTS {
            let mut request = Request::query(PATH, MINUTE_API_ID, &body)?;
            if let Some(key) = next.take() {
                request = request.next_page(key);
            }
            let raw = self.query(request).await?;
            let wire: MinuteWire<'_> = raw.decode()?;
            let finished = wire.collect(&code, date, &mut scan)?;
            match raw.next_page().filter(|_| !finished) {
                Some(key) => next = Some(key.clone()),
                None => return self.finish(symbol, source, scan.candles).await,
            }
        }
        Err(endless())
    }

    /// Puts the candles oldest first. When there are none, checks that the symbol exists:
    /// Kiwoom Securities answers a missing symbol the same way as a range without trading.
    async fn finish<T>(
        &self,
        symbol: Symbol,
        source: QuoteSource,
        mut candles: Vec<T>,
    ) -> Result<Vec<T>> {
        if candles.is_empty() {
            self.ensure_listed(symbol, source).await?;
        }
        candles.reverse();
        Ok(candles)
    }
}

#[derive(serde::Serialize)]
struct PeriodBody<'a> {
    stk_cd: &'a str,
    /// The newest day wanted, `YYYYMMDD`.
    base_dt: &'a str,
    upd_stkpc_tp: &'a str,
}

#[derive(serde::Serialize)]
struct MinuteBody<'a> {
    stk_cd: &'a str,
    tic_scope: &'a str,
    upd_stkpc_tp: &'a str,
    /// The newest day wanted, `YYYYMMDD`.
    base_dt: &'a str,
}

/// The candles gathered so far, newest first, and the key of the last row seen. The key is a
/// date for period candles and a start time for minute candles.
struct Scan<T, K> {
    candles: Vec<T>,
    last: Option<K>,
}

impl<T, K: Ord + Copy> Scan<T, K> {
    const fn new() -> Self {
        Self {
            candles: Vec::new(),
            last: None,
        }
    }

    /// Records the key of the next row. Every row, kept or not, must be older than the one
    /// before it, across pages too.
    fn advance(&mut self, key: K) -> Result<()> {
        if self.last.is_some_and(|last| last <= key) {
            return Err(Error::new(
                ErrorKind::Decode,
                "candle response: the candles are not in order from the most recent",
            ));
        }
        self.last = Some(key);
        Ok(())
    }
}

fn year_out_of_range() -> Error {
    Error::new(
        ErrorKind::InvalidRequest,
        "the year of a candle query date must be between 1 and 9999",
    )
}

fn endless() -> Error {
    Error::new(
        ErrorKind::Decode,
        format!("candle response: not finished after {MAX_REQUESTS} requests"),
    )
}

/// Checks that the response is for the code that was sent. Kiwoom Securities echoes the code,
/// venue suffix included, even for a symbol that does not exist.
fn check_code(sent: &str, echoed: &Option<Text<'_>>) -> Result<()> {
    if text(echoed) == Some(sent) {
        Ok(())
    } else {
        Err(Error::new(
            ErrorKind::Decode,
            "candle response: it is not for the requested symbol",
        ))
    }
}

fn rows<'r, T>(name: &str, list: &'r Option<Vec<Object<T>>>) -> Result<&'r [Object<T>]> {
    list.as_deref().ok_or_else(|| {
        Error::new(
            ErrorKind::Decode,
            format!("candle response: field `{name}` is missing"),
        )
    })
}

fn row<T>(row: &Object<T>) -> Result<&T> {
    match row {
        Object::Present(row) => Ok(row),
        Object::NotObject => Err(Error::new(
            ErrorKind::Decode,
            "candle response: a row is not an object",
        )),
    }
}

/// Whether every one of the fields is an empty string. Kiwoom Securities answers "no data"
/// with one row of empty strings.
fn all_empty(fields: &[&Option<Text<'_>>]) -> bool {
    fields.iter().all(|field| text(field) == Some(""))
}

/// The body of a period candle response. The HTTP layer has already looked at the field that
/// decides the outcome (`return_code`). Each period has its own name for the list.
///
/// Deserializing does not fail here even when a field has the wrong shape, so that the error
/// can name the field at fault. Strings borrow from the body.
#[derive(Deserialize)]
struct PeriodWire<'a> {
    #[serde(borrow)]
    stk_cd: Option<Text<'a>>,
    #[serde(borrow)]
    stk_dt_pole_chart_qry: Option<Vec<Object<PeriodRow<'a>>>>,
    #[serde(borrow)]
    stk_stk_pole_chart_qry: Option<Vec<Object<PeriodRow<'a>>>>,
    #[serde(borrow)]
    stk_mth_pole_chart_qry: Option<Vec<Object<PeriodRow<'a>>>>,
    #[serde(borrow)]
    stk_yr_pole_chart_qry: Option<Vec<Object<PeriodRow<'a>>>>,
}

#[derive(Deserialize)]
struct PeriodRow<'a> {
    #[serde(borrow)]
    dt: Option<Text<'a>>,
    #[serde(borrow)]
    open_pric: Option<Text<'a>>,
    #[serde(borrow)]
    high_pric: Option<Text<'a>>,
    #[serde(borrow)]
    low_pric: Option<Text<'a>>,
    #[serde(borrow)]
    cur_prc: Option<Text<'a>>,
    #[serde(borrow)]
    trde_qty: Option<Text<'a>>,
    #[serde(borrow)]
    trde_prica: Option<Text<'a>>,
}

impl PeriodWire<'_> {
    /// Appends this response's candles that fall inside the range. Returns whether the query
    /// is finished: a candle older than the range has been reached.
    fn collect(
        &self,
        code: &str,
        period: CandlePeriod,
        dates: &RangeInclusive<Date>,
        scan: &mut Scan<Candle, Date>,
    ) -> Result<bool> {
        check_code(code, &self.stk_cd)?;
        let (name, list) = match period {
            CandlePeriod::Day => ("stk_dt_pole_chart_qry", &self.stk_dt_pole_chart_qry),
            CandlePeriod::Week => ("stk_stk_pole_chart_qry", &self.stk_stk_pole_chart_qry),
            CandlePeriod::Month => ("stk_mth_pole_chart_qry", &self.stk_mth_pole_chart_qry),
            CandlePeriod::Year => ("stk_yr_pole_chart_qry", &self.stk_yr_pole_chart_qry),
        };
        let rows = rows(name, list)?;

        scan.candles.reserve(rows.len());
        let mut finished = false;
        for object in rows {
            let row = row(object)?;
            if row.is_filler() {
                continue;
            }
            let candle = row.to_candle(period)?;
            scan.advance(candle.date)?;
            if candle.date < *dates.start() {
                finished = true;
            } else if dates.contains(&candle.date) {
                scan.candles.push(candle);
            }
        }
        Ok(finished)
    }
}

impl PeriodRow<'_> {
    fn is_filler(&self) -> bool {
        all_empty(&[
            &self.dt,
            &self.open_pric,
            &self.high_pric,
            &self.low_pric,
            &self.cur_prc,
            &self.trde_qty,
            &self.trde_prica,
        ])
    }

    fn to_candle(&self, period: CandlePeriod) -> Result<Candle> {
        let date = text(&self.dt)
            .and_then(kst::date)
            .ok_or_else(|| FIELDS.unreadable("dt"))?;
        Ok(Candle {
            date,
            open: FIELDS.price("open_pric", &self.open_pric)?,
            high: FIELDS.price("high_pric", &self.high_pric)?,
            low: FIELDS.price("low_pric", &self.low_pric)?,
            close: FIELDS.price("cur_prc", &self.cur_prc)?,
            volume: FIELDS.plain("trde_qty", &self.trde_qty)?,
            turnover: match period {
                // The daily response reports turnover in millions of won; the others in won.
                CandlePeriod::Day => FIELDS.millions("trde_prica", &self.trde_prica)?,
                CandlePeriod::Week | CandlePeriod::Month | CandlePeriod::Year => {
                    FIELDS.plain("trde_prica", &self.trde_prica)?
                }
            },
        })
    }
}

/// The body of a minute candle response. See [`PeriodWire`].
#[derive(Deserialize)]
struct MinuteWire<'a> {
    #[serde(borrow)]
    stk_cd: Option<Text<'a>>,
    #[serde(borrow)]
    stk_min_pole_chart_qry: Option<Vec<Object<MinuteRow<'a>>>>,
}

#[derive(Deserialize)]
struct MinuteRow<'a> {
    #[serde(borrow)]
    cntr_tm: Option<Text<'a>>,
    #[serde(borrow)]
    open_pric: Option<Text<'a>>,
    #[serde(borrow)]
    high_pric: Option<Text<'a>>,
    #[serde(borrow)]
    low_pric: Option<Text<'a>>,
    #[serde(borrow)]
    cur_prc: Option<Text<'a>>,
    #[serde(borrow)]
    trde_qty: Option<Text<'a>>,
}

impl MinuteWire<'_> {
    /// Appends this response's candles of the requested day. Returns whether the query is
    /// finished: a candle of an earlier day has been reached.
    fn collect(
        &self,
        code: &str,
        date: Date,
        scan: &mut Scan<MinuteCandle, Timestamp>,
    ) -> Result<bool> {
        check_code(code, &self.stk_cd)?;
        let rows = rows("stk_min_pole_chart_qry", &self.stk_min_pole_chart_qry)?;

        scan.candles.reserve(rows.len());
        let mut finished = false;
        for object in rows {
            let row = row(object)?;
            if row.is_filler() {
                continue;
            }
            let (day, candle) = row.to_candle()?;
            scan.advance(candle.start)?;
            if day < date {
                finished = true;
            } else if day == date {
                scan.candles.push(candle);
            }
        }
        Ok(finished)
    }
}

impl MinuteRow<'_> {
    fn is_filler(&self) -> bool {
        all_empty(&[
            &self.cntr_tm,
            &self.open_pric,
            &self.high_pric,
            &self.low_pric,
            &self.cur_prc,
            &self.trde_qty,
        ])
    }

    /// The candle and the day it belongs to, in Korean time.
    fn to_candle(&self) -> Result<(Date, MinuteCandle)> {
        let (day, start) = text(&self.cntr_tm)
            .and_then(kst::instant)
            .ok_or_else(|| FIELDS.unreadable("cntr_tm"))?;
        let candle = MinuteCandle {
            start,
            open: FIELDS.price("open_pric", &self.open_pric)?,
            high: FIELDS.price("high_pric", &self.high_pric)?,
            low: FIELDS.price("low_pric", &self.low_pric)?,
            close: FIELDS.price("cur_prc", &self.cur_prc)?,
            volume: FIELDS.plain("trde_qty", &self.trde_qty)?,
        };
        Ok((day, candle))
    }
}

#[cfg(test)]
mod tests;
