# 한국투자증권 현재가 조회

- 상태: 초안
- 관련 ADR: ADR-0002, ADR-0004, ADR-0005, ADR-0010
- 관련 명세: [core-types](core-types.md), [kis-http](kis-http.md), [kis-client](kis-client.md)
- 증권사 사실: [docs/brokers/kis.md](../brokers/kis.md)의 "현재가 조회"

## 요구 사항별 상태

| 상태 | 요구 사항 |
|---|---|
| 구현됨 | KIS-QUOTE-1~6, 10~17, 20~23 |
| 구현 전 | 한국투자증권 전용 상세 조회(응답의 나머지 항목) |

## 범위

다루는 것:

- 국내 주식 한 종목의 현재가 조회
- 거래소(한국거래소, 넥스트레이드)와 통합 시세의 선택

다루지 않는 것:

- 호가, 봉, 체결 내역. 각각의 명세에서 다룹니다.
- 응답의 80개 항목 중 가격과 거래에 관한 11개를 뺀 나머지(PER, 52주 최고가, 외국인 보유량 등). 한국투자증권 전용 조회로 따로 둡니다.
- 해외 주식.

ADR-0002에 따라 `Quote`는 지금 `hoga-kis`에 있습니다. 두 번째 증권사를 구현한 뒤 겹치는 부분을 `hoga-core`로 올립니다.

## 공개 API

```rust
impl<M: Mode> Kis<M> {
    /// 한국거래소의 현재가.
    pub async fn quote(&self, symbol: Symbol) -> Result<Quote>;

    /// 고른 범위의 현재가.
    pub async fn quote_on(&self, symbol: Symbol, source: impl Into<QuoteSource>) -> Result<Quote>;
}

#[non_exhaustive]
pub struct Quote {
    pub symbol: Symbol,
    pub source: QuoteSource,
    pub price: Price,             // 현재가
    pub change: PriceChange,      // 전일 대비
    pub change_rate: Percent,     // 등락률
    pub open: Price,              // 시가
    pub high: Price,              // 고가
    pub low: Price,               // 저가
    pub base_price: Price,        // 기준가
    pub upper_limit: Price,       // 상한가
    pub lower_limit: Price,       // 하한가
    pub volume: Quantity,         // 누적 거래량
    pub turnover: Amount,         // 누적 거래대금
}
```

## 요구 사항

### 요청

- **KIS-QUOTE-1**: `quote`와 `quote_on`은 모든 모드에서 쓸 수 있다.
- **KIS-QUOTE-2**: `quote(symbol)`은 `quote_on(symbol, Venue::Krx)`와 같다(ADR-0004).
- **KIS-QUOTE-3**: 요청은 `GET /uapi/domestic-stock/v1/quotations/inquire-price`, `tr_id` `FHKST01010100`이며 조회 요청으로 보낸다. 재시도, 호출 제한, 토큰은 [kis-http](kis-http.md)를 따른다.
- **KIS-QUOTE-4**: 쿼리의 `FID_INPUT_ISCD`는 종목 코드다. `FID_COND_MRKT_DIV_CODE`는 한국거래소 `J`, 넥스트레이드 `NX`, 통합 `UN`이다.
- **KIS-QUOTE-5**: 한국 시장이 아닌 종목과, 이 버전이 모르는 거래소나 범위는 요청을 보내지 않고 `Unsupported` 오류로 돌려준다. 다른 값으로 바꿔 보내지 않는다.
- **KIS-QUOTE-6**: `quote`의 future는 `Send`다. 중간에 버려도 클라이언트의 상태가 깨지지 않는다.

### 응답

- **KIS-QUOTE-10**: 응답의 `output`에서 다음 항목을 읽는다. 다른 항목은 읽지 않으며, 없거나 모양이 달라도 영향을 받지 않는다.

  | `Quote`의 항목 | 응답의 항목 | 타입 |
  |---|---|---|
  | `price` | `stck_prpr` | `Price` |
  | `change` | `prdy_vrss` | `PriceChange` |
  | `change_rate` | `prdy_ctrt` | `Percent` |
  | `open` | `stck_oprc` | `Price` |
  | `high` | `stck_hgpr` | `Price` |
  | `low` | `stck_lwpr` | `Price` |
  | `base_price` | `stck_sdpr` | `Price` |
  | `upper_limit` | `stck_mxpr` | `Price` |
  | `lower_limit` | `stck_llam` | `Price` |
  | `volume` | `acml_vol` | `Quantity` |
  | `turnover` | `acml_tr_pbmn` | `Amount` |

- **KIS-QUOTE-11**: 값은 문자열에서 십진 타입으로 바로 바꾼다. 부동소수점을 거치지 않는다(ADR-0005).
- **KIS-QUOTE-12**: `change`의 부호는 `prdy_vrss`의 부호를 따른다. `prdy_vrss_sign`은 읽지 않는다.
- **KIS-QUOTE-13**: `Quote`의 `symbol`과 `source`는 요청한 값이다.
- **KIS-QUOTE-14**: `output`에 `stck_shrn_iscd`(종목 코드)가 없거나 비어 있으면 `NotFound` 오류다. 가격이 0인 `Quote`를 돌려주지 않는다.
- **KIS-QUOTE-15**: `stck_shrn_iscd`가 요청한 종목 코드와 다르면 `Decode` 오류다. 다른 종목의 시세를 요청한 종목의 것으로 돌려주지 않는다.
- **KIS-QUOTE-16**: KIS-QUOTE-10의 항목이 없거나, 문자열이 아니거나, 십진 표기가 아니거나, 타입의 범위를 벗어나면 `Decode` 오류다. 오류 메시지에는 항목의 이름만 넣고 값은 넣지 않는다.
- **KIS-QUOTE-17**: `output`이 없거나 객체가 아니면 `Decode` 오류다.

### 판정의 순서

- **KIS-QUOTE-20**: 증권사가 오류로 응답하면 [kis-http](kis-http.md)의 분류를 그대로 돌려준다.
- **KIS-QUOTE-21**: KIS-QUOTE-14는 KIS-QUOTE-16보다 먼저 본다. 종목 코드가 없는 응답은 다른 항목의 모양과 무관하게 `NotFound`다.
- **KIS-QUOTE-22**: `NotFound`는 다시 시도하지 않는다(`is_retryable()`이 거짓).
- **KIS-QUOTE-23**: `Quote`는 `Clone`, `Debug`, `PartialEq`, `Eq`다. `#[non_exhaustive]`라 항목을 추가해도 호환성이 깨지지 않는다. 그 대가로 hoga 밖에서는 `Quote`를 직접 만들 수 없다.

## 오류

| 상황 | 분류 |
|---|---|
| 없는 종목, 또는 고른 거래소에서 거래되지 않는 종목 | `NotFound` |
| 한국 시장이 아닌 종목, 모르는 거래소 | `Unsupported` |
| 응답의 항목이 없거나 모양이 다름, 다른 종목의 응답 | `Decode` |
| 그 밖 | [kis-http](kis-http.md)의 분류 |

`NotFound`는 이 명세에서 `ErrorKind`에 추가한 분류입니다(ADR-0010). 요청의 형식은 맞지만 가리킨 대상이 없을 때 씁니다.

## 경계 조건

- **없는 종목과 거래되지 않는 종목은 구분되지 않습니다.** 한국투자증권은 두 경우에 같은 응답을 보냅니다. ETF `0000J0`은 한국거래소(`J`)와 통합(`UN`)에서는 조회되지만 넥스트레이드(`NX`)에서는 없는 종목과 같은 모양으로 옵니다(실측 2026-12-18). 그래서 `NotFound`의 메시지는 두 가능성을 모두 적습니다.
- **가격이 0인 종목**: 종목 코드가 있으면 값이 0이어도 `Quote`를 돌려줍니다. 장 시작 전이나 거래 정지 종목이 어떻게 오는지는 아직 재지 못했습니다.
- **시세의 시각**: 응답에 기준 시각이 없어 `Quote`에도 없습니다. 받은 시각이 필요하면 호출한 쪽에서 잽니다.
- **통합 시세의 가격**: `price`, `open` 등은 한국투자증권이 통합 기준으로 계산해 준 값을 그대로 담습니다. `volume`과 `turnover`는 두 거래소의 합입니다.
- **기준가**: 전일 대비를 계산하는 기준이 되는 가격입니다. 보통 전일 종가이지만 권리락 같은 날에는 조정된 값입니다. 이름을 `previous_close`로 하지 않은 이유입니다.
- **`price - base_price`와 `change`**: hoga는 둘이 같은지 검사하지 않습니다. 증권사의 값을 그대로 전합니다.

## 검증 방법

가짜 서버로 요청의 모양과 응답의 해석을 시험합니다. 응답 자료는 실측한 응답에서 값만 남긴 것입니다. 실제 모의투자 서버에는 예제 `quote`로 확인합니다.

## 열린 질문

- 장중과 장외, 거래 정지, 상장 첫날에 응답이 어떻게 다른지.
- `prdy_vrss_sign`의 값 중 `2`(상승)와 `5`(하락) 외의 뜻. 상한가와 하한가를 알려 주는 값이면 `Quote`에 담을 가치가 있습니다.
