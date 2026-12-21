//! 현재가 조회 (`docs/spec/kis-quote.md`).

use std::str::FromStr;

use hoga_core::{
    Amount, Error, ErrorKind, Market, Mode, Percent, Price, PriceChange, Quantity, QuoteSource,
    Result, Symbol, Venue,
};
use serde::Deserialize;

use crate::client::Kis;
use crate::http::{Query, Request};
use crate::wire::{Object, Text};

const PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-price";
const TR_ID: &str = "FHKST01010100";

/// 한 종목의 현재가와 그에 딸린 요약.
///
/// 값은 한국투자증권이 보낸 그대로다. 응답에 시세의 기준 시각이 없어 여기에도 없다.
///
/// `price - base_price`가 `change`와 같은지 hoga는 검사하지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Quote {
    /// 조회한 종목.
    pub symbol: Symbol,
    /// 조회한 범위. 한 거래소이거나 통합이다.
    pub source: QuoteSource,
    /// 현재가. 가장 최근 체결 가격이다.
    pub price: Price,
    /// 전일 대비. 내렸으면 음수다.
    pub change: PriceChange,
    /// 등락률. `3.91`은 3.91%다.
    pub change_rate: Percent,
    /// 시가.
    pub open: Price,
    /// 고가.
    pub high: Price,
    /// 저가.
    pub low: Price,
    /// 기준가. 전일 대비와 상·하한가를 계산하는 기준이며 보통 전일 종가다.
    pub base_price: Price,
    /// 상한가.
    pub upper_limit: Price,
    /// 하한가.
    pub lower_limit: Price,
    /// 누적 거래량. 통합 시세에서는 거래소들의 합이다.
    pub volume: Quantity,
    /// 누적 거래대금. 통합 시세에서는 거래소들의 합이다.
    pub turnover: Amount,
}

impl<M: Mode> Kis<M> {
    /// 한국거래소의 현재가를 조회한다.
    ///
    /// 넥스트레이드나 통합 시세는 [`quote_on`](Self::quote_on)으로 조회한다.
    ///
    /// ```no_run
    /// use hoga_kis::{Kis, Symbol};
    ///
    /// # async fn example() -> hoga_kis::Result<()> {
    /// let kis = Kis::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    ///
    /// let samsung = Symbol::kr("005930")?;
    /// let quote = kis.quote(samsung).await?;
    /// println!("{samsung} 현재가 {} ({}%)", quote.price, quote.change_rate);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`quote_on`](Self::quote_on)과 같다.
    pub async fn quote(&self, symbol: Symbol) -> Result<Quote> {
        self.quote_on(symbol, Venue::Krx).await
    }

    /// 고른 거래소의 현재가, 또는 통합 시세를 조회한다.
    ///
    /// ```no_run
    /// use hoga_kis::{Kis, QuoteSource, Symbol, Venue};
    ///
    /// # async fn example(kis: Kis) -> hoga_kis::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    ///
    /// let nxt = kis.quote_on(samsung, Venue::Nxt).await?;
    /// let all = kis.quote_on(samsung, QuoteSource::Consolidated).await?;
    /// assert!(all.volume >= nxt.volume);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::NotFound`]: 그런 종목이 없거나, 고른 거래소에서 거래되지 않는다.
    ///   한국투자증권은 두 경우를 구분해 주지 않는다.
    /// - [`ErrorKind::Unsupported`]: 한국 시장의 종목이 아니거나, 이 버전이 모르는
    ///   거래소다. 요청은 나가지 않는다.
    /// - [`ErrorKind::Decode`]: 응답의 모양이 예상과 다르다.
    /// - 그 밖에 요청이 실패한 이유. 통신 실패와 호출 제한은 설정한 정책에 따라 다시
    ///   시도한 뒤의 결과다.
    pub async fn quote_on(&self, symbol: Symbol, source: impl Into<QuoteSource>) -> Result<Quote> {
        let source = source.into();
        let request = request(symbol, source)?;
        let raw = self.query(request).await?;
        raw.decode::<Wire<'_>>()?.into_quote(symbol, source)
    }
}

fn request(symbol: Symbol, source: QuoteSource) -> Result<Request<Query>> {
    Ok(Request::get(PATH, TR_ID)
        .param("FID_COND_MRKT_DIV_CODE", division(symbol, source)?)
        .param("FID_INPUT_ISCD", symbol.code()))
}

/// 시세 조회의 시장 구분 코드(`FID_COND_MRKT_DIV_CODE`). 현재가, 봉, 호가창 조회가 함께 쓴다.
///
/// 한국 시장이 아닌 종목과 이 버전이 모르는 범위는 다른 값으로 바꾸지 않고 거부한다
/// (ADR-0004).
pub(crate) fn division(symbol: Symbol, source: QuoteSource) -> Result<&'static str> {
    // 다른 크레이트의 `#[non_exhaustive]` enum이라 `_` 가지가 필요하다.
    match symbol.market() {
        Market::Kr => {}
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "한국투자증권의 시세 조회는 한국 시장의 종목만 지원합니다",
            ));
        }
    }
    match source {
        QuoteSource::Venue(Venue::Krx) => Ok("J"),
        QuoteSource::Venue(Venue::Nxt) => Ok("NX"),
        QuoteSource::Consolidated => Ok("UN"),
        _ => Err(Error::new(
            ErrorKind::Unsupported,
            "한국투자증권의 시세 조회가 지원하지 않는 거래소입니다",
        )),
    }
}

/// 응답의 본문. 판정에 쓰는 항목(`rt_cd` 등)은 HTTP 계층이 이미 보았다.
#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(borrow)]
    output: Option<Object<Output<'a>>>,
}

/// `output`에서 읽는 항목. 모양이 달라도 여기서는 실패하지 않는다. 어느 항목이 틀렸는지
/// 알려 주고, 종목이 없는 응답을 먼저 알아보기 위해서다. 문자열은 본문에서 빌려 온다.
#[derive(Deserialize)]
struct Output<'a> {
    #[serde(borrow)]
    stck_shrn_iscd: Option<Text<'a>>,
    #[serde(borrow)]
    stck_prpr: Option<Text<'a>>,
    #[serde(borrow)]
    prdy_vrss: Option<Text<'a>>,
    #[serde(borrow)]
    prdy_ctrt: Option<Text<'a>>,
    #[serde(borrow)]
    stck_oprc: Option<Text<'a>>,
    #[serde(borrow)]
    stck_hgpr: Option<Text<'a>>,
    #[serde(borrow)]
    stck_lwpr: Option<Text<'a>>,
    #[serde(borrow)]
    stck_sdpr: Option<Text<'a>>,
    #[serde(borrow)]
    stck_mxpr: Option<Text<'a>>,
    #[serde(borrow)]
    stck_llam: Option<Text<'a>>,
    #[serde(borrow)]
    acml_vol: Option<Text<'a>>,
    #[serde(borrow)]
    acml_tr_pbmn: Option<Text<'a>>,
}

impl Wire<'_> {
    fn into_quote(self, symbol: Symbol, source: QuoteSource) -> Result<Quote> {
        let output = match self.output {
            Some(Object::Present(output)) => Some(output),
            Some(Object::NotObject) | None => None,
        };
        let Some(output) = output else {
            return Err(Error::new(
                ErrorKind::Decode,
                "현재가 응답에 output 객체가 없습니다",
            ));
        };

        // 없는 종목에도 성공으로 응답하며, 종목 코드 항목만 빠진다. 다른 항목보다 먼저 본다.
        match output.stck_shrn_iscd.as_ref().and_then(Text::as_str) {
            None | Some("") => {
                return Err(Error::new(
                    ErrorKind::NotFound,
                    "그런 종목이 없거나, 고른 거래소에서 거래되지 않는 종목입니다",
                ));
            }
            Some(code) if code != symbol.code() => {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "현재가 응답이 요청한 종목의 것이 아닙니다",
                ));
            }
            Some(_) => {}
        }

        Ok(Quote {
            symbol,
            source,
            price: field("stck_prpr", &output.stck_prpr)?,
            change: field("prdy_vrss", &output.prdy_vrss)?,
            change_rate: field("prdy_ctrt", &output.prdy_ctrt)?,
            open: field("stck_oprc", &output.stck_oprc)?,
            high: field("stck_hgpr", &output.stck_hgpr)?,
            low: field("stck_lwpr", &output.stck_lwpr)?,
            base_price: field("stck_sdpr", &output.stck_sdpr)?,
            upper_limit: field("stck_mxpr", &output.stck_mxpr)?,
            lower_limit: field("stck_llam", &output.stck_llam)?,
            volume: field("acml_vol", &output.acml_vol)?,
            turnover: field("acml_tr_pbmn", &output.acml_tr_pbmn)?,
        })
    }
}

/// 항목 하나를 십진 타입으로 바꾼다. 오류에는 항목의 이름만 넣는다.
fn field<T: FromStr>(name: &'static str, value: &Option<Text<'_>>) -> Result<T> {
    value
        .as_ref()
        .and_then(Text::as_str)
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Decode,
                format!("현재가 응답의 {name} 항목이 없거나 해석할 수 없습니다"),
            )
        })
}

#[cfg(test)]
mod tests;
