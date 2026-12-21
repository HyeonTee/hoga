//! 봉 조회 (`docs/spec/kis-candle.md`).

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

/// 한 번의 조회가 보내는 요청의 한도. 넘으면 응답이 끝나지 않는 것으로 본다.
const MAX_REQUESTS: usize = 200;
/// 분봉 응답 하나에 담기는 봉의 최대 개수. 이보다 적게 오면 더 과거의 봉이 없다.
const MINUTE_PAGE: usize = 120;
/// 분봉의 첫 요청이 기준으로 삼는 시각. 그날의 마지막 봉부터 받는다.
const END_OF_DAY: &str = "235959";

/// 봉 하나가 담는 기간.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CandlePeriod {
    /// 하루.
    Day,
    /// 한 주.
    Week,
    /// 한 달.
    Month,
    /// 한 해.
    Year,
}

impl CandlePeriod {
    /// `FID_PERIOD_DIV_CODE`의 값.
    const fn code(self) -> &'static str {
        match self {
            Self::Day => "D",
            Self::Week => "W",
            Self::Month => "M",
            Self::Year => "Y",
        }
    }
}

/// 일, 주, 월, 년 단위의 봉 하나.
///
/// 가격은 수정주가다. 액면분할이나 권리락 이전의 봉도 지금의 주식 수에 맞춰 조정되어
/// 있다. 아직 끝나지 않은 기간의 봉(오늘의 일봉, 이번 달의 월봉)은 조회한 시점까지의
/// 값이다.
///
/// `low <= open, close <= high`인지 hoga는 검사하지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Candle {
    /// 봉의 날짜. 일봉은 그날이고, 주봉은 그 주의 첫 거래일, 월봉과 년봉은 그 기간의
    /// 마지막 거래일(끝나지 않은 기간이면 가장 최근 거래일)이다.
    pub date: Date,
    /// 시가.
    pub open: Price,
    /// 고가.
    pub high: Price,
    /// 저가.
    pub low: Price,
    /// 종가.
    pub close: Price,
    /// 거래량.
    pub volume: Quantity,
    /// 거래대금.
    pub turnover: Amount,
}

/// 1분 단위의 봉 하나.
///
/// 거래대금은 없다. 한국투자증권이 분봉에는 그날의 누적 거래대금만 준다.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MinuteCandle {
    /// 봉이 시작하는 시각. `09:00:00`에 시작하는 봉은 `09:00:59`까지의 체결을 담는다.
    pub start: Timestamp,
    /// 시가.
    pub open: Price,
    /// 고가.
    pub high: Price,
    /// 저가.
    pub low: Price,
    /// 종가.
    pub close: Price,
    /// 거래량.
    pub volume: Quantity,
}

impl<M: Mode> Kis<M> {
    /// 한국거래소의 일, 주, 월, 년 단위 봉을 조회한다.
    ///
    /// 날짜가 `dates` 안에 있는 봉을 과거부터 차례로 돌려준다. 기간이 길면 여러 번
    /// 요청해 끝까지 받는다. 요청 사이에는 호출 제한이 적용되므로 긴 기간은 그만큼
    /// 오래 걸린다.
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
    ///     println!("{} 종가 {} 거래량 {}", candle.date, candle.close, candle.volume);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`candles_on`](Self::candles_on)과 같다.
    pub async fn candles(
        &self,
        symbol: Symbol,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>> {
        self.candles_on(symbol, Venue::Krx, period, dates).await
    }

    /// 고른 거래소의, 또는 통합 시세의 일, 주, 월, 년 단위 봉을 조회한다.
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
    /// - [`ErrorKind::NotFound`]: 그런 종목이 없거나, 고른 거래소에서 거래되지 않는다.
    /// - [`ErrorKind::Unsupported`]: 한국 시장의 종목이 아니거나, 이 버전이 모르는
    ///   거래소다. 요청은 나가지 않는다.
    /// - [`ErrorKind::InvalidRequest`]: 날짜의 연도가 1~9999 밖이다. 요청은 나가지
    ///   않는다.
    /// - [`ErrorKind::Decode`]: 응답의 모양이 예상과 다르거나, 200번을 요청해도 끝나지
    ///   않는다.
    /// - 그 밖에 요청이 실패한 이유. 통신 실패와 호출 제한은 설정한 정책에 따라 다시
    ///   시도한 뒤의 결과다. 여러 번의 요청 중 하나라도 실패하면 받은 봉을 버리고 그
    ///   오류를 돌려준다.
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

        // 최근 것부터 받는다. 다 받은 뒤에 뒤집는다.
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
            // 기간 안의 봉이 하나도 없는 응답이 와야 끝이다. 응답이 한 번에 담는 개수보다
            // 적게 왔다고 끝내지 않는다. 가장 오래된 봉이 빠진 채 오는 일이 있다.
            let next = earliest.and_then(|date| date.yesterday().ok());
            match next {
                Some(next) => end = next,
                None => {
                    candles.reverse();
                    return Ok(candles);
                }
            }
        }
        Err(endless("봉"))
    }

    /// 한국거래소의 그날 1분봉을 모두 조회한다.
    ///
    /// 과거부터 차례로 돌려준다. 거래가 없던 날(휴장일, 아직 오지 않은 날)은 빈 목록이다.
    /// 하루치를 받는 데 여러 번 요청하며, 요청 사이에는 호출 제한이 적용된다.
    ///
    /// ```no_run
    /// use hoga_kis::jiff::civil::date;
    /// use hoga_kis::{Kis, Symbol};
    ///
    /// # async fn example(kis: Kis) -> hoga_kis::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    /// let minutes = kis.minute_candles(samsung, date(2026, 12, 18)).await?;
    /// if let Some(first) = minutes.first() {
    ///     println!("{} 시가 {}", first.start, first.open);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`minute_candles_on`](Self::minute_candles_on)과 같다.
    pub async fn minute_candles(&self, symbol: Symbol, date: Date) -> Result<Vec<MinuteCandle>> {
        self.minute_candles_on(symbol, Venue::Krx, date).await
    }

    /// 고른 거래소의, 또는 통합 시세의 그날 1분봉을 모두 조회한다.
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
    /// println!("넥스트레이드 1분봉 {}개", minutes.len());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::NotFound`]: 그런 종목이 없다.
    /// - [`ErrorKind::Unsupported`]: 한국 시장의 종목이 아니거나, 이 버전이 모르는
    ///   거래소다. 요청은 나가지 않는다.
    /// - [`ErrorKind::InvalidRequest`]: 날짜의 연도가 1~9999 밖이다. 요청은 나가지
    ///   않는다.
    /// - [`ErrorKind::Decode`]: 응답의 모양이 예상과 다르거나, 200번을 요청해도 끝나지
    ///   않는다.
    /// - 그 밖에 요청이 실패한 이유. 여러 번의 요청 중 하나라도 실패하면 받은 봉을
    ///   버리고 그 오류를 돌려준다.
    pub async fn minute_candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
        date: Date,
    ) -> Result<Vec<MinuteCandle>> {
        let division = division(symbol, source.into())?;
        let date_text = kst::compact(date).ok_or_else(year_out_of_range)?;

        // 최근 것부터 받는다. 다 받은 뒤에 뒤집는다.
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
            // 가득 차지 않았거나 다른 날의 봉이 섞였으면 그날의 봉은 더 없다.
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
        Err(endless("분봉"))
    }
}

/// 그 시각의 1분 전을 `HHMMSS`로 적는다. 1분 전이 다른 날이면 `None`이다.
fn minute_before(start: Timestamp, date: Date) -> Option<String> {
    let before = Timestamp::from_second(start.as_second().checked_sub(60)?).ok()?;
    let at = KST.to_datetime(before);
    (at.date() == date).then(|| kst::compact_time(at))
}

fn year_out_of_range() -> Error {
    Error::new(
        ErrorKind::InvalidRequest,
        "봉을 조회할 날짜의 연도는 1 이상 9999 이하여야 합니다",
    )
}

fn endless(what: &str) -> Error {
    Error::new(
        ErrorKind::Decode,
        format!("{what} 응답이 요청 {MAX_REQUESTS}번을 넘어도 끝나지 않습니다"),
    )
}

/// 기간별 봉 응답의 본문. 판정에 쓰는 항목(`rt_cd` 등)은 HTTP 계층이 이미 보았다.
///
/// 항목의 모양이 달라도 여기서는 실패하지 않는다. 어느 항목이 틀렸는지 알려 주고, 종목이
/// 없는 응답을 먼저 알아보기 위해서다. 문자열은 본문에서 빌려 온다.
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
    /// 이 응답에서 기간 안의 봉을 더한다. 더한 봉 중 가장 이른 날짜를 돌려주며, 하나도
    /// 더하지 않았으면 `None`이다.
    fn collect(
        &self,
        symbol: Symbol,
        dates: &RangeInclusive<Date>,
        candles: &mut Vec<Candle>,
    ) -> Result<Option<Date>> {
        let Some(Object::Present(summary)) = &self.output1 else {
            return Err(Error::new(
                ErrorKind::Decode,
                "봉 응답에 output1 객체가 없습니다",
            ));
        };
        // 없는 종목에도 성공으로 응답하며, 종목 코드 항목만 빠진다. 다른 항목보다 먼저 본다.
        match summary.stck_shrn_iscd.as_ref().and_then(Text::as_str) {
            None | Some("") => return Err(not_found()),
            Some(code) if code != symbol.code() => {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "봉 응답이 요청한 종목의 것이 아닙니다",
                ));
            }
            Some(_) => {}
        }
        let Some(rows) = &self.output2 else {
            return Err(Error::new(
                ErrorKind::Decode,
                "봉 응답에 output2 항목이 없습니다",
            ));
        };

        let mut earliest = None;
        candles.reserve(rows.len());
        for row in rows {
            let Object::Present(row) = row else {
                return Err(not_an_object());
            };
            let candle = row.to_candle()?;
            // 기간 밖의 봉이 오는 일이 있다. 아직 오지 않은 기간을 물으면 가장 최근
            // 거래일의 봉을 준다.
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

/// 분봉 응답의 본문.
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

/// 분봉 응답 하나에서 센 것.
struct MinutePage {
    /// 응답에 담긴 줄의 수.
    rows: usize,
    /// 그중 요청한 날의 봉이라 결과에 더한 수.
    kept: usize,
}

impl MinuteWire<'_> {
    /// 이 응답에서 그날의 봉을 더한다.
    fn collect(&self, date: Date, candles: &mut Vec<MinuteCandle>) -> Result<MinutePage> {
        let Some(Object::Present(summary)) = &self.output1 else {
            return Err(Error::new(
                ErrorKind::Decode,
                "봉 응답에 output1 객체가 없습니다",
            ));
        };
        // 없는 종목에도 성공으로 응답하며, 종목 이름 항목이 빠진다. 이 응답에는 종목
        // 코드가 없어 이름으로 알아본다.
        if matches!(
            summary.hts_kor_isnm.as_ref().and_then(Text::as_str),
            None | Some("")
        ) {
            return Err(not_found());
        }
        let Some(rows) = &self.output2 else {
            return Err(Error::new(
                ErrorKind::Decode,
                "봉 응답에 output2 항목이 없습니다",
            ));
        };

        let mut kept = 0;
        candles.reserve(rows.len());
        for row in rows {
            let Object::Present(row) = row else {
                return Err(not_an_object());
            };
            // 다른 날의 봉이 오는 일이 있다. 휴장일을 물으면 직전 거래일의 봉을 준다.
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
    /// 그날의 봉이면 봉으로 바꾼다. 다른 날의 봉이면 `None`이다.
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
        "그런 종목이 없거나, 고른 거래소에서 거래되지 않는 종목입니다",
    )
}

fn not_an_object() -> Error {
    Error::new(
        ErrorKind::Decode,
        "봉 응답의 output2에 객체가 아닌 항목이 있습니다",
    )
}

fn out_of_order() -> Error {
    Error::new(
        ErrorKind::Decode,
        "봉 응답의 봉이 최근 것부터 차례로 오지 않았거나 같은 봉이 두 번 왔습니다",
    )
}

/// 문자열 항목 하나. 오류에는 항목의 이름만 넣는다.
fn text<'a>(name: &'static str, value: &'a Option<Text<'_>>) -> Result<&'a str> {
    value
        .as_ref()
        .and_then(Text::as_str)
        .ok_or_else(|| unreadable(name))
}

/// 항목 하나를 십진 타입으로 바꾼다.
fn field<T: FromStr>(name: &'static str, value: &Option<Text<'_>>) -> Result<T> {
    text(name, value)?.parse().map_err(|_| unreadable(name))
}

fn unreadable(name: &'static str) -> Error {
    Error::new(
        ErrorKind::Decode,
        format!("봉 응답의 {name} 항목이 없거나 해석할 수 없습니다"),
    )
}

#[cfg(test)]
mod tests;
