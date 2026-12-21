//! 잔고와 보유 종목 조회 (`docs/spec/kis-portfolio.md`).

use std::str::FromStr;

use hoga_core::{
    AccountId, Amount, Error, ErrorKind, Mode, Percent, Price, Quantity, Result, Symbol,
};
use serde::Deserialize;

use crate::client::Kis;
use crate::environment::Site;
use crate::http::{Query, Request};
use crate::wire::{Object, Text};

const PATH: &str = "/uapi/domestic-stock/v1/trading/inquire-balance";

/// 받는 쪽의 수의 상한 (KIS-PORTFOLIO-6).
const MAX_PAGES: usize = 100;

/// 한 계좌의 잔고와 보유 종목.
///
/// 보유 종목이 한 쪽(모의투자 20개, 실전 50개)을 넘지 않으면 한 응답에서 온 값이라 같은
/// 시점의 것이다. 넘으면 쪽마다 따로 요청하므로 그사이의 체결이 섞일 수 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Portfolio {
    /// 조회한 계좌. 출력에는 뒤 네 자리만 보인다.
    pub account: AccountId,
    /// 현금과 평가 금액.
    pub balance: Balance,
    /// 보유 종목. 증권사가 준 순서다. 당일 모두 판 종목이 수량 0으로 들어 있을 수 있다.
    pub positions: Vec<Position>,
}

/// 계좌의 현금과 평가 금액.
///
/// 값은 한국투자증권이 보낸 그대로다. 항목들 사이의 관계를 hoga는 검사하지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Balance {
    /// 예수금.
    pub deposit: Amount,
    /// 보유 종목의 매입 금액 합계.
    pub purchase_amount: Amount,
    /// 보유 종목의 평가 금액 합계.
    pub valuation: Amount,
    /// 보유 종목의 평가 손익 합계. 손실이면 음수다.
    pub profit_loss: Amount,
    /// 총평가금액. 현금과 보유 종목을 합쳐 평가한 금액이다.
    pub total_valuation: Amount,
    /// 순자산.
    pub net_assets: Amount,
}

/// 보유 종목 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Position {
    /// 종목.
    pub symbol: Symbol,
    /// 종목 이름.
    pub name: String,
    /// 보유 수량.
    pub quantity: Quantity,
    /// 지금 주문(매도)할 수 있는 수량.
    pub orderable_quantity: Quantity,
    /// 매입 평균 가격.
    pub average_price: Price,
    /// 매입 금액.
    pub purchase_amount: Amount,
    /// 현재가.
    pub price: Price,
    /// 평가 금액.
    pub valuation: Amount,
    /// 평가 손익. 손실이면 음수다.
    pub profit_loss: Amount,
    /// 평가 손익률. `3.91`은 3.91%다.
    pub profit_loss_rate: Percent,
}

impl<M: Mode> Kis<M> {
    /// 계좌의 잔고와 보유 종목을 조회한다.
    ///
    /// 계좌번호는 종합계좌번호 8자와 상품 코드 2자를 합친 10자다. 종합 계좌의 상품
    /// 코드는 `01`이다.
    ///
    /// ```no_run
    /// use hoga_kis::{AccountId, Kis};
    ///
    /// # async fn example() -> hoga_kis::Result<()> {
    /// let kis = Kis::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    ///
    /// let account = AccountId::new("12345678-01")?;
    /// let portfolio = kis.portfolio(&account).await?;
    /// println!("{account} 예수금 {}", portfolio.balance.deposit);
    /// for position in &portfolio.positions {
    ///     println!("{} {}주 ({}%)", position.name, position.quantity, position.profit_loss_rate);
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
    pub async fn portfolio(&self, account: &AccountId) -> Result<Portfolio> {
        let (number, product) = split(account)?;
        let tr_id = tr_id(Site::of::<M::Environment>());

        let mut balance = None;
        let mut positions = Vec::new();
        let mut next: Option<Continuation> = None;
        for _ in 0..MAX_PAGES {
            let request = request(tr_id, number, product, next.take());
            let raw = self.query(request).await?;
            let page = raw.decode::<Wire<'_>>()?;
            page.collect(&mut balance, &mut positions)?;
            if !raw.has_next_page() {
                let balance = balance.ok_or_else(|| {
                    Error::new(ErrorKind::Decode, "잔고 응답에 output2 항목이 없습니다")
                })?;
                return Ok(Portfolio {
                    account: account.clone(),
                    balance,
                    positions,
                });
            }
            next = Some(page.continuation()?);
        }
        Err(Error::new(
            ErrorKind::Decode,
            format!("잔고 응답이 {MAX_PAGES}쪽을 넘어도 끝나지 않습니다"),
        ))
    }
}

/// 계좌번호를 종합계좌번호 8자와 상품 코드 2자로 나눈다 (KIS-PORTFOLIO-2).
pub(crate) fn split(account: &AccountId) -> Result<(&str, &str)> {
    let digits = account.expose();
    match (digits.len(), digits.split_at_checked(8)) {
        (10, Some(parts)) => Ok(parts),
        _ => Err(Error::new(
            ErrorKind::InvalidRequest,
            "한국투자증권의 계좌번호는 종합계좌번호 8자와 상품 코드 2자를 합친 숫자 10자여야 합니다 (종합 계좌의 상품 코드는 01)",
        )),
    }
}

const fn tr_id(site: Site) -> &'static str {
    match site {
        Site::Paper => "VTTC8434R",
        Site::Live => "TTTC8434R",
    }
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
        .param("AFHR_FLPR_YN", "N")
        .param("OFL_YN", "")
        .param("INQR_DVSN", "02")
        .param("UNPR_DVSN", "01")
        .param("FUND_STTL_ICLD_YN", "N")
        .param("FNCG_AMT_AUTO_RDPT_YN", "N")
        .param("PRCS_DVSN", "00")
        .param("CTX_AREA_FK100", fk100)
        .param("CTX_AREA_NK100", nk100)
}

/// 응답의 본문. 판정에 쓰는 항목(`rt_cd` 등)은 HTTP 계층이 이미 보았다.
///
/// 모양이 달라도 여기서는 실패하지 않는다. 어느 항목이 틀렸는지 알려 주기 위해서다.
/// 문자열은 본문에서 빌려 온다.
#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(borrow)]
    output1: Option<Vec<Object<Holding<'a>>>>,
    #[serde(borrow)]
    output2: Option<Vec<Object<Summary<'a>>>>,
    #[serde(borrow)]
    ctx_area_fk100: Option<Text<'a>>,
    #[serde(borrow)]
    ctx_area_nk100: Option<Text<'a>>,
}

#[derive(Deserialize)]
struct Holding<'a> {
    #[serde(borrow)]
    pdno: Option<Text<'a>>,
    #[serde(borrow)]
    prdt_name: Option<Text<'a>>,
    #[serde(borrow)]
    hldg_qty: Option<Text<'a>>,
    #[serde(borrow)]
    ord_psbl_qty: Option<Text<'a>>,
    #[serde(borrow)]
    pchs_avg_pric: Option<Text<'a>>,
    #[serde(borrow)]
    pchs_amt: Option<Text<'a>>,
    #[serde(borrow)]
    prpr: Option<Text<'a>>,
    #[serde(borrow)]
    evlu_amt: Option<Text<'a>>,
    #[serde(borrow)]
    evlu_pfls_amt: Option<Text<'a>>,
    #[serde(borrow)]
    evlu_pfls_rt: Option<Text<'a>>,
}

#[derive(Deserialize)]
struct Summary<'a> {
    #[serde(borrow)]
    dnca_tot_amt: Option<Text<'a>>,
    #[serde(borrow)]
    pchs_amt_smtl_amt: Option<Text<'a>>,
    #[serde(borrow)]
    evlu_amt_smtl_amt: Option<Text<'a>>,
    #[serde(borrow)]
    evlu_pfls_smtl_amt: Option<Text<'a>>,
    #[serde(borrow)]
    tot_evlu_amt: Option<Text<'a>>,
    #[serde(borrow)]
    nass_amt: Option<Text<'a>>,
}

impl Wire<'_> {
    /// 이 쪽의 보유 종목을 더하고, 잔고를 아직 얻지 못했으면 이 쪽에서 읽는다.
    fn collect(&self, balance: &mut Option<Balance>, positions: &mut Vec<Position>) -> Result<()> {
        if let Some(holdings) = &self.output1 {
            positions.reserve(holdings.len());
            for holding in holdings {
                let Object::Present(holding) = holding else {
                    return Err(Error::new(
                        ErrorKind::Decode,
                        "잔고 응답의 output1에 객체가 아닌 항목이 있습니다",
                    ));
                };
                positions.push(holding.to_position()?);
            }
        }
        if balance.is_none()
            && let Some(first) = self.output2.as_ref().and_then(|items| items.first())
        {
            let Object::Present(summary) = first else {
                return Err(Error::new(
                    ErrorKind::Decode,
                    "잔고 응답의 output2에 객체가 아닌 항목이 있습니다",
                ));
            };
            *balance = Some(summary.to_balance()?);
        }
        Ok(())
    }

    /// 다음 쪽의 위치 (KIS-PORTFOLIO-5).
    fn continuation(&self) -> Result<Continuation> {
        let value = |name: &'static str, text: &Option<Text<'_>>| {
            text.as_ref()
                .and_then(Text::as_str)
                .map(str::to_owned)
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::Decode,
                        format!("다음 쪽이 있다는 잔고 응답에 {name} 항목이 없습니다"),
                    )
                })
        };
        Ok(Continuation {
            fk100: value("ctx_area_fk100", &self.ctx_area_fk100)?,
            nk100: value("ctx_area_nk100", &self.ctx_area_nk100)?,
        })
    }
}

impl Holding<'_> {
    fn to_position(&self) -> Result<Position> {
        let symbol = text("pdno", &self.pdno)
            .and_then(|code| Symbol::kr(code).map_err(|_| unreadable("pdno")))?;
        Ok(Position {
            symbol,
            name: text("prdt_name", &self.prdt_name)?.trim().to_owned(),
            quantity: field("hldg_qty", &self.hldg_qty)?,
            orderable_quantity: field("ord_psbl_qty", &self.ord_psbl_qty)?,
            average_price: field("pchs_avg_pric", &self.pchs_avg_pric)?,
            purchase_amount: field("pchs_amt", &self.pchs_amt)?,
            price: field("prpr", &self.prpr)?,
            valuation: field("evlu_amt", &self.evlu_amt)?,
            profit_loss: field("evlu_pfls_amt", &self.evlu_pfls_amt)?,
            profit_loss_rate: field("evlu_pfls_rt", &self.evlu_pfls_rt)?,
        })
    }
}

impl Summary<'_> {
    fn to_balance(&self) -> Result<Balance> {
        Ok(Balance {
            deposit: field("dnca_tot_amt", &self.dnca_tot_amt)?,
            purchase_amount: field("pchs_amt_smtl_amt", &self.pchs_amt_smtl_amt)?,
            valuation: field("evlu_amt_smtl_amt", &self.evlu_amt_smtl_amt)?,
            profit_loss: field("evlu_pfls_smtl_amt", &self.evlu_pfls_smtl_amt)?,
            total_valuation: field("tot_evlu_amt", &self.tot_evlu_amt)?,
            net_assets: field("nass_amt", &self.nass_amt)?,
        })
    }
}

/// 문자열 항목 하나. 오류에는 항목의 이름만 넣는다 (KIS-PORTFOLIO-12).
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
        format!("잔고 응답의 {name} 항목이 없거나 해석할 수 없습니다"),
    )
}

#[cfg(test)]
mod tests;
