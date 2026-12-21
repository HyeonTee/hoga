# 한국투자증권 봉 조회

- 상태: 초안
- 관련 ADR: ADR-0002, ADR-0004, ADR-0005, ADR-0010, ADR-0015
- 관련 명세: [core-types](core-types.md), [kis-http](kis-http.md), [kis-quote](kis-quote.md)
- 증권사 사실: [docs/brokers/kis.md](../brokers/kis.md)의 "봉 조회"

## 요구 사항별 상태

| 상태 | 요구 사항 |
|---|---|
| 구현됨 | KIS-CANDLE-1~6, 10~12, 20~28, 30~38 |
| 구현 전 | 원주가 봉, 1분보다 긴 분봉, 한 번에 여러 날의 분봉 |

## 범위

다루는 것:

- 국내 주식 한 종목의 일, 주, 월, 년 단위 봉을 날짜 기간으로 조회
- 국내 주식 한 종목의 하루치 1분봉 조회
- 거래소(한국거래소, 넥스트레이드)와 통합 시세의 선택
- 한 번의 응답에 담기지 않는 기간을 이어서 받기

다루지 않는 것:

- 원주가(수정하지 않은 가격). 수정주가만 줍니다.
- 3분, 5분 같은 긴 분봉. 한국투자증권은 1분봉만 줍니다. 합치는 것은 호출한 쪽의 일이며, 합치는 함수는 나중에 `hoga-core`에 둡니다.
- 분봉의 거래대금. 한국투자증권이 분봉에는 그날의 누적 거래대금만 줍니다.
- 틱 단위 체결 내역, 실시간 봉.
- 해외 주식.

ADR-0002에 따라 `Candle`, `MinuteCandle`, `CandlePeriod`는 지금 `hoga-kis`에 있습니다. 두 번째 증권사를 구현한 뒤 겹치는 부분을 `hoga-core`로 올립니다.

## 공개 API

```rust
impl<M: Mode> Kis<M> {
    /// 한국거래소의 일·주·월·년 봉. 날짜가 `dates` 안에 있는 봉을 과거부터.
    pub async fn candles(
        &self,
        symbol: Symbol,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>>;

    /// 고른 범위의 일·주·월·년 봉.
    pub async fn candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>>;

    /// 한국거래소의 그날 1분봉 전부. 과거부터.
    pub async fn minute_candles(&self, symbol: Symbol, date: Date) -> Result<Vec<MinuteCandle>>;

    /// 고른 범위의 그날 1분봉 전부.
    pub async fn minute_candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
        date: Date,
    ) -> Result<Vec<MinuteCandle>>;
}

#[non_exhaustive]
pub enum CandlePeriod { Day, Week, Month, Year }

#[non_exhaustive]
pub struct Candle {
    pub date: Date,          // 봉의 날짜 (경계 조건 참고)
    pub open: Price,         // 시가
    pub high: Price,         // 고가
    pub low: Price,          // 저가
    pub close: Price,        // 종가
    pub volume: Quantity,    // 거래량
    pub turnover: Amount,    // 거래대금
}

#[non_exhaustive]
pub struct MinuteCandle {
    pub start: Timestamp,    // 봉이 시작하는 시각
    pub open: Price,
    pub high: Price,
    pub low: Price,
    pub close: Price,
    pub volume: Quantity,
}
```

`Date`는 `jiff::civil::Date`, `Timestamp`는 `jiff::Timestamp`입니다(ADR-0015). 일봉의 열쇠는 날짜이고 분봉의 열쇠는 시점이라 타입을 나눕니다.

## 요구 사항

### 공통

- **KIS-CANDLE-1**: 네 메서드는 모든 모드에서 쓸 수 있다. future는 `Send`이며, 중간에 버려도 클라이언트의 상태가 깨지지 않는다.
- **KIS-CANDLE-2**: `candles(symbol, period, dates)`는 `candles_on(symbol, Venue::Krx, period, dates)`와 같고, `minute_candles(symbol, date)`는 `minute_candles_on(symbol, Venue::Krx, date)`와 같다(ADR-0004).
- **KIS-CANDLE-4**: 한국 시장이 아닌 종목과, 이 버전이 모르는 거래소나 범위는 요청을 보내지 않고 `Unsupported` 오류로 돌려준다. 시장 구분 `FID_COND_MRKT_DIV_CODE`의 값은 KIS-QUOTE-4와 같다.
- **KIS-CANDLE-5**: 날짜의 연도가 1 이상 9999 이하가 아니면 요청을 보내지 않고 `InvalidRequest` 오류로 돌려준다. 기간의 양 끝과 분봉의 날짜에 모두 적용한다.

### 일, 주, 월, 년 봉의 요청

- **KIS-CANDLE-3**: 요청은 `GET /uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice`, `tr_id` `FHKST03010100`이며 조회 요청으로 보낸다. 쿼리는 `FID_INPUT_ISCD`(종목 코드), `FID_COND_MRKT_DIV_CODE`, `FID_INPUT_DATE_1`(기간의 시작, `YYYYMMDD`), `FID_INPUT_DATE_2`(끝), `FID_PERIOD_DIV_CODE`(`Day`는 `D`, `Week`는 `W`, `Month`는 `M`, `Year`는 `Y`), `FID_ORG_ADJ_PRC`(`0`, 수정주가)다. 재시도, 호출 제한, 토큰은 [kis-http](kis-http.md)를 따른다.
- **KIS-CANDLE-6**: 기간의 시작이 끝보다 늦으면 요청을 보내지 않고 빈 목록을 돌려준다.
- **KIS-CANDLE-10**: 첫 요청의 끝은 `dates`의 끝이다. 응답에 기간 안의 봉이 하나라도 있으면, 그중 가장 이른 봉의 전날을 끝으로 삼아 다시 요청한다. 시작은 바꾸지 않는다. 연속 조회 헤더(`tr_cont`)는 쓰지 않는다.
- **KIS-CANDLE-11**: 응답에 기간 안의 봉이 하나도 없거나, 다음 요청의 끝이 시작보다 이르면 조회를 마친다. 응답에 담긴 봉의 수가 적다는 것만으로는 마치지 않는다.
- **KIS-CANDLE-12**: 한 번의 조회가 요청을 200번 보내도 끝나지 않으면 `Decode` 오류다. 분봉에도 적용한다.

### 일, 주, 월, 년 봉의 응답

- **KIS-CANDLE-20**: 응답의 `output2` 배열의 줄마다 다음 항목을 읽어 `Candle`을 만든다. 다른 항목은 읽지 않으며, 없거나 모양이 달라도 영향을 받지 않는다.

  | `Candle` | 응답 항목 |
  |---|---|
  | `date` | `stck_bsop_date` (`YYYYMMDD`) |
  | `open` | `stck_oprc` |
  | `high` | `stck_hgpr` |
  | `low` | `stck_lwpr` |
  | `close` | `stck_clpr` |
  | `volume` | `acml_vol` |
  | `turnover` | `acml_tr_pbmn` |

- **KIS-CANDLE-21**: 결과는 날짜가 이른 봉부터 차례로 담는다. 같은 날짜의 봉이 둘 있지 않다.
- **KIS-CANDLE-22**: 날짜가 `dates` 밖인 봉은 버린다.
- **KIS-CANDLE-23**: 기간 안의 봉이 최근 것부터 차례로 오지 않으면(앞선 요청의 응답까지 이어서 보아, 날짜가 앞의 봉보다 이르지 않으면) `Decode` 오류다.
- **KIS-CANDLE-24**: `output1`에 `stck_shrn_iscd`(종목 코드)가 없거나 비어 있으면 `NotFound` 오류다. 다른 항목의 모양보다 먼저 본다. 빈 목록을 돌려주지 않는다.
- **KIS-CANDLE-25**: `output1`의 `stck_shrn_iscd`가 요청한 종목 코드와 다르면 `Decode` 오류다.
- **KIS-CANDLE-26**: KIS-CANDLE-20의 항목이 없거나, 문자열이 아니거나, 날짜나 십진 표기가 아니거나, 타입의 범위를 벗어나면 `Decode` 오류다. 기간 밖이라 버릴 봉에도 적용한다. 오류 메시지에는 항목의 이름만 넣고 값은 넣지 않는다. 값은 문자열에서 십진 타입으로 바로 바꾼다(ADR-0005).
- **KIS-CANDLE-27**: `output1`이 없거나 객체가 아니면, `output2`가 없거나 배열이 아니면, `output2`의 줄이 객체가 아니면 `Decode` 오류다. 분봉에도 적용한다.
- **KIS-CANDLE-28**: `Candle`과 `MinuteCandle`은 `Clone`, `Debug`, `PartialEq`, `Eq`이고 `CandlePeriod`는 거기에 `Copy`와 `Hash`를 더한다. 모두 `#[non_exhaustive]`다.

### 분봉

- **KIS-CANDLE-30**: 요청은 `GET /uapi/domestic-stock/v1/quotations/inquire-time-dailychartprice`, `tr_id` `FHKST03010230`이며 조회 요청으로 보낸다. 쿼리는 `FID_INPUT_ISCD`, `FID_COND_MRKT_DIV_CODE`, `FID_INPUT_DATE_1`(날짜, `YYYYMMDD`), `FID_INPUT_HOUR_1`(이 시각부터 과거로 받는다, `HHMMSS`), `FID_PW_DATA_INCU_YN`(`N`), `FID_FAKE_TICK_INCU_YN`(빈 값)이다. 첫 요청의 `FID_INPUT_HOUR_1`은 `235959`다.
- **KIS-CANDLE-31**: 응답의 `output2`가 120줄이고 모두 요청한 날의 봉이면, 그중 가장 이른 봉의 1분 전을 `FID_INPUT_HOUR_1`로 삼아 다시 요청한다. 120줄보다 적거나, 다른 날의 봉이 섞였거나, 가장 이른 봉이 그날의 `00:00`에 시작하면 조회를 마친다.
- **KIS-CANDLE-32**: `output2`의 줄마다 다음 항목을 읽어 `MinuteCandle`을 만든다. `start`는 `stck_bsop_date`의 날짜와 `stck_cntg_hour`의 시각을 한국 시각으로 읽은 시점이다(ADR-0015).

  | `MinuteCandle` | 응답 항목 |
  |---|---|
  | `start` | `stck_bsop_date` (`YYYYMMDD`), `stck_cntg_hour` (`HHMMSS`) |
  | `open` | `stck_oprc` |
  | `high` | `stck_hgpr` |
  | `low` | `stck_lwpr` |
  | `close` | `stck_prpr` |
  | `volume` | `cntg_vol` |

- **KIS-CANDLE-33**: `stck_bsop_date`가 요청한 날이 아닌 봉은 버린다. 거래가 없던 날의 결과는 빈 목록이다.
- **KIS-CANDLE-34**: 결과는 시작 시각이 이른 봉부터 차례로 담는다. 같은 시각의 봉이 둘 있지 않다.
- **KIS-CANDLE-35**: 그날의 봉이 최근 것부터 차례로 오지 않으면(앞선 요청의 응답까지 이어서 보아, 시작 시각이 앞의 봉보다 이르지 않으면) `Decode` 오류다.
- **KIS-CANDLE-36**: `output1`에 `hts_kor_isnm`(종목 이름)이 없거나 비어 있으면 `NotFound` 오류다. 다른 항목의 모양보다 먼저 본다. 이 응답에는 종목 코드가 없다.
- **KIS-CANDLE-37**: KIS-CANDLE-32의 항목이 없거나, 문자열이 아니거나, 날짜·시각이나 십진 표기가 아니거나, 타입의 범위를 벗어나면 `Decode` 오류다. 다른 날의 봉이라 버릴 줄에도 적용한다. 오류 메시지에는 항목의 이름만 넣는다.
- **KIS-CANDLE-38**: 여러 번의 요청 중 하나가 실패하면 그때까지 받은 봉을 돌려주지 않고 그 오류를 돌려준다. 일, 주, 월, 년 봉에도 적용한다.

## 오류

| 상황 | 분류 |
|---|---|
| 없는 종목, 또는 고른 거래소에서 거래되지 않는 종목 | `NotFound` |
| 한국 시장이 아닌 종목, 모르는 거래소 | `Unsupported` |
| 연도가 1~9999 밖인 날짜 | `InvalidRequest` |
| 응답의 항목이 없거나 모양이 다름, 다른 종목의 응답, 순서가 어긋난 봉, 끝나지 않는 응답 | `Decode` |
| 그 밖 | [kis-http](kis-http.md)의 분류 |

## 경계 조건

- **봉의 날짜**: 일봉은 그날입니다. 주봉은 그 주의 첫 거래일입니다(월요일이 휴장이면 화요일). 월봉과 년봉은 그 기간의 마지막 거래일이며, 아직 끝나지 않은 기간이면 가장 최근 거래일입니다. 한국투자증권이 주는 값 그대로입니다(실측 2026-12-21).
- **기간에 걸친 주봉과 월봉**: 봉이 기간에 드는지는 봉의 날짜로 정합니다. 3월 10일부터 20일까지의 월봉을 물으면 3월의 봉(날짜가 3월 31일)은 기간 밖이라 빈 목록입니다. 한 달의 봉을 받으려면 그 달의 마지막 날까지 기간에 넣습니다.
- **끝나지 않은 봉**: 오늘의 일봉, 이번 주·달·해의 봉은 조회한 시점까지의 값입니다. 장중에는 종가가 현재가입니다.
- **빠져서 오는 봉**: 기간의 끝이 오늘이면 월봉과 년봉의 응답에서 가장 오래된 봉 하나가 빠져 옵니다(실측 2026-12-21). 그래서 응답이 한 번에 담는 100개보다 적게 와도 끝내지 않고, 기간 안의 봉이 없는 응답이 올 때까지 이어서 묻습니다(KIS-CANDLE-11). 그 대가로 조회마다 요청이 한 번쯤 더 나갑니다.
- **요청의 수와 걸리는 시간**: 일봉은 요청 한 번에 100개씩 받습니다. 10년치 일봉은 요청 26번쯤이고, 요청 간격이 1초인 모의투자에서는 그만큼 걸립니다. 200번(일봉 약 80년치)을 넘는 기간은 나누어 묻습니다.
- **거래가 없던 기간**: 휴장일만 든 기간, 아직 오지 않은 기간, 상장 전의 기간은 빈 목록입니다. 오류가 아닙니다.
- **분봉이 있는 시간**: 한국거래소(`J`)의 2026-12-18 하루는 09:00부터 15:19까지, 15:30, 16:00부터 19:59까지 621개였고, 넥스트레이드(`NX`)는 08:00부터 19:59까지 690개였습니다. hoga는 시간대로 거르지 않고 받은 대로 돌려줍니다. 체결이 없던 1분에 봉이 오는지는 재지 못했습니다.
- **끝나지 않은 분봉**: 오늘의 분봉을 장중에 물으면 마지막 봉은 지금 만들어지는 중인 봉입니다.
- **분봉을 볼 수 있는 과거**: 석 달 전(2026-09-21)의 분봉이 조회되었습니다. 얼마나 먼 과거까지 되는지는 재지 못했습니다. 공식 문서는 1년이라고 합니다.
- **`low <= open, close <= high`**: hoga는 검사하지 않습니다. 증권사의 값을 그대로 전합니다.
- **중간에 실패한 조회**: 받은 만큼 돌려주지 않습니다(KIS-CANDLE-38). 일부만 받은 봉을 전부로 잘못 쓰는 일을 막기 위해서입니다.

## 검증 방법

가짜 서버로 요청의 모양, 이어 받는 순서, 응답의 해석을 시험합니다. 응답 자료는 실측한 응답에서 값만 남긴 것입니다. 실제 모의투자 서버에는 예제 `candles`로 확인합니다.

## 열린 질문

- 실전 서버에서도 응답의 모양과 한 번에 담는 개수(100개, 120개)가 같은지.
- 통합(`UN`)의 일, 주, 월, 년 봉이 어떻게 오는지. 분봉은 확인했습니다.
- 체결이 없던 1분, 거래 정지 종목, 상장 첫날의 봉.
- 가장 오래된 봉이 빠지는 현상이 장이 끝난 뒤에도 같은지.
- 넥스트레이드에서 거래되지 않는 종목의 분봉 응답이 없는 종목과 같은 모양인지.
