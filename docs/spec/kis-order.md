# 한국투자증권 주문, 정정, 취소, 당일 주문 조회

- 상태: 초안
- 관련 ADR: ADR-0002, ADR-0003, ADR-0004, ADR-0006, ADR-0007, ADR-0010, ADR-0011, ADR-0015
- 관련 명세: [core-types](core-types.md), [core-mode](core-mode.md), [kis-http](kis-http.md), [kis-portfolio](kis-portfolio.md)
- 증권사 사실: [docs/brokers/kis.md](../brokers/kis.md)의 "주문", "정정과 취소", "당일 주문 조회"

## 요구 사항별 상태

| 상태 | 요구 사항 |
|---|---|
| 구현됨 | KIS-ORDER-1~6, 10~19, 20~23, 30~34, 40~43, 50~59, 60~65 |
| 구현 전 | 일부 수량의 정정과 취소, 주문 유형을 바꾸는 정정, 지정가와 시장가 밖의 주문 유형, 신용 주문, 예약 주문, 지난 날의 주문 조회 |

## 범위

다루는 것:

- 국내 주식의 현금 매수와 매도 주문 (지정가, 시장가)
- 접수된 주문의 정정(남은 수량 전부의 가격)과 취소(남은 수량 전부)
- 오늘 낸 주문의 조회
- 결과를 모르는 주문을 주문 내역과 대조해 후보를 찾는 것(ADR-0007)

다루지 않는 것:

- 일부 수량만 정정하거나 취소하는 것. 일부를 정정하면 원주문과 새 주문이 함께 살아 있게 되어 추적할 주문이 둘이 됩니다. 필요해지면 메서드를 더합니다.
- 정정으로 주문 유형을 바꾸는 것(지정가에서 시장가로). 모의투자에서 확인하지 못했습니다.
- 조건부지정가, 최유리, 최우선, IOC, FOK 같은 주문 유형과 신용, 예약 주문.
- 실시간 체결 통보.

ADR-0002에 따라 주문과 응답의 타입은 지금 `hoga-kis`에 있습니다. 두 번째 증권사를 구현한 뒤 겹치는 부분을 `hoga-core`로 올립니다. `Routing`만 기반 타입이라 `hoga-core`에 있습니다(CORE-TYPE-50~52).

## 공개 API

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side { Buy, Sell }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OrderType {
    Limit(Price), // 지정가. 가격이 반드시 있다
    Market,       // 시장가. 가격이 있을 수 없다
}

/// 보낼 주문. 만들 때 검사를 마친 값이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order { /* 종목, 방향, 수량, 주문 유형, 라우팅 */ }

impl Order {
    pub fn buy(symbol: Symbol, quantity: Quantity) -> OrderBuilder;
    pub fn sell(symbol: Symbol, quantity: Quantity) -> OrderBuilder;

    /// 특정 거래소로 보낸다. 기본은 한국거래소다.
    pub fn on(self, venue: Venue) -> Self;
    /// 증권사의 자동주문전송(SOR)에 맡긴다.
    pub fn smart(self) -> Self;

    pub fn symbol(&self) -> Symbol;
    pub fn side(&self) -> Side;
    pub fn quantity(&self) -> Quantity;
    pub fn order_type(&self) -> OrderType;
    pub fn routing(&self) -> Routing;
}

/// 주문 유형을 아직 고르지 않은 주문. 이것으로는 주문을 보낼 수 없다.
#[must_use]
pub struct OrderBuilder { /* 종목, 방향, 수량 */ }

impl OrderBuilder {
    pub fn limit(self, price: Price) -> Result<Order>;
    pub fn market(self) -> Result<Order>;
}

/// 접수된 주문을 가리키는 값. 정정과 취소에 쓴다.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct OrderRef { /* 계좌, 주문 지점 번호, 주문번호, 라우팅 */ }

impl OrderRef {
    /// 저장해 둔 조각으로 되살린다.
    pub fn new(account: AccountId, branch: &str, number: &str, routing: Routing) -> Result<Self>;
    pub fn account(&self) -> &AccountId;
    pub fn branch(&self) -> &str;
    pub fn number(&self) -> &str;
    pub fn routing(&self) -> Routing;
}

impl<M: OrdersAllowed> Kis<M> {
    /// 주문을 낸다. 접수된 주문을 가리키는 값을 돌려준다.
    pub async fn place(&self, account: &AccountId, order: &Order) -> Result<OrderRef>;
    /// 남은 수량 전부의 가격을 바꾼다. 새 주문을 가리키는 값을 돌려준다.
    pub async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef>;
    /// 남은 수량 전부를 취소한다.
    pub async fn cancel(&self, order: &OrderRef) -> Result<()>;
}

impl<M: Mode> Kis<M> {
    /// 오늘 낸 주문. 정정과 취소도 한 줄씩 들어 있다.
    pub async fn orders(&self, account: &AccountId) -> Result<Vec<OrderRecord>>;
    /// 오늘 낸 주문 가운데 그 주문과 조건이 같은 것. 결과를 모르는 주문의 후보다.
    pub async fn find_orders(&self, account: &AccountId, order: &Order, since: Timestamp)
        -> Result<Vec<OrderRecord>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OrderKind { New, Amend, Cancel }

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OrderRecord {
    pub order: OrderRef,
    pub kind: OrderKind,
    pub original: Option<String>,          // 정정·취소의 대상이 된 주문의 번호
    pub ordered_at: Timestamp,             // 주문 시각
    pub symbol: Symbol,
    pub name: String,
    pub side: Side,
    pub quantity: Quantity,                // 주문 수량
    pub price: Option<Price>,              // 주문 가격. 시장가와 취소는 없다
    pub filled_quantity: Quantity,         // 체결 수량
    pub average_fill_price: Option<Price>, // 평균 체결 가격. 체결이 없으면 없다
    pub filled_amount: Amount,             // 체결 금액
    pub remaining_quantity: Quantity,      // 남은 수량(미체결)
    pub canceled_quantity: Quantity,       // 취소가 확인된 수량
    pub rejected_quantity: Quantity,       // 거부된 수량
}
```

## 요구 사항

### 주문 값

- **KIS-ORDER-1**: 주문은 `Order::buy`나 `Order::sell`로 시작해 `limit`이나 `market`으로 끝내야 만들어진다. `OrderBuilder`는 주문이 아니므로, 주문 유형을 고르지 않은 채 `place`에 넘기는 코드는 컴파일되지 않는다. 지정가는 가격을 반드시 가지고 시장가는 가격을 가질 수 없다(`OrderType`).
- **KIS-ORDER-2**: 수량은 1 이상의 정수여야 한다. 0이거나 소수 부분이 있으면 `limit`과 `market`이 `InvalidRequest` 오류를 돌려준다.
- **KIS-ORDER-3**: 지정가의 가격은 0보다 커야 한다. 아니면 `limit`이 `InvalidRequest` 오류를 돌려준다. 호가 단위와 상·하한가는 검사하지 않는다. 종목과 가격대에 따라 달라지므로 증권사의 판정에 맡긴다.
- **KIS-ORDER-4**: 주문의 라우팅은 기본이 한국거래소다(ADR-0004). `on`과 `smart`로 바꾼다.
- **KIS-ORDER-5**: `Order`는 `Clone`, `Debug`, `PartialEq`, `Eq`다. 담은 값은 접근 메서드로 읽는다. 항목을 직접 바꿀 수 없으므로 검사를 통과하지 않은 주문은 존재하지 않는다.
- **KIS-ORDER-6**: `Side`는 `Buy`와 `Sell`뿐이며 늘어나지 않는다. `OrderType`은 늘어날 수 있다(`#[non_exhaustive]`).

### 주문 내기

- **KIS-ORDER-10**: `place`, `amend`, `cancel`은 주문 권한이 있는 모드(`Paper`, `LiveTrading`)의 클라이언트에만 있다. `Kis<LiveReadOnly>`로 부르는 코드는 컴파일되지 않는다(ADR-0006).
- **KIS-ORDER-11**: 계좌번호는 숫자 10자여야 한다(KIS-PORTFOLIO-2와 같다). 종목은 한국 시장의 것이어야 하고, 라우팅은 이 버전이 아는 것이어야 한다. 어긋나면 요청을 보내지 않고 `InvalidRequest`(계좌)나 `Unsupported`(종목, 라우팅) 오류를 돌려준다. 이 오류는 주문이 접수되지 않았음을 알려 준다(`order_definitely_not_placed`).
- **KIS-ORDER-12**: 요청은 `POST /uapi/domestic-stock/v1/trading/order-cash`다. `tr_id`는 클라이언트의 모드와 주문의 방향에서 정해진다.

  | | 매수 | 매도 |
  |---|---|---|
  | 모의투자 | `VTTC0012U` | `VTTC0011U` |
  | 실전 | `TTTC0012U` | `TTTC0011U` |

  본문은 JSON 객체이고 값은 모두 문자열이다.

  | 이름 | 값 |
  |---|---|
  | `CANO` | 계좌번호의 앞 8자 |
  | `ACNT_PRDT_CD` | 계좌번호의 뒤 2자 |
  | `PDNO` | 종목 코드 |
  | `ORD_DVSN` | 지정가 `00`, 시장가 `01` |
  | `ORD_QTY` | 수량 |
  | `ORD_UNPR` | 지정가의 가격. 시장가는 `0` |
  | `EXCG_ID_DVSN_CD` | 한국거래소 `KRX`, 넥스트레이드 `NXT`, 자동주문전송 `SOR` |
  | `SLL_TYPE`, `CNDT_PRIC` | 빈 값 |

- **KIS-ORDER-13**: 주문, 정정, 취소는 변경 요청이다. 한 번만 보내고 어떤 경우에도 다시 보내지 않는다(ADR-0007, KIS-HTTP-43~49). 재시도 정책은 적용되지 않는다.
- **KIS-ORDER-14**: 증권사가 접수하면 응답의 `output`에서 `KRX_FWDG_ORD_ORGNO`(주문 지점 번호)와 `ODNO`(주문번호)를 읽어 `OrderRef`를 돌려준다. 계좌와 라우팅은 보낸 것을 담는다. 접수는 체결이 아니다. 시장가 주문도 같은 응답을 받으며, 체결은 `orders`로 확인한다.
- **KIS-ORDER-15**: 접수 응답에서 두 번호를 읽지 못하면 `OrderOutcomeUnknown` 오류다. 주문은 접수됐지만 가리킬 번호를 모르기 때문이다(KIS-HTTP-47).
- **KIS-ORDER-16**: 증권사가 변경 요청을 거부했고 그 코드가 kis-http의 공통 분류에 없으면 `OrderRejected`다. 증권사의 코드와 메시지는 `Error::broker`에 그대로 담긴다. 거부된 주문은 접수되지 않았다(`order_definitely_not_placed`가 참). 공통 분류에 있는 코드(호출 제한, 인증 등)는 그 분류를 따르며 이때도 접수되지 않았다.
- **KIS-ORDER-17**: hoga는 종목이 그 거래소에서 거래되는지, 모드가 그 거래소를 지원하는지를 미리 검사하지 않는다(ADR-0004). 모의투자에서 넥스트레이드로 보낸 주문은 증권사가 거부하며 `OrderRejected`가 된다.
- **KIS-ORDER-18**: 세 메서드의 future는 `Send`다. 보내기 전에 버리면 요청은 나가지 않는다. 보내기 시작한 뒤에 버리면 응답까지 받고 결과를 기록한다(KIS-HTTP-48, 49).
- **KIS-ORDER-19**: 보낸 뒤 버려진 변경 요청이 접수되면, 그 주문번호를 `tracing`에 `warn` 수준으로 남긴다(ADR-0007). 계좌번호는 남기지 않는다. 버려지지 않은 요청의 주문번호는 hoga가 기록하지 않는다. 돌려받은 쪽이 정한다.

### 주문을 가리키는 값

- **KIS-ORDER-20**: `OrderRef`는 정정과 취소에 필요한 것을 모두 담는다. 계좌, 주문 지점 번호, 주문번호, 라우팅이다. 그래서 `amend`와 `cancel`은 계좌나 거래소를 따로 받지 않고, 다른 계좌나 다른 거래소의 값과 섞어 보낼 수 없다(ADR-0004).
- **KIS-ORDER-21**: `OrderRef::new`는 저장해 둔 조각으로 값을 되살린다. 주문 지점 번호와 주문번호는 ASCII 숫자 1자 이상 20자 이하여야 하고, 계좌번호는 숫자 10자여야 한다. 어긋나면 `InvalidRequest` 오류이며 메시지에 받은 값이 들어가지 않는다.
- **KIS-ORDER-22**: 번호는 증권사가 준 표기 그대로 담는다. 주문번호는 앞을 0으로 채운 10자다. 두 `OrderRef`는 네 값이 모두 같을 때 같다.
- **KIS-ORDER-23**: `OrderRef`는 `Clone`, `Eq`, `Hash`다. `Debug` 출력에는 계좌번호의 뒤 네 자리만 나오고(CORE-TYPE-42) 두 번호와 라우팅은 그대로 나온다.

### 정정

- **KIS-ORDER-30**: `amend`는 주문의 남은 수량 전부의 가격을 바꾼다. 가격은 0보다 커야 하며 아니면 요청을 보내지 않고 `InvalidRequest` 오류다.
- **KIS-ORDER-31**: 요청은 `POST /uapi/domestic-stock/v1/trading/order-rvsecncl`이고 `tr_id`는 모의투자 `VTTC0013U`, 실전 `TTTC0013U`다. 본문은 다음과 같다.

  | 이름 | 정정 | 취소 |
  |---|---|---|
  | `CANO`, `ACNT_PRDT_CD` | `OrderRef`의 계좌 | 같음 |
  | `KRX_FWDG_ORD_ORGNO` | 주문 지점 번호 | 같음 |
  | `ORGN_ODNO` | 주문번호 | 같음 |
  | `ORD_DVSN` | `00` | `00` |
  | `RVSE_CNCL_DVSN_CD` | `01` | `02` |
  | `ORD_QTY` | `0` | `0` |
  | `ORD_UNPR` | 새 가격 | `0` |
  | `QTY_ALL_ORD_YN` | `Y` | `Y` |
  | `EXCG_ID_DVSN_CD` | `OrderRef`의 라우팅 | 같음 |

- **KIS-ORDER-32**: 정정이 접수되면 증권사는 새 주문번호를 준다. `amend`는 그 번호를 담은 새 `OrderRef`를 돌려주며 계좌와 라우팅은 원주문의 것이다. 다음 정정과 취소는 새 값으로 한다.
- **KIS-ORDER-33**: 정정된 원주문의 `OrderRef`로 다시 정정하거나 취소하면 증권사가 거부하고 `OrderRejected`가 된다. hoga는 어떤 값이 낡았는지 기억하지 않는다.
- **KIS-ORDER-34**: 응답과 오류의 처리는 주문과 같다(KIS-ORDER-13~16, 18, 19).

### 취소

- **KIS-ORDER-40**: `cancel`은 주문의 남은 수량 전부를 취소한다. 요청의 본문은 KIS-ORDER-31의 표와 같다.
- **KIS-ORDER-41**: 취소가 접수되면 `Ok(())`다. 증권사는 취소에도 번호를 주지만 그 번호로 할 수 있는 일이 없으므로 돌려주지 않는다. 취소의 기록은 `orders`에서 볼 수 있다.
- **KIS-ORDER-42**: 이미 모두 체결됐거나 취소된 주문의 취소는 증권사가 거부하고 `OrderRejected`가 된다.
- **KIS-ORDER-43**: 응답과 오류의 처리는 주문과 같다(KIS-ORDER-13, 16, 18, 19). 접수 응답을 읽지 못해도 취소는 접수된 것이므로 `OrderOutcomeUnknown`이 아니라 `Ok(())`다.

### 당일 주문 조회

- **KIS-ORDER-50**: `orders`는 모든 모드의 클라이언트에 있다(ADR-0003). 한국 시각(UTC+9)으로 오늘 낸 주문을 모두 돌려준다. 순서는 증권사가 준 순서이며 최근 것이 먼저다.
- **KIS-ORDER-51**: 요청은 `GET /uapi/domestic-stock/v1/trading/inquire-daily-ccld`다. `tr_id`는 모의투자 `VTTC0081R`, 실전 `TTTC0081R`이다. 쿼리는 다음과 같다.

  | 이름 | 값 | 뜻 |
  |---|---|---|
  | `CANO`, `ACNT_PRDT_CD` | 계좌번호의 앞 8자와 뒤 2자 | |
  | `INQR_STRT_DT`, `INQR_END_DT` | 오늘 (`YYYYMMDD`) | |
  | `SLL_BUY_DVSN_CD` | `00` | 매도와 매수 모두 |
  | `CCLD_DVSN` | `00` | 체결과 미체결 모두 |
  | `INQR_DVSN` | `00` | 역순 |
  | `INQR_DVSN_3` | `00` | 전체 |
  | `PDNO`, `ORD_GNO_BRNO`, `ODNO`, `INQR_DVSN_1` | 빈 값 | |
  | `CTX_AREA_FK100`, `CTX_AREA_NK100` | 첫 쪽은 빈 값 | 연속 조회의 위치 |

- **KIS-ORDER-52**: 요청은 조회이며 쪽마다 호출 제한기를 거치고 정책에 따라 재시도한다. 계좌번호의 검사(KIS-PORTFOLIO-2), 연속 조회(KIS-PORTFOLIO-5), 100쪽 상한과 위치 값이 없을 때의 오류(KIS-PORTFOLIO-6)는 잔고 조회와 같다.
- **KIS-ORDER-53**: 주문은 `output1` 배열에서 읽는다. 주문이 없으면 빈 `Vec`이다. `output1`이 없어도 빈 `Vec`이다.

  | `OrderRecord`의 항목 | 응답의 항목 |
  |---|---|
  | `order` | `ord_gno_brno`, `odno`, `excg_id_dvsn_cd`와 요청한 계좌 |
  | `original` | `orgn_odno`. 비었거나 0뿐이면 없음 |
  | `ordered_at` | `ord_dt`(`YYYYMMDD`)와 `ord_tmd`(`HHMMSS`). 한국 시각으로 읽는다 |
  | `symbol`, `name` | `pdno`, `prdt_name`(앞뒤 공백을 뗀다) |
  | `side` | `sll_buy_dvsn_cd`. `01` 매도, `02` 매수 |
  | `quantity` | `ord_qty` |
  | `price` | `ord_unpr`. 0이면 없음 |
  | `filled_quantity` | `tot_ccld_qty` |
  | `average_fill_price` | `avg_prvs`. 0이면 없음 |
  | `filled_amount` | `tot_ccld_amt` |
  | `remaining_quantity` | `rmn_qty` |
  | `canceled_quantity` | `cncl_cfrm_qty` |
  | `rejected_quantity` | `rjct_qty` |

- **KIS-ORDER-54**: `kind`는 이렇게 정한다. `cncl_yn`이 `Y`이면 `Cancel`, 아니고 원주문이 있으면 `Amend`, 둘 다 아니면 `New`다.
- **KIS-ORDER-55**: `order`의 라우팅은 `excg_id_dvsn_cd`에서 읽는다. `KRX`, `NXT`, `SOR`이다. 돌려받은 `OrderRecord::order`는 그대로 `amend`와 `cancel`에 쓸 수 있다.
- **KIS-ORDER-56**: 읽는 항목이 없거나 값을 해석할 수 없으면(모르는 매수·매도 코드, 모르는 거래소, 날짜나 시각이 아닌 값 포함) 전체가 `Decode` 오류다. 오류는 항목의 이름을 알려 주고 값은 담지 않는다. 읽지 않는 항목과 모르는 항목은 무시한다.
- **KIS-ORDER-57**: 수는 부동소수점을 거치지 않는다.
- **KIS-ORDER-58**: `OrderRecord`와 `OrderKind`는 `Clone`, `Debug`, `PartialEq`, `Eq`이고 `#[non_exhaustive]`다. `Debug` 출력에는 계좌번호의 뒤 네 자리만 나온다.
- **KIS-ORDER-59**: `orders`의 future는 `Send`이고 중간에 버려도 된다. 계좌번호와 주문의 내용은 `tracing`과 오류에 들어가지 않는다.

### 결과를 모르는 주문의 대조

- **KIS-ORDER-60**: 주문, 정정, 취소의 `OrderOutcomeUnknown` 오류는 요청을 보내기 시작한 시각을 담는다(`Error::order_sent_at`, KIS-HTTP-58). 접수 응답에서 번호를 읽지 못한 경우(KIS-ORDER-15)도 같다. 오류는 주문의 내용을 담지 않는다. 주문과 계좌는 호출한 쪽이 `place`에 넘긴 값을 그대로 쓴다.
- **KIS-ORDER-61**: `find_orders`는 `orders`의 결과에서 다음이 모두 맞는 줄만 돌려준다. 새 주문이고(`OrderKind::New`), 종목과 방향과 수량이 같고, 가격이 같다(지정가는 그 가격, 시장가는 가격 없음). 순서는 `orders`와 같다.
- **KIS-ORDER-62**: 주문 시각이 `since`보다 60초 넘게 이른 줄은 뺀다. 60초는 이 프로그램의 시계와 증권사의 시계가 어긋나는 만큼을 덮는 여유다. 증권사의 주문 시각은 초 단위다.
- **KIS-ORDER-63**: 라우팅은 비교하지 않는다. 모의투자는 자동주문전송으로 보낸 주문을 한국거래소 주문으로 기록하므로, 비교하면 접수된 주문을 놓친다.
- **KIS-ORDER-64**: 결과는 후보의 목록이다. 0개, 1개, 여러 개일 수 있고 hoga는 그중 하나를 골라 확정하지 않는다(ADR-0007). `find_orders`는 조회이며 모든 모드에 있고, 요청과 오류는 `orders`와 같다.
- **KIS-ORDER-65**: 정정과 취소의 결과를 모를 때는 `orders`에서 `original`이 그 주문의 번호인 줄을 찾는다. 정정과 취소는 대상 주문의 번호를 담으므로 조건으로 추정할 필요가 없다. 이를 위한 메서드는 따로 두지 않는다.

## 오류

| 상황 | 분류 | 주문이 접수됐는가 |
|---|---|---|
| 수량이나 가격이 규칙에 어긋남 | `InvalidRequest` (`Order`를 만들 때) | 아니오 |
| 계좌번호가 숫자 10자가 아님 | `InvalidRequest` (요청을 보내지 않음) | 아니오 |
| 한국 시장의 종목이 아님, 모르는 라우팅 | `Unsupported` (요청을 보내지 않음) | 아니오 |
| 증권사가 거부함 (숫자 8자 코드 등 공통 분류에 없는 코드) | `OrderRejected` | 아니오 |
| 음수나 소수 수량 (`IGW00013`), 토큰과 다른 계좌 (`IGW00002`) | `OrderRejected` | 아니오 |
| 호출 제한, 인증 실패 등 공통 분류의 코드 | 그 분류 | 아니오 |
| 연결을 맺지 못함 | `Transport` | 아니오 |
| 보냈으나 확정 응답을 받지 못함, 접수 응답에서 번호를 읽지 못함 | `OrderOutcomeUnknown` | 모름 |

실측한 거부 코드는 [증권사 사실](../brokers/kis.md)에 있습니다. hoga는 이 코드들을 하나씩 분류하지 않습니다. 증권사가 코드를 더해도 주문의 거부는 `OrderRejected`로 남고, 사유는 `Error::broker`의 코드와 메시지로 봅니다.

## 경계 조건

- **접수와 체결**: `place`의 성공은 접수입니다. 시장가 주문도 체결을 알려 주지 않습니다. 체결은 `orders`로 확인합니다.
- **느린 응답**: 장중의 모의투자 서버는 주문 응답에 3~5초가 자주 걸렸고 10초가 걸린 적도 있습니다. 요청 시간 제한을 낮추면 결과 불명이 늘어납니다(kis-http).
- **모의투자의 거래소**: 모의투자 서버는 넥스트레이드 주문을 거부하고, 자동주문전송(`SOR`)은 접수하되 한국거래소 주문으로 처리합니다. 그 주문은 `orders`에서 한국거래소로 보입니다. 실전에서의 동작은 확인하지 못했습니다.
- **낡은 `OrderRef`**: 정정하면 원주문의 값은 쓸 수 없게 됩니다. `amend`가 값을 소비하지 않는 것은, 정정이 거부되거나 결과 불명일 때 원주문의 값이 계속 필요하기 때문입니다.
- **정정과 취소의 경합**: 정정이나 취소를 보내는 사이에 주문이 체결될 수 있습니다. 그러면 증권사가 남은 수량이 없다고 거부합니다.
- **정정·취소 가능 수량의 사전 조회**: 공식 문서는 정정·취소 전에 가능 수량을 조회하라고 하지만 그 조회는 모의투자에 없습니다. hoga는 미리 조회하지 않고 증권사의 판정을 따릅니다.
- **`orders`의 쪽**: 한 쪽은 15건입니다(모의투자). 주문이 많으면 쪽마다 호출 간격만큼 걸립니다. 쪽 사이에 주문이 생기면 쪽들이 서로 다른 시점의 값일 수 있습니다.
- **자정 무렵의 `orders`**: "오늘"은 요청을 만들 때의 한국 날짜입니다.
- **대조의 시점**: 결과를 모르는 주문은 조금 뒤에야 내역에 나타날 수 있습니다. `find_orders`가 비어 있다고 바로 접수되지 않았다고 볼 수 없습니다. 모의투자에서는 주문 1~2초 뒤의 조회에 그 주문이 있었습니다.
- **대조의 한계**: 같은 조건의 주문을 60초 안에 여럿 냈다면 후보가 여럿입니다. 자정을 넘기면 어제의 주문은 `orders`에 없으므로 찾지 못합니다.
- **취소의 줄**: 취소는 `orders`에 `kind`가 `Cancel`이고 가격이 없는 줄로 나옵니다. 원주문의 줄은 `remaining_quantity`가 줄고 `canceled_quantity`가 늡니다.

## 검증 방법

루프백의 가짜 서버로 확인합니다. 응답 자료는 2026-12-21에 모의투자에서 받은 응답에서 항목의 이름과 값의 형태만 남긴 것이며, 계좌번호와 주문번호는 지어낸 값입니다.

컴파일되지 않아야 하는 것(KIS-ORDER-1, 10)은 공개 문서의 `compile_fail` 예제로 확인합니다.

코드 검토로 확인하는 요구 사항: KIS-ORDER-17, 33, 65. 증권사의 판정에 맡기거나 메서드를 두지 않는 것이라 hoga에는 시험할 동작이 없습니다. 실측 기록이 증권사 사실에 있습니다.

## 열린 질문

- 실전 환경에서 응답과 거부 코드가 같은지. 실전 키로 확인합니다.
- 실전에서 넥스트레이드와 자동주문전송 주문의 응답(`SOR_ODNO` 등)과 정정·취소가 어떻게 다른지.
- 접수 응답의 `ORD_TMD`(주문 시각)를 돌려줄지. 지금은 `orders`의 `ordered_at`으로만 볼 수 있습니다.
- 부분 체결된 주문의 `orders` 모습. 모의투자에서 1주 주문만 체결해 봤습니다.
