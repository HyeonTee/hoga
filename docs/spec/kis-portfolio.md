# 한국투자증권 잔고와 보유 종목 조회

- 상태: 초안
- 관련 ADR: ADR-0002, ADR-0003, ADR-0005, ADR-0010, ADR-0011
- 관련 명세: [core-types](core-types.md), [kis-http](kis-http.md), [kis-client](kis-client.md)
- 증권사 사실: [docs/brokers/kis.md](../brokers/kis.md)의 "잔고 조회"

## 요구 사항별 상태

| 상태 | 요구 사항 |
|---|---|
| 구현됨 | KIS-PORTFOLIO-1~8, 10~17, 20~22 |
| 구현 전 | 주문 가능 금액 조회, 주문 내역과 체결 내역 조회, 한국투자증권 전용 상세(응답의 나머지 항목) |

## 범위

다루는 것:

- 국내 주식 계좌 하나의 잔고(현금과 평가 금액)와 보유 종목을 한 번에 조회

다루지 않는 것:

- 주문 가능 금액, 주문 내역, 체결 내역. 각각의 명세에서 다룹니다.
- 응답의 나머지 항목(전일·금일 매매 금액, 대출, 대주, 증거금률 등). 한국투자증권 전용 조회로 따로 둡니다.
- 해외 주식, 선물옵션, 연금 계좌의 전용 조회.

한국투자증권은 잔고와 보유 종목을 한 응답에 함께 줍니다. 둘을 따로 조회하면 요청이 두 번 나가고 두 값의 시점이 달라지므로, 한 번에 받아 한 값으로 돌려줍니다.

ADR-0002에 따라 `Portfolio`, `Balance`, `Position`은 지금 `hoga-kis`에 있습니다. 두 번째 증권사를 구현한 뒤 겹치는 부분을 `hoga-core`로 올립니다.

## 공개 API

```rust
impl<M: Mode> Kis<M> {
    /// 계좌의 잔고와 보유 종목.
    pub async fn portfolio(&self, account: &AccountId) -> Result<Portfolio>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Portfolio {
    pub account: AccountId,
    pub balance: Balance,
    pub positions: Vec<Position>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Balance {
    pub deposit: Amount,          // 예수금
    pub purchase_amount: Amount,  // 보유 종목의 매입 금액 합계
    pub valuation: Amount,        // 보유 종목의 평가 금액 합계
    pub profit_loss: Amount,      // 보유 종목의 평가 손익 합계
    pub total_valuation: Amount,  // 총평가금액
    pub net_assets: Amount,       // 순자산
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Position {
    pub symbol: Symbol,
    pub name: String,
    pub quantity: Quantity,           // 보유 수량
    pub orderable_quantity: Quantity, // 주문 가능 수량
    pub average_price: Price,         // 매입 평균 가격
    pub purchase_amount: Amount,      // 매입 금액
    pub price: Price,                 // 현재가
    pub valuation: Amount,            // 평가 금액
    pub profit_loss: Amount,          // 평가 손익
    pub profit_loss_rate: Percent,    // 평가 손익률
}
```

계좌는 클라이언트가 아니라 호출마다 정합니다. 한 클라이언트로 같은 키에 묶인 여러 계좌를 다룹니다.

## 요구 사항

### 요청

- **KIS-PORTFOLIO-1**: `portfolio`는 모든 모드의 클라이언트에 있다. 조회 전용 클라이언트도 자기 계좌를 볼 수 있다(ADR-0003).
- **KIS-PORTFOLIO-2**: 계좌번호는 숫자 10자(종합계좌번호 8자와 상품 코드 2자)여야 한다. 아니면 요청을 보내지 않고 `InvalidRequest` 오류를 돌려준다. 상품 코드를 hoga가 대신 채우지 않는다. 오류에는 계좌번호가 들어가지 않는다.
- **KIS-PORTFOLIO-3**: 요청은 `GET /uapi/domestic-stock/v1/trading/inquire-balance`다. `tr_id`는 모의투자에서 `VTTC8434R`, 실전에서 `TTTC8434R`이며 클라이언트의 모드에서 정해진다. 쿼리는 다음과 같다.

  | 이름 | 값 | 뜻 |
  |---|---|---|
  | `CANO` | 계좌번호의 앞 8자 | 종합계좌번호 |
  | `ACNT_PRDT_CD` | 계좌번호의 뒤 2자 | 상품 코드 |
  | `AFHR_FLPR_YN` | `N` | 시간외 단일가가 아닌 기본 가격 |
  | `OFL_YN` | 빈 값 | |
  | `INQR_DVSN` | `02` | 종목별 |
  | `UNPR_DVSN` | `01` | |
  | `FUND_STTL_ICLD_YN` | `N` | 펀드 결제분 제외 |
  | `FNCG_AMT_AUTO_RDPT_YN` | `N` | |
  | `PRCS_DVSN` | `00` | 전일 매매 포함 |
  | `CTX_AREA_FK100`, `CTX_AREA_NK100` | 첫 쪽은 빈 값 | 연속 조회의 위치 |

- **KIS-PORTFOLIO-4**: 요청은 조회다. 호출 제한기를 거치고 설정한 정책에 따라 재시도한다(kis-http). 쪽마다 따로 조회다.
- **KIS-PORTFOLIO-5**: 응답의 `tr_cont` 헤더가 `M`이나 `F`이면 다음 쪽이 있다. 다음 쪽은 요청 헤더 `tr_cont`를 `N`으로 두고, 응답 본문의 `ctx_area_fk100`과 `ctx_area_nk100`을 받은 그대로 쿼리에 넣어 요청한다(KIS-HTTP-39). 그 밖의 값이거나 헤더가 없으면 마지막 쪽이다.
- **KIS-PORTFOLIO-6**: 100쪽을 받고도 다음 쪽이 있으면 `Decode` 오류다. 증권사가 끝을 알리지 않아도 끝없이 요청하지 않는다. 다음 쪽이 있다는 응답에 위치 값이 없어도 `Decode` 오류다.
- **KIS-PORTFOLIO-7**: `portfolio`의 future는 `Send`다. 중간에 버려도 클라이언트의 상태가 깨지지 않는다.
- **KIS-PORTFOLIO-8**: 계좌번호는 쿼리 문자열로만 나간다. `tracing`과 오류에는 들어가지 않는다(KIS-HTTP-60~62).

### 응답

- **KIS-PORTFOLIO-10**: 잔고는 응답의 `output2` 배열의 첫 항목에서 읽는다. 여러 쪽이면 `output2`에 항목이 있는 첫 쪽의 것을 쓴다. 어느 쪽에도 없으면 `Decode` 오류다.

  | `Balance`의 항목 | 응답의 항목 | 타입 |
  |---|---|---|
  | `deposit` | `dnca_tot_amt` | `Amount` |
  | `purchase_amount` | `pchs_amt_smtl_amt` | `Amount` |
  | `valuation` | `evlu_amt_smtl_amt` | `Amount` |
  | `profit_loss` | `evlu_pfls_smtl_amt` | `Amount` |
  | `total_valuation` | `tot_evlu_amt` | `Amount` |
  | `net_assets` | `nass_amt` | `Amount` |

- **KIS-PORTFOLIO-11**: 보유 종목은 모든 쪽의 `output1` 배열을 받은 순서대로 이은 것이다. `output1`이 없거나 비어 있으면 보유 종목이 없는 것이다.

  | `Position`의 항목 | 응답의 항목 | 타입 |
  |---|---|---|
  | `symbol` | `pdno` | `Symbol` (한국 시장) |
  | `name` | `prdt_name` | `String` |
  | `quantity` | `hldg_qty` | `Quantity` |
  | `orderable_quantity` | `ord_psbl_qty` | `Quantity` |
  | `average_price` | `pchs_avg_pric` | `Price` |
  | `purchase_amount` | `pchs_amt` | `Amount` |
  | `price` | `prpr` | `Price` |
  | `valuation` | `evlu_amt` | `Amount` |
  | `profit_loss` | `evlu_pfls_amt` | `Amount` |
  | `profit_loss_rate` | `evlu_pfls_rt` | `Percent` |

- **KIS-PORTFOLIO-12**: 위 표의 항목이 없거나, 문자열이 아니거나, 그 타입으로 해석할 수 없으면 `Decode` 오류다. 오류에는 항목의 이름만 담고 값은 담지 않는다. 일부만 채운 결과를 돌려주지 않는다.
- **KIS-PORTFOLIO-13**: 숫자는 부동소수점을 거치지 않고 십진 타입으로 바꾼다(ADR-0005).
- **KIS-PORTFOLIO-14**: 보유 수량이 0인 항목도 그대로 돌려준다. 한국투자증권은 당일 전량 매도한 종목을 수량 0으로 며칠 더 보여 준다. 거르는 것은 호출한 쪽의 선택이다.
- **KIS-PORTFOLIO-15**: 표에 없는 항목과 모르는 항목은 무시한다. 항목이 늘어도 실패하지 않는다.
- **KIS-PORTFOLIO-16**: `Portfolio`의 `account`는 요청한 계좌다. 응답에는 계좌번호가 없다.
- **KIS-PORTFOLIO-17**: 종목 이름은 받은 그대로 담되 앞뒤 공백은 뗀다.

### 타입

- **KIS-PORTFOLIO-20**: `Portfolio`, `Balance`, `Position`은 `Clone`, `Debug`, `PartialEq`, `Eq`이고 `#[non_exhaustive]`다.
- **KIS-PORTFOLIO-21**: `Portfolio`의 `Debug` 출력에는 계좌번호의 뒤 네 자리만 나온다(CORE-TYPE-42). 금액과 수량은 가리지 않는다. 그 값을 기록할지는 `Portfolio`를 가진 쪽이 정한다.
- **KIS-PORTFOLIO-22**: hoga는 `Portfolio`의 내용을 `tracing`에 남기지 않는다(ADR-0011).

## 오류

| 상황 | 분류 |
|---|---|
| 계좌번호가 숫자 10자가 아님 | `InvalidRequest` (요청을 보내지 않음) |
| 증권사가 계좌번호를 받아들이지 않음 (`OPSQ2000`) | `InvalidRequest` |
| 필수 쿼리 항목이 빠짐 (`OPSQ2001`) | `InvalidRequest` |
| 응답의 모양이 예상과 다름, 쪽이 끝나지 않음 | `Decode` |
| 그 밖 | kis-http와 kis-auth의 분류 |

## 경계 조건

- **쪽 사이의 시점**: 보유 종목이 한 쪽을 넘으면(모의투자 20개, 실전 50개) 쪽마다 따로 요청합니다. 그 사이에 체결이 있으면 쪽들이 서로 다른 시점의 값일 수 있습니다. 모의투자에서는 쪽 사이에 호출 간격 1초가 들어갑니다.
- **쪽을 받다 실패한 경우**: 어느 쪽이든 실패하면 전체가 실패합니다. 받은 쪽만 돌려주지 않습니다.
- **상품 코드**: 모의투자 서버는 상품 코드를 `99`로 보내도 같은 응답을 줍니다. 실전에서도 그런지는 모릅니다. hoga는 상품 코드를 검사하거나 채우지 않고 받은 대로 보냅니다.
- **주식이 아닌 상품**: 종목 코드가 `Symbol`의 형식(숫자와 영문 대문자 12자 이하)에 맞지 않는 보유 상품이 있으면 `Decode` 오류입니다. 그런 상품이 실제로 오는지는 확인하지 못했습니다.
- **손익률의 단위**: `profit_loss_rate`는 백분율입니다(`Percent`).

## 검증 방법

루프백의 가짜 서버로 확인합니다. 잔고(`output2`)의 응답 자료는 모의투자에서 받은 응답에서 항목의 이름과 값의 형태만 남긴 것입니다. 보유 종목(`output1`)의 자료는 공식 예제의 항목 이름으로 지어낸 것이며, 값의 형태가 2026-12-21에 모의투자에서 받은 응답(보유 종목 1개)과 같은 것을 확인했습니다.

## 열린 질문

- 잔고 조회의 연속 조회가 공식 예제대로 동작하는지. 보유 종목이 20개를 넘는 계좌가 있어야 확인할 수 있습니다. 같은 방식의 연속 조회는 당일 주문 조회에서 확인했습니다([증권사 사실](../brokers/kis.md)).
- `dnca_tot_amt`(예수금총금액)가 주문에 쓸 수 있는 금액과 어떻게 다른지. 주문 가능 금액 조회를 구현할 때 확인합니다.
- 실전 환경에서 응답이 같은지. 실전 키로 확인합니다.
