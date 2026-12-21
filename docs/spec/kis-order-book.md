# 한국투자증권 호가창 조회

- 상태: 초안
- 관련 ADR: ADR-0002, ADR-0004, ADR-0005, ADR-0010
- 관련 명세: [core-types](core-types.md), [kis-http](kis-http.md), [kis-quote](kis-quote.md)
- 증권사 사실: [docs/brokers/kis.md](../brokers/kis.md)의 "호가창 조회"

## 요구 사항별 상태

| 상태 | 요구 사항 |
|---|---|
| 구현됨 | KIS-BOOK-1~4, 10~19 |
| 구현 전 | 호가 시각, 예상 체결가, 잔량 증감, 시간외 잔량 |

## 범위

다루는 것:

- 국내 주식 한 종목의 호가창 조회. 매도와 매수 각 10단계의 가격과 잔량, 총잔량
- 거래소(한국거래소, 넥스트레이드)와 통합 호가창의 선택

다루지 않는 것:

- 호가 시각. 응답에 시각(`aspr_acpt_hour`)만 있고 날짜가 없습니다. 장이 열리지 않은 때에 이 값이 어느 날의 것인지 재지 못해 시점(`Timestamp`)으로 만들 수 없습니다(ADR-0015).
- 예상 체결가와 예상 체결량, 잔량 증감, 시간외 잔량, 장 운영 구분.
- 실시간 호가창. 실시간 명세에서 다룹니다.
- 해외 주식.

ADR-0002에 따라 `OrderBook`과 `Level`은 지금 `hoga-kis`에 있습니다. 두 번째 증권사를 구현한 뒤 겹치는 부분을 `hoga-core`로 올립니다.

## 공개 API

```rust
impl<M: Mode> Kis<M> {
    /// 한국거래소의 호가창.
    pub async fn order_book(&self, symbol: Symbol) -> Result<OrderBook>;

    /// 고른 범위의 호가창.
    pub async fn order_book_on(&self, symbol: Symbol, source: impl Into<QuoteSource>) -> Result<OrderBook>;
}

#[non_exhaustive]
pub struct OrderBook {
    pub symbol: Symbol,
    pub source: QuoteSource,
    pub asks: Vec<Level>,               // 매도 호가. 가장 낮은 가격부터
    pub bids: Vec<Level>,               // 매수 호가. 가장 높은 가격부터
    pub total_ask_quantity: Quantity,   // 매도 총잔량
    pub total_bid_quantity: Quantity,   // 매수 총잔량
}

#[non_exhaustive]
pub struct Level {
    pub price: Price,
    pub quantity: Quantity,
}
```

## 요구 사항

### 요청

- **KIS-BOOK-1**: `order_book`과 `order_book_on`은 모든 모드에서 쓸 수 있다. future는 `Send`이며, 중간에 버려도 클라이언트의 상태가 깨지지 않는다.
- **KIS-BOOK-2**: `order_book(symbol)`은 `order_book_on(symbol, Venue::Krx)`와 같다(ADR-0004).
- **KIS-BOOK-3**: 요청은 `GET /uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn`, `tr_id` `FHKST01010200`이며 조회 요청으로 보낸다. 쿼리는 `FID_INPUT_ISCD`(종목 코드)와 `FID_COND_MRKT_DIV_CODE`(값은 KIS-QUOTE-4와 같다)다. 재시도, 호출 제한, 토큰은 [kis-http](kis-http.md)를 따른다.
- **KIS-BOOK-4**: 한국 시장이 아닌 종목과, 이 버전이 모르는 거래소나 범위는 요청을 보내지 않고 `Unsupported` 오류로 돌려준다.

### 응답

- **KIS-BOOK-10**: 응답의 `output1`에서 다음 항목을 읽는다. `N`은 1부터 10까지다.

  | `OrderBook` | 응답 항목 |
  |---|---|
  | `asks`의 N번째 가격 | `askpN` |
  | `asks`의 N번째 잔량 | `askp_rsqnN` |
  | `bids`의 N번째 가격 | `bidpN` |
  | `bids`의 N번째 잔량 | `bidp_rsqnN` |
  | `total_ask_quantity` | `total_askp_rsqn` |
  | `total_bid_quantity` | `total_bidp_rsqn` |

- **KIS-BOOK-11**: `asks`와 `bids`는 1단계부터 차례로 담는다. 순서를 다시 매기지 않는다.
- **KIS-BOOK-12**: 가격이 0인 단계는 호가가 없는 것으로 보고 담지 않는다. 그래서 `asks`와 `bids`의 길이는 0 이상 10 이하다.
- **KIS-BOOK-13**: `OrderBook`의 `symbol`과 `source`는 요청한 값이다.
- **KIS-BOOK-14**: `output2`에 `stck_shrn_iscd`(종목 코드)가 없거나 비어 있으면 `NotFound` 오류다. 다른 항목의 모양보다 먼저 본다. 빈 호가창을 돌려주지 않는다.
- **KIS-BOOK-15**: `output2`의 `stck_shrn_iscd`가 요청한 종목 코드와 다르면 `Decode` 오류다.
- **KIS-BOOK-16**: KIS-BOOK-10의 항목이 없거나, 문자열이 아니거나, 십진 표기가 아니거나, 타입의 범위를 벗어나면 `Decode` 오류다. 가격이 0이라 담지 않을 단계의 잔량에도 적용한다. 오류 메시지에는 항목의 이름만 넣고 값은 넣지 않는다. 값은 문자열에서 십진 타입으로 바로 바꾼다(ADR-0005).
- **KIS-BOOK-17**: `output1`이나 `output2`가 없거나 객체가 아니면 `Decode` 오류다.
- **KIS-BOOK-18**: `OrderBook`은 `Clone`, `Debug`, `PartialEq`, `Eq`이고 `Level`은 거기에 `Copy`를 더한다. 둘 다 `#[non_exhaustive]`다.
- **KIS-BOOK-19**: KIS-BOOK-10에 없는 항목은 읽지 않으며, 없거나 모양이 달라도 영향을 받지 않는다. 이름의 앞부분이 같은 항목(`askp_rsqn_icdc1` 등)을 가격이나 잔량으로 읽지 않는다.

## 오류

| 상황 | 분류 |
|---|---|
| 없는 종목, 또는 고른 거래소에서 거래되지 않는 종목 | `NotFound` |
| 한국 시장이 아닌 종목, 모르는 거래소 | `Unsupported` |
| 응답의 항목이 없거나 모양이 다름, 다른 종목의 응답 | `Decode` |
| 그 밖 | [kis-http](kis-http.md)의 분류 |

## 경계 조건

- **엇갈린 호가**: 최우선 매수 가격이 최우선 매도 가격보다 낮은지 hoga는 검사하지 않습니다. 동시호가 시간에는 엇갈릴 수 있습니다.
- **호가가 없는 쪽**: 상한가에서는 매도 호가가, 하한가에서는 매수 호가가 없을 수 있습니다. 그런 단계가 가격 0으로 오는지는 재지 못했습니다. 가격이 0인 단계는 실제 주문일 수 없으므로 담지 않습니다(KIS-BOOK-12).
- **총잔량과 단계의 합**: 장중의 한국거래소 응답에서는 매도 총잔량이 10단계의 합과 같았습니다(실측 2026-12-21). hoga는 같은지 검사하지 않고 증권사의 값을 그대로 전합니다.
- **통합 호가창**: 한국투자증권이 두 거래소를 합쳐 계산해 준 값을 그대로 담습니다.
- **호가창의 시각**: `OrderBook`에 없습니다. 받은 시각이 필요하면 호출한 쪽에서 잽니다.

## 검증 방법

가짜 서버로 요청의 모양과 응답의 해석을 시험합니다. 응답 자료는 실측한 응답에서 값만 남긴 것입니다. 실제 모의투자 서버에는 예제 `order_book`으로 확인합니다.

## 열린 질문

- 장이 열리지 않은 때의 응답. 호가가 0으로 오는지, `aspr_acpt_hour`가 어느 날의 시각인지. 알게 되면 호가 시각을 `OrderBook`에 담습니다.
- 동시호가 시간과 시간외 단일가 시간의 응답.
- 실전 서버에서도 응답의 모양이 같은지.
