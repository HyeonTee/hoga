//! 호가창 조회 (`docs/spec/kis-order-book.md`).

use std::fmt;
use std::marker::PhantomData;
use std::str::FromStr;

use hoga_core::{Error, ErrorKind, Mode, Price, Quantity, QuoteSource, Result, Symbol, Venue};
use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};

use crate::client::Kis;
use crate::http::Request;
use crate::quote::division;
use crate::wire::{Object, Text};

const PATH: &str = "/uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn";
const TR_ID: &str = "FHKST01010200";

/// 한국투자증권이 한쪽에 주는 호가의 단계 수.
const DEPTH: usize = 10;
/// 단계의 번호를 항목 이름에 적는 표기. `askp1`부터 `askp10`까지다.
const LEVEL_NUMBERS: [&str; DEPTH] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"];

/// 한 종목의 호가창. 매도와 매수 주문이 가격별로 쌓인 표다.
///
/// 값은 한국투자증권이 보낸 그대로다. 매도와 매수의 가격이 엇갈리지 않는지 hoga는
/// 검사하지 않는다. 동시호가 시간에는 매수 가격이 매도 가격보다 높거나 같을 수 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrderBook {
    /// 조회한 종목.
    pub symbol: Symbol,
    /// 조회한 범위. 한 거래소이거나 통합이다.
    pub source: QuoteSource,
    /// 매도 호가. 가장 낮은 가격(최우선 매도 호가)부터 최대 10단계다.
    pub asks: Vec<Level>,
    /// 매수 호가. 가장 높은 가격(최우선 매수 호가)부터 최대 10단계다.
    pub bids: Vec<Level>,
    /// 매도 잔량의 합. 한국투자증권이 준 값이며 `asks`의 합과 같은지 검사하지 않는다.
    pub total_ask_quantity: Quantity,
    /// 매수 잔량의 합. 한국투자증권이 준 값이며 `bids`의 합과 같은지 검사하지 않는다.
    pub total_bid_quantity: Quantity,
}

/// 호가창의 한 줄. 한 가격에 쌓인 주문의 수량이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Level {
    /// 가격.
    pub price: Price,
    /// 그 가격에 쌓인 잔량.
    pub quantity: Quantity,
}

impl<M: Mode> Kis<M> {
    /// 한국거래소의 호가창을 조회한다.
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
    /// let book = kis.order_book(samsung).await?;
    /// if let (Some(ask), Some(bid)) = (book.asks.first(), book.bids.first()) {
    ///     println!("매도 {} ({}주) / 매수 {} ({}주)", ask.price, ask.quantity, bid.price, bid.quantity);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`order_book_on`](Self::order_book_on)과 같다.
    pub async fn order_book(&self, symbol: Symbol) -> Result<OrderBook> {
        self.order_book_on(symbol, Venue::Krx).await
    }

    /// 고른 거래소의 호가창, 또는 두 거래소를 합친 호가창을 조회한다.
    ///
    /// ```no_run
    /// use hoga_kis::{Kis, QuoteSource, Symbol, Venue};
    ///
    /// # async fn example(kis: Kis) -> hoga_kis::Result<()> {
    /// let samsung = Symbol::kr("005930")?;
    ///
    /// let nxt = kis.order_book_on(samsung, Venue::Nxt).await?;
    /// let all = kis.order_book_on(samsung, QuoteSource::Consolidated).await?;
    /// println!("넥스트레이드 {}단계, 통합 {}단계", nxt.asks.len(), all.asks.len());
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
    pub async fn order_book_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
    ) -> Result<OrderBook> {
        let source = source.into();
        let request = Request::get(PATH, TR_ID)
            .param("FID_COND_MRKT_DIV_CODE", division(symbol, source)?)
            .param("FID_INPUT_ISCD", symbol.code());
        let raw = self.query(request).await?;
        raw.decode::<Wire<'_>>()?.into_order_book(symbol, source)
    }
}

/// 응답의 본문. 판정에 쓰는 항목(`rt_cd` 등)은 HTTP 계층이 이미 보았다.
#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(borrow)]
    output1: Option<Object<Levels<'a>>>,
    #[serde(borrow)]
    output2: Option<Object<Summary<'a>>>,
}

#[derive(Deserialize)]
struct Summary<'a> {
    #[serde(borrow)]
    stck_shrn_iscd: Option<Text<'a>>,
}

/// `output1`에서 읽는 항목. 단계마다 이름에 번호가 붙은 항목 마흔 개와 합계 둘이다.
///
/// 모양이 달라도 여기서는 실패하지 않는다. 문자열은 본문에서 빌려 온다.
struct Levels<'a> {
    ask_prices: [Option<Text<'a>>; DEPTH],
    ask_quantities: [Option<Text<'a>>; DEPTH],
    bid_prices: [Option<Text<'a>>; DEPTH],
    bid_quantities: [Option<Text<'a>>; DEPTH],
    total_ask_quantity: Option<Text<'a>>,
    total_bid_quantity: Option<Text<'a>>,
}

impl<'a> Levels<'a> {
    const fn empty() -> Self {
        Self {
            ask_prices: [const { None }; DEPTH],
            ask_quantities: [const { None }; DEPTH],
            bid_prices: [const { None }; DEPTH],
            bid_quantities: [const { None }; DEPTH],
            total_ask_quantity: None,
            total_bid_quantity: None,
        }
    }

    /// 그 이름의 항목이 들어갈 자리. 읽지 않는 항목이면 `None`이다.
    ///
    /// `askp_rsqn_icdc1`(잔량 증감)처럼 앞부분이 같은 다른 항목과 섞이지 않도록, 접두사
    /// 뒤가 정확히 단계 번호일 때만 받는다.
    fn slot(&mut self, name: &str) -> Option<&mut Option<Text<'a>>> {
        match name {
            "total_askp_rsqn" => return Some(&mut self.total_ask_quantity),
            "total_bidp_rsqn" => return Some(&mut self.total_bid_quantity),
            _ => {}
        }
        // 긴 접두사를 먼저 본다. `askp_rsqn1`은 `askp`로도 시작한다.
        let (column, number) = if let Some(number) = name.strip_prefix("askp_rsqn") {
            (&mut self.ask_quantities, number)
        } else if let Some(number) = name.strip_prefix("bidp_rsqn") {
            (&mut self.bid_quantities, number)
        } else if let Some(number) = name.strip_prefix("askp") {
            (&mut self.ask_prices, number)
        } else if let Some(number) = name.strip_prefix("bidp") {
            (&mut self.bid_prices, number)
        } else {
            return None;
        };
        let index = LEVEL_NUMBERS.iter().position(|known| *known == number)?;
        column.get_mut(index)
    }
}

impl<'de: 'a, 'a> Deserialize<'de> for Levels<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        deserializer.deserialize_map(LevelsVisitor(PhantomData))
    }
}

struct LevelsVisitor<'a>(PhantomData<&'a ()>);

impl<'de: 'a, 'a> Visitor<'de> for LevelsVisitor<'a> {
    type Value = Levels<'a>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON 객체")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Levels<'a>, A::Error> {
        let mut levels = Levels::empty();
        while let Some(name) = map.next_key::<Text<'a>>()? {
            match name.as_str().and_then(|name| levels.slot(name)) {
                Some(slot) => *slot = Some(map.next_value()?),
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(levels)
    }
}

impl Wire<'_> {
    fn into_order_book(self, symbol: Symbol, source: QuoteSource) -> Result<OrderBook> {
        let Some(Object::Present(summary)) = &self.output2 else {
            return Err(Error::new(
                ErrorKind::Decode,
                "호가창 응답에 output2 객체가 없습니다",
            ));
        };
        // 없는 종목에도 성공으로 응답하며, 종목 코드 항목이 빠지고 output1이 비어 온다.
        // 다른 항목보다 먼저 본다.
        match summary.stck_shrn_iscd.as_ref().and_then(Text::as_str) {
            None | Some("") => {
                return Err(Error::new(
                    ErrorKind::NotFound,
                    "그런 종목이 없거나, 고른 거래소에서 거래되지 않는 종목입니다",
                ));
            }
            Some(code) if code != symbol.code() => {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "호가창 응답이 요청한 종목의 것이 아닙니다",
                ));
            }
            Some(_) => {}
        }
        let Some(Object::Present(levels)) = &self.output1 else {
            return Err(Error::new(
                ErrorKind::Decode,
                "호가창 응답에 output1 객체가 없습니다",
            ));
        };

        Ok(OrderBook {
            symbol,
            source,
            asks: side("askp", &levels.ask_prices, &levels.ask_quantities)?,
            bids: side("bidp", &levels.bid_prices, &levels.bid_quantities)?,
            total_ask_quantity: field(&levels.total_ask_quantity)
                .ok_or_else(|| unreadable("total_askp_rsqn"))?,
            total_bid_quantity: field(&levels.total_bid_quantity)
                .ok_or_else(|| unreadable("total_bidp_rsqn"))?,
        })
    }
}

/// 한쪽의 호가를 1단계부터 읽는다. 가격이 0인 단계는 호가가 없는 것이라 담지 않는다.
fn side(
    prefix: &str,
    prices: &[Option<Text<'_>>; DEPTH],
    quantities: &[Option<Text<'_>>; DEPTH],
) -> Result<Vec<Level>> {
    let mut levels = Vec::with_capacity(DEPTH);
    for ((price, quantity), number) in prices.iter().zip(quantities).zip(LEVEL_NUMBERS) {
        let price: Price = field(price).ok_or_else(|| unreadable(&format!("{prefix}{number}")))?;
        let quantity =
            field(quantity).ok_or_else(|| unreadable(&format!("{prefix}_rsqn{number}")))?;
        if !price.as_decimal().is_zero() {
            levels.push(Level { price, quantity });
        }
    }
    Ok(levels)
}

/// 항목 하나를 십진 타입으로 바꾼다. 없거나 해석할 수 없으면 `None`이다.
fn field<T: FromStr>(value: &Option<Text<'_>>) -> Option<T> {
    value.as_ref().and_then(Text::as_str)?.parse().ok()
}

/// 오류에는 항목의 이름만 넣는다. 값은 넣지 않는다.
fn unreadable(name: &str) -> Error {
    Error::new(
        ErrorKind::Decode,
        format!("호가창 응답의 {name} 항목이 없거나 해석할 수 없습니다"),
    )
}

#[cfg(test)]
mod tests;
