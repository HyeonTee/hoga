//! Candle queries (`docs/spec/toss-candle.md`).
//!
//! Toss Securities has one candle query with two intervals. It returns at most 200 candles,
//! newest first, and names the next page by a time in the body.
//!
//! A test named `toss_candle_N` refers to requirement `TOSS-CANDLE-N` of the spec.

use std::ops::RangeInclusive;
use std::time::Duration;

use hoga_core::jiff::Timestamp;
use hoga_core::jiff::civil::Date;
use hoga_core::{
    Candle, CandlePeriod, Error, ErrorKind, LiveMode, MinuteCandle, Price, Quantity, QuoteSource,
    Result, Symbol,
};
use serde::Deserialize;
use serde_json::Value;

use crate::client::Toss;
use crate::http::{ApiGroup, Path, Request};
use crate::kst;
use crate::quote::consolidated;
use crate::wire::{Fields, korean_code};

const PATH: &str = "/api/v1/candles";
const FIELDS: Fields = Fields("candle");

/// The most candles one request returns, which is what hoga asks for (TOSS-CANDLE-3).
const COUNT: &str = "200";
/// The most requests one call sends (TOSS-CANDLE-5).
const MAX_REQUESTS: usize = 100;
/// The length of a minute candle.
const MINUTE: Duration = Duration::from_secs(60);

impl<M: LiveMode> Toss<M> {
    /// Daily candles whose date falls in `dates`, oldest first, on the consolidated feed of
    /// KRX and NXT.
    ///
    /// Toss Securities offers daily candles only, so `period` must be
    /// [`CandlePeriod::Day`]. Prices are adjusted for corporate actions.
    /// [`Candle::turnover`] is `None`: the response has no turnover. A range of more than
    /// 200 trading days takes more than one request.
    ///
    /// ```no_run
    /// use hoga_toss::jiff::civil::date;
    /// use hoga_toss::{CandlePeriod, Symbol, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    /// let december = date(2026, 12, 1)..=date(2026, 12, 30);
    /// for candle in toss.candles(samsung, CandlePeriod::Day, december).await? {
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
        self.candles_on(symbol, QuoteSource::Consolidated, period, dates)
            .await
    }

    /// Daily candles, naming the source. Only [`QuoteSource::Consolidated`] is supported.
    ///
    /// ```no_run
    /// use hoga_toss::jiff::civil::date;
    /// use hoga_toss::{CandlePeriod, QuoteSource, Symbol, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let day = date(2026, 12, 30);
    /// let candles = toss
    ///     .candles_on(Symbol::kr("005930")?, QuoteSource::Consolidated, CandlePeriod::Day, day..=day)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`]: the source is not the consolidated feed, the period is
    ///   not a day, or the symbol is not on the Korean market. No request is sent.
    /// - [`ErrorKind::InvalidRequest`]: the range starts after it ends. No request is sent.
    /// - [`ErrorKind::NotFound`]: Toss Securities has no such symbol.
    /// - [`ErrorKind::Decode`]: a response does not have the expected shape.
    /// - Any other reason a request failed. If any request of the call fails, the call fails;
    ///   no partial list is returned.
    pub async fn candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>> {
        consolidated(source.into())?;
        // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
        match period {
            CandlePeriod::Day => {}
            _ => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "Toss Securities offers daily candles only",
                ));
            }
        }
        let code = korean_code(&symbol)?;
        let (start, end) = (*dates.start(), *dates.end());
        if start > end {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "the range of dates starts after it ends",
            ));
        }
        let from = kst::midnight(start).ok_or_else(out_of_range)?;
        let bars = self.bars(code, "1d", end, from).await?;
        Ok(bars
            .into_iter()
            .filter_map(|bar| {
                let date = kst::date_of(bar.at);
                dates
                    .contains(&date)
                    .then(|| Candle::new(date, bar.open, bar.high, bar.low, bar.close, bar.volume))
            })
            .collect())
    }

    /// All 1-minute candles of one day, oldest first, on the consolidated feed of KRX and
    /// NXT.
    ///
    /// [`MinuteCandle::start`] is the start of the minute. A minute without trades is
    /// returned as Toss Securities sends it, with a volume of zero and the previous price.
    /// A day without trading is an empty list. A full day of a symbol traded on NXT is 720
    /// candles, which takes four requests.
    ///
    /// ```no_run
    /// use hoga_toss::jiff::civil::date;
    /// use hoga_toss::{Symbol, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let candles = toss
    ///     .minute_candles(Symbol::kr("005930")?, date(2026, 12, 30))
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
        self.minute_candles_on(symbol, QuoteSource::Consolidated, date)
            .await
    }

    /// The 1-minute candles of one day, naming the source. Only
    /// [`QuoteSource::Consolidated`] is supported.
    ///
    /// ```no_run
    /// use hoga_toss::jiff::civil::date;
    /// use hoga_toss::{QuoteSource, Symbol, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let candles = toss
    ///     .minute_candles_on(Symbol::kr("005930")?, QuoteSource::Consolidated, date(2026, 12, 30))
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`]: the source is not the consolidated feed, or the symbol
    ///   is not on the Korean market. No request is sent.
    /// - [`ErrorKind::NotFound`]: Toss Securities has no such symbol.
    /// - [`ErrorKind::Decode`]: a response does not have the expected shape.
    /// - Any other reason a request failed. If any request of the call fails, the call fails;
    ///   no partial list is returned.
    pub async fn minute_candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
        date: Date,
    ) -> Result<Vec<MinuteCandle>> {
        consolidated(source.into())?;
        let code = korean_code(&symbol)?;
        // A candle is stamped with the end of its minute (TOSS-CANDLE-16), so the first one
        // of the day is stamped one minute after midnight.
        let from = kst::midnight(date)
            .and_then(|start| start.checked_add(MINUTE).ok())
            .ok_or_else(out_of_range)?;
        let bars = self.bars(code, "1m", date, from).await?;
        Ok(bars
            .into_iter()
            .filter_map(|bar| {
                let start = bar.at.checked_sub(MINUTE).ok()?;
                (kst::date_of(start) == date).then(|| {
                    MinuteCandle::new(start, bar.open, bar.high, bar.low, bar.close, bar.volume)
                })
            })
            .collect())
    }

    /// Reads candles back in time, starting at the end of the Korean date `until`, until a
    /// page reaches a candle stamped before `from` or the server has no more
    /// (TOSS-CANDLE-5). Returns them oldest first, each time once (TOSS-CANDLE-7), with
    /// those stamped before `from` dropped.
    async fn bars(
        &self,
        code: &str,
        interval: &'static str,
        until: Date,
        from: Timestamp,
    ) -> Result<Vec<Bar>> {
        // Midnight at the start of the next day, so that the last day is included whatever
        // time of day the server stamps it with (TOSS-CANDLE-11, 15).
        let next_day = until.tomorrow().map_err(|_| out_of_range())?;
        let mut before = kst::midnight_text(next_day).ok_or_else(out_of_range)?;
        let mut before_at = kst::midnight(next_day).ok_or_else(out_of_range)?;

        let mut bars: Vec<Bar> = Vec::new();
        for _ in 0..MAX_REQUESTS {
            let request = Request::get(
                Path::fixed(PATH),
                ApiGroup::MarketDataChart,
                vec![
                    ("symbol", code.to_owned()),
                    ("interval", interval.to_owned()),
                    ("count", COUNT.to_owned()),
                    ("adjusted", "true".to_owned()),
                    ("before", before),
                ],
            );
            let raw = self.query(request).await?;
            let page = raw.result::<WirePage>()?;
            let mut reached_start = false;
            for candle in &page.candles {
                let bar = candle.read()?;
                reached_start |= bar.at < from;
                bars.push(bar);
            }
            let next = match page.next_before {
                None | Some(Value::Null) => None,
                Some(Value::String(text)) => Some(text),
                Some(_) => return Err(FIELDS.unreadable("nextBefore")),
            };
            let Some(next) = next.filter(|_| !reached_start) else {
                bars.retain(|bar| bar.at >= from);
                bars.sort_by_key(|bar| bar.at);
                bars.dedup_by_key(|bar| bar.at);
                return Ok(bars);
            };
            let next_at = kst::instant(&next).ok_or_else(|| FIELDS.unreadable("nextBefore"))?;
            if next_at >= before_at {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "candle response: the next page is not earlier than the one just read",
                ));
            }
            // Sent back as it was received (TOSS-CANDLE-4).
            before = next;
            before_at = next_at;
        }
        Err(Error::new(
            ErrorKind::Decode,
            "candle response: the pages did not end within 100 requests",
        ))
    }
}

fn out_of_range() -> Error {
    Error::new(
        ErrorKind::InvalidRequest,
        "the date is outside the range the candle query can express",
    )
}

/// One candle, checked (TOSS-CANDLE-6).
struct Bar {
    /// The `timestamp` of the candle: the day for a daily candle, the end of the minute for
    /// a minute candle.
    at: Timestamp,
    open: Price,
    high: Price,
    low: Price,
    close: Price,
    volume: Quantity,
}

/// One page of the response.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WirePage {
    candles: Vec<WireCandle>,
    #[serde(default)]
    next_before: Option<Value>,
}

/// One candle, read leniently so that a wrong value is reported by field.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireCandle {
    #[serde(default)]
    timestamp: Option<Value>,
    #[serde(default)]
    open_price: Option<Value>,
    #[serde(default)]
    high_price: Option<Value>,
    #[serde(default)]
    low_price: Option<Value>,
    #[serde(default)]
    close_price: Option<Value>,
    #[serde(default)]
    volume: Option<Value>,
    #[serde(default)]
    currency: Option<Value>,
}

impl WireCandle {
    fn read(&self) -> Result<Bar> {
        FIELDS.expect_won(self.currency.as_ref())?;
        let at = self
            .timestamp
            .as_ref()
            .and_then(Value::as_str)
            .and_then(kst::instant)
            .ok_or_else(|| FIELDS.unreadable("timestamp"))?;
        let bar = Bar {
            at,
            open: FIELDS.won("openPrice", self.open_price.as_ref())?,
            high: FIELDS.won("highPrice", self.high_price.as_ref())?,
            low: FIELDS.won("lowPrice", self.low_price.as_ref())?,
            close: FIELDS.won("closePrice", self.close_price.as_ref())?,
            volume: FIELDS.shares("volume", self.volume.as_ref())?,
        };
        let within = |price: Price| bar.low <= price && price <= bar.high;
        if bar.high < bar.low || !within(bar.open) || !within(bar.close) {
            return Err(Error::new(
                ErrorKind::Decode,
                "candle response: the open, high, low and close of a candle contradict each other",
            ));
        }
        Ok(bar)
    }
}

#[cfg(test)]
mod tests;
