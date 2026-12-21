//! 당일 주문 조회 (`docs/spec/kis-order.md`의 KIS-ORDER-50~59).

use std::str::FromStr;

use hoga_core::jiff::civil::DateTime;
use hoga_core::jiff::tz::Offset;
use hoga_core::jiff::{Timestamp, tz};
use hoga_core::{AccountId, Amount, Error, ErrorKind, Mode, Price, Quantity, Result, Symbol};
use serde::Deserialize;

use super::{Order, OrderRef, OrderType, Side, is_number, routing_of};
use crate::client::Kis;
use crate::environment::Site;
use crate::http::{Query, Request};
use crate::portfolio::split;
use crate::wire::{Object, Text};

const PATH: &str = "/uapi/domestic-stock/v1/trading/inquire-daily-ccld";

/// 받는 쪽의 수의 상한 (KIS-ORDER-52).
const MAX_PAGES: usize = 100;

/// 대조할 때 보낸 시각보다 얼마나 이른 주문까지 후보로 볼지 (KIS-ORDER-62). 이 프로그램의
/// 시계와 증권사의 시계가 어긋나는 만큼을 덮는다.
const CLOCK_MARGIN_SECONDS: i64 = 60;

/// 한국 시각. 서머타임이 없어 UTC와의 차이가 늘 9시간이다.
const KST: Offset = tz::offset(9);

/// 주문 내역의 한 줄이 무엇인지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OrderKind {
    /// 새로 낸 주문.
    New,
    /// 다른 주문의 정정. 정정은 새 주문번호를 받는다.
    Amend,
    /// 다른 주문의 취소.
    Cancel,
}

/// 주문 내역의 한 줄.
///
/// 정정과 취소도 저마다 한 줄이다. 그 줄의 [`original`](Self::original)이 대상이 된
/// 주문의 번호다. 정정되거나 취소된 주문의 줄은 남은 수량이 줄어 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrderRecord {
    /// 이 주문을 가리키는 값. 남은 수량이 있으면 그대로 [`Kis::amend`]와
    /// [`Kis::cancel`]에 쓸 수 있다.
    pub order: OrderRef,
    /// 새 주문인지, 정정인지, 취소인지.
    pub kind: OrderKind,
    /// 정정이나 취소의 대상이 된 주문의 번호. 새 주문이면 없다.
    pub original: Option<String>,
    /// 주문 시각.
    pub ordered_at: Timestamp,
    /// 종목.
    pub symbol: Symbol,
    /// 종목 이름.
    pub name: String,
    /// 매수인지 매도인지.
    pub side: Side,
    /// 주문 수량.
    pub quantity: Quantity,
    /// 주문 가격. 시장가 주문과 취소에는 없다.
    pub price: Option<Price>,
    /// 체결된 수량.
    pub filled_quantity: Quantity,
    /// 평균 체결 가격. 체결이 없으면 없다.
    pub average_fill_price: Option<Price>,
    /// 체결 금액.
    pub filled_amount: Amount,
    /// 남은 수량(미체결).
    pub remaining_quantity: Quantity,
    /// 취소가 확인된 수량.
    pub canceled_quantity: Quantity,
    /// 거부된 수량.
    pub rejected_quantity: Quantity,
}

impl<M: Mode> Kis<M> {
    /// 오늘 낸 주문을 조회한다.
    ///
    /// "오늘"은 한국 시각의 날짜다. 체결된 것과 체결되지 않은 것, 정정과 취소가 모두
    /// 들어 있고 최근 것이 먼저다. 주문 권한이 없는 클라이언트로도 볼 수 있다.
    ///
    /// ```no_run
    /// use hoga_kis::{AccountId, Kis, Quantity};
    ///
    /// # async fn example() -> hoga_kis::Result<()> {
    /// let kis = Kis::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    /// let account = AccountId::new("12345678-01")?;
    ///
    /// let nothing = Quantity::from(0_u32);
    /// for record in kis.orders(&account).await? {
    ///     if record.remaining_quantity > nothing {
    ///         println!("{} {}주 미체결", record.name, record.remaining_quantity);
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`]: 계좌번호가 숫자 10자가 아니거나(요청은 나가지
    ///   않는다), 한국투자증권이 그 계좌번호를 받아들이지 않는다.
    /// - [`ErrorKind::Decode`]: 응답의 모양이 예상과 다르다.
    /// - 그 밖에 요청이 실패한 이유. 통신 실패와 호출 제한은 설정한 정책에 따라 다시
    ///   시도한 뒤의 결과다.
    pub async fn orders(&self, account: &AccountId) -> Result<Vec<OrderRecord>> {
        let (number, product) = split(account)?;
        let tr_id = tr_id(Site::of::<M::Environment>());
        let today = date_of(Timestamp::now());

        let mut records = Vec::new();
        let mut next: Option<Continuation> = None;
        for _ in 0..MAX_PAGES {
            let request = request(tr_id, number, product, &today, next.take());
            let raw = self.query(request).await?;
            let page = raw.decode::<Wire<'_>>()?;
            page.collect(account, &mut records)?;
            if !raw.has_next_page() {
                return Ok(records);
            }
            next = Some(page.continuation()?);
        }
        Err(Error::new(
            ErrorKind::Decode,
            format!("주문 내역 응답이 {MAX_PAGES}쪽을 넘어도 끝나지 않습니다"),
        ))
    }

    /// 오늘 낸 주문 가운데 그 주문과 조건이 같은 것을 찾는다.
    ///
    /// 결과를 알 수 없는 주문([`ErrorKind::OrderOutcomeUnknown`])이 접수됐는지 확인하는
    /// 데 쓴다. `since`에는 [`Error::order_sent_at`]을 넘긴다. 종목, 방향, 수량, 주문
    /// 유형과 가격이 같고 `since` 무렵부터 접수된 새 주문을 돌려준다.
    ///
    /// 돌려주는 것은 후보다. 주문에는 보낸 쪽이 붙이는 식별자가 없어서, 같은 조건의
    /// 주문을 여럿 냈다면 어느 것이 그 주문인지 hoga는 가릴 수 없다.
    ///
    /// - 비어 있으면 그 주문은 접수되지 않았거나 아직 내역에 나타나지 않았다. 조금 뒤에
    ///   다시 확인한다.
    /// - 하나면 그 주문일 가능성이 높다.
    /// - 여럿이면 호출한 쪽이 가려야 한다.
    ///
    /// ```no_run
    /// use hoga_kis::{AccountId, ErrorKind, Kis, Order, Paper};
    ///
    /// # async fn example(kis: &Kis<Paper>, account: &AccountId, order: &Order) -> hoga_kis::Result<()> {
    /// match kis.place(account, order).await {
    ///     Err(error) if error.kind() == ErrorKind::OrderOutcomeUnknown => {
    ///         let since = error.order_sent_at().unwrap_or_else(hoga_kis::jiff::Timestamp::now);
    ///         for candidate in kis.find_orders(account, order, since).await? {
    ///             println!("접수된 것으로 보임: {}", candidate.order.number());
    ///         }
    ///     }
    ///     other => drop(other?),
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Kis::orders`]와 같다.
    pub async fn find_orders(
        &self,
        account: &AccountId,
        order: &Order,
        since: Timestamp,
    ) -> Result<Vec<OrderRecord>> {
        let mut records = self.orders(account).await?;
        records.retain(|record| record.could_be(order, since));
        Ok(records)
    }
}

impl OrderRecord {
    /// 이 줄이 `since` 무렵에 보낸 그 주문일 수 있는지 (KIS-ORDER-61, 62).
    fn could_be(&self, order: &Order, since: Timestamp) -> bool {
        let price = match order.order_type {
            OrderType::Limit(price) => Some(price),
            OrderType::Market => None,
        };
        self.kind == OrderKind::New
            && self.symbol == order.symbol
            && self.side == order.side
            && self.quantity == order.quantity
            && self.price == price
            && self.ordered_at.as_second() >= since.as_second().saturating_sub(CLOCK_MARGIN_SECONDS)
    }
}

const fn tr_id(site: Site) -> &'static str {
    match site {
        Site::Paper => "VTTC0081R",
        Site::Live => "TTTC0081R",
    }
}

/// 그 시각의 한국 날짜를 `YYYYMMDD`로 적는다 (KIS-ORDER-50).
fn date_of(now: Timestamp) -> String {
    let date = KST.to_datetime(now).date();
    format!("{:04}{:02}{:02}", date.year(), date.month(), date.day())
}

/// 다음 쪽의 위치. 응답이 준 값을 그대로 돌려보낸다.
struct Continuation {
    fk100: String,
    nk100: String,
}

fn request(
    tr_id: &'static str,
    number: &str,
    product: &str,
    today: &str,
    next: Option<Continuation>,
) -> Request<Query> {
    let (request, fk100, nk100) = match next {
        Some(next) => (
            Request::get(PATH, tr_id).next_page(),
            next.fk100,
            next.nk100,
        ),
        None => (Request::get(PATH, tr_id), String::new(), String::new()),
    };
    request
        .param("CANO", number)
        .param("ACNT_PRDT_CD", product)
        .param("INQR_STRT_DT", today)
        .param("INQR_END_DT", today)
        .param("SLL_BUY_DVSN_CD", "00")
        .param("PDNO", "")
        .param("CCLD_DVSN", "00")
        .param("INQR_DVSN", "00")
        .param("INQR_DVSN_3", "00")
        .param("ORD_GNO_BRNO", "")
        .param("ODNO", "")
        .param("INQR_DVSN_1", "")
        .param("CTX_AREA_FK100", fk100)
        .param("CTX_AREA_NK100", nk100)
}

/// 응답의 본문. 모양이 달라도 여기서는 실패하지 않는다. 어느 항목이 틀렸는지 알려 주기
/// 위해서다. 문자열은 본문에서 빌려 온다.
#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(borrow)]
    output1: Option<Vec<Object<Row<'a>>>>,
    #[serde(borrow)]
    ctx_area_fk100: Option<Text<'a>>,
    #[serde(borrow)]
    ctx_area_nk100: Option<Text<'a>>,
}

#[derive(Deserialize)]
struct Row<'a> {
    #[serde(borrow)]
    ord_dt: Option<Text<'a>>,
    #[serde(borrow)]
    ord_tmd: Option<Text<'a>>,
    #[serde(borrow)]
    ord_gno_brno: Option<Text<'a>>,
    #[serde(borrow)]
    odno: Option<Text<'a>>,
    #[serde(borrow)]
    orgn_odno: Option<Text<'a>>,
    #[serde(borrow)]
    excg_id_dvsn_cd: Option<Text<'a>>,
    #[serde(borrow)]
    cncl_yn: Option<Text<'a>>,
    #[serde(borrow)]
    pdno: Option<Text<'a>>,
    #[serde(borrow)]
    prdt_name: Option<Text<'a>>,
    #[serde(borrow)]
    sll_buy_dvsn_cd: Option<Text<'a>>,
    #[serde(borrow)]
    ord_qty: Option<Text<'a>>,
    #[serde(borrow)]
    ord_unpr: Option<Text<'a>>,
    #[serde(borrow)]
    tot_ccld_qty: Option<Text<'a>>,
    #[serde(borrow)]
    avg_prvs: Option<Text<'a>>,
    #[serde(borrow)]
    tot_ccld_amt: Option<Text<'a>>,
    #[serde(borrow)]
    rmn_qty: Option<Text<'a>>,
    #[serde(borrow)]
    cncl_cfrm_qty: Option<Text<'a>>,
    #[serde(borrow)]
    rjct_qty: Option<Text<'a>>,
}

impl Wire<'_> {
    fn collect(&self, account: &AccountId, records: &mut Vec<OrderRecord>) -> Result<()> {
        let Some(rows) = &self.output1 else {
            return Ok(());
        };
        records.reserve(rows.len());
        for row in rows {
            let Object::Present(row) = row else {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "주문 내역 응답의 output1에 객체가 아닌 항목이 있습니다",
                ));
            };
            records.push(row.to_record(account)?);
        }
        Ok(())
    }

    /// 다음 쪽의 위치 (KIS-ORDER-52).
    fn continuation(&self) -> Result<Continuation> {
        let value = |name: &'static str, text: &Option<Text<'_>>| {
            text.as_ref()
                .and_then(Text::as_str)
                .map(str::to_owned)
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::Decode,
                        format!("다음 쪽이 있다는 주문 내역 응답에 {name} 항목이 없습니다"),
                    )
                })
        };
        Ok(Continuation {
            fk100: value("ctx_area_fk100", &self.ctx_area_fk100)?,
            nk100: value("ctx_area_nk100", &self.ctx_area_nk100)?,
        })
    }
}

impl Row<'_> {
    fn to_record(&self, account: &AccountId) -> Result<OrderRecord> {
        let number = |name: &'static str, value: &Option<Text<'_>>| {
            text(name, value).and_then(|text| {
                if is_number(text) {
                    Ok(Box::<str>::from(text))
                } else {
                    Err(unreadable(name))
                }
            })
        };
        let order = OrderRef {
            account: account.clone(),
            branch: number("ord_gno_brno", &self.ord_gno_brno)?,
            number: number("odno", &self.odno)?,
            routing: routing_of(text("excg_id_dvsn_cd", &self.excg_id_dvsn_cd)?)
                .ok_or_else(|| unreadable("excg_id_dvsn_cd"))?,
        };
        // 원주문이 없으면 0으로만 채워져 온다.
        let original = Some(text("orgn_odno", &self.orgn_odno)?.trim())
            .filter(|number| number.bytes().any(|byte| byte != b'0'));
        let kind = match (text("cncl_yn", &self.cncl_yn)?, original) {
            ("Y", _) => OrderKind::Cancel,
            (_, Some(_)) => OrderKind::Amend,
            (_, None) => OrderKind::New,
        };
        let side = match text("sll_buy_dvsn_cd", &self.sll_buy_dvsn_cd)? {
            "01" => Side::Sell,
            "02" => Side::Buy,
            _ => return Err(unreadable("sll_buy_dvsn_cd")),
        };
        let symbol = text("pdno", &self.pdno)
            .and_then(|code| Symbol::kr(code).map_err(|_| unreadable("pdno")))?;
        Ok(OrderRecord {
            order,
            kind,
            original: original.map(str::to_owned),
            ordered_at: ordered_at(
                text("ord_dt", &self.ord_dt)?,
                text("ord_tmd", &self.ord_tmd)?,
            )?,
            symbol,
            name: text("prdt_name", &self.prdt_name)?.trim().to_owned(),
            side,
            quantity: field("ord_qty", &self.ord_qty)?,
            price: nonzero(field("ord_unpr", &self.ord_unpr)?),
            filled_quantity: field("tot_ccld_qty", &self.tot_ccld_qty)?,
            average_fill_price: nonzero(field("avg_prvs", &self.avg_prvs)?),
            filled_amount: field("tot_ccld_amt", &self.tot_ccld_amt)?,
            remaining_quantity: field("rmn_qty", &self.rmn_qty)?,
            canceled_quantity: field("cncl_cfrm_qty", &self.cncl_cfrm_qty)?,
            rejected_quantity: field("rjct_qty", &self.rjct_qty)?,
        })
    }
}

/// 가격이 0이면 없는 것으로 본다. 시장가 주문과 취소의 가격, 체결 전의 체결 가격이 0이다.
fn nonzero(price: Price) -> Option<Price> {
    (!price.as_decimal().is_zero()).then_some(price)
}

/// `YYYYMMDD`와 `HHMMSS`를 한국 시각으로 읽는다.
fn ordered_at(date: &str, time: &str) -> Result<Timestamp> {
    let digits = |text: &str, length: usize| {
        text.len() == length && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    let name = if digits(date, 8) { "ord_tmd" } else { "ord_dt" };
    if !digits(date, 8) || !digits(time, 6) {
        return Err(unreadable(name));
    }
    let part =
        |text: &str, from: usize, to: usize| -> Option<i8> { text.get(from..to)?.parse().ok() };
    let read = || -> Option<Timestamp> {
        let year: i16 = date.get(0..4)?.parse().ok()?;
        let datetime = DateTime::new(
            year,
            part(date, 4, 6)?,
            part(date, 6, 8)?,
            part(time, 0, 2)?,
            part(time, 2, 4)?,
            part(time, 4, 6)?,
            0,
        )
        .ok()?;
        KST.to_timestamp(datetime).ok()
    };
    // 자릿수는 맞는데 달력에 없는 값이면 어느 쪽이 틀렸는지 가리지 않는다.
    read().ok_or_else(|| unreadable("ord_dt, ord_tmd"))
}

/// 문자열 항목 하나. 오류에는 항목의 이름만 넣는다 (KIS-ORDER-56).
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
        format!("주문 내역 응답의 {name} 항목이 없거나 해석할 수 없습니다"),
    )
}

#[cfg(test)]
mod tests;
