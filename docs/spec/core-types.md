# 종목, 거래소, 십진 타입

- 상태: 초안
- 관련 ADR: ADR-0002, ADR-0004, ADR-0005
- 증권사 사실: [docs/brokers/kis.md](../brokers/kis.md)

## 요구 사항별 상태

| 상태 | 요구 사항 |
|---|---|
| 구현됨 | CORE-TYPE-1~7, 10~13, 20~34, 40~45, 50~52 |
| 구현 전 | 가격을 호가 단위에 맞추는 함수(ADR-0005) |

## 범위

다루는 것:

- 종목 `Symbol`과 시장 `Market`
- 거래소 `Venue`와 시세의 범위 `QuoteSource`
- 가격 `Price`, 수량 `Quantity`, 금액 `Amount`, 가격 차이 `PriceChange`, 백분율 `Percent`

다루지 않는 것:

- 주문의 라우팅. 주문 명세에서 다룹니다.
- 호가 단위. ADR-0005에 따라 선택 기능으로 따로 둡니다.
- 해외 주식의 시장과 통화.

모두 `hoga-core`에 있고 증권사 크레이트가 다시 내보냅니다.

## 공개 API

```rust
#[non_exhaustive]
pub enum Market { Kr }

/// 종목. 거래소를 담지 않는다. 복사할 수 있다.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Symbol { /* 시장과 종목 코드 */ }

impl Symbol {
    pub fn kr(code: &str) -> Result<Self>;
    pub fn market(&self) -> Market;
    pub fn code(&self) -> &str;
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Venue { Krx, Nxt }

/// 주문을 어디로 보낼지. 기본값은 한국거래소다.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Routing { Venue(Venue), Smart }

/// 시세가 어느 범위의 거래를 담는지.
#[non_exhaustive]
pub enum QuoteSource { Venue(Venue), Consolidated }

/// 계좌번호. 출력할 때 뒤의 네 자리만 보인다.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccountId { /* 숫자만 */ }

impl AccountId {
    pub fn new(text: &str) -> Result<Self>;
    /// 전체 번호. 붙임표 없이 숫자만이다.
    pub fn expose(&self) -> &str;
}
impl FromStr for AccountId { /* new와 같다 */ }
impl Debug for AccountId { /* AccountId(****7801) */ }
impl Display for AccountId { /* ****7801 */ }

pub struct Price { /* 0 이상 */ }
pub struct Quantity { /* 0 이상 */ }
pub struct Amount { /* 부호 있음 */ }
pub struct PriceChange { /* 부호 있음 */ }
pub struct Percent { /* 부호 있음. 3.91은 3.91% */ }

// 다섯 타입에 공통
impl Price {
    pub const ZERO: Self;
    pub fn as_decimal(&self) -> Decimal;
}
impl FromStr for Price { /* ... */ }

// 범위가 있는 Price와 Quantity
impl Price {
    pub fn new(value: Decimal) -> Result<Self>;
    pub fn checked_add(self, other: Self) -> Option<Self>;
    pub fn checked_sub(self, other: Self) -> Option<Self>;
}
impl TryFrom<Decimal> for Price { /* ... */ }
impl From<u32> for Price { /* ... */ }

// 부호 있는 Amount, PriceChange, Percent. 모든 Decimal을 받으므로 실패하지 않는다.
impl Amount {
    pub fn new(value: Decimal) -> Self;
}
impl From<Decimal> for Amount { /* ... */ }
impl From<i32> for Amount { /* i64, u32도 */ }
impl Default for Amount { /* 0 */ }

impl Mul<Quantity> for Price { type Output = Amount; }
impl Sub for Price { type Output = PriceChange; }
```

## 요구 사항

### 종목

- **CORE-TYPE-1**: `Symbol::kr`은 종목 코드가 1자 이상 12자 이하이고 ASCII 숫자와 영문 대문자로만 이루어졌을 때 종목을 만든다. 그 밖에는 `InvalidRequest` 오류다.
- **CORE-TYPE-2**: 종목 코드는 받은 그대로 보관한다. 숫자로 바꾸지 않고, 앞의 0을 지우지 않으며, 대소문자를 바꾸지 않는다.
- **CORE-TYPE-3**: `Symbol`은 거래소를 담지 않는다. 같은 시장의 같은 코드는 어디서 만들었든 같은 종목이다(`Eq`, `Hash`). 정렬은 시장, 종목 코드의 문자열 순서다.
- **CORE-TYPE-4**: `Symbol`의 `Display`는 종목 코드만 출력한다. `Debug`는 시장과 코드를 출력한다.
- **CORE-TYPE-5**: `Symbol`은 `Copy`다. 만들거나 복사할 때 힙을 쓰지 않는다.
- **CORE-TYPE-6**: `Symbol`은 문자열로 직렬화되지 않는다. 직렬화 형식은 시장을 어떻게 적을지 정한 뒤에 제공한다.
- **CORE-TYPE-7**: `Market`, `Venue`, `QuoteSource`는 항목을 추가할 수 있는 enum이다(`#[non_exhaustive]`).

### 거래소

- **CORE-TYPE-10**: `Venue`는 `Krx`와 `Nxt`다.
- **CORE-TYPE-11**: `QuoteSource`는 한 거래소(`Venue(Venue)`)이거나 여러 거래소를 합친 것(`Consolidated`)이다. 기본값은 `Venue(Venue::Krx)`다(ADR-0004).
- **CORE-TYPE-12**: `QuoteSource`에는 자동주문전송(SOR)에 해당하는 값이 없다. 주문의 라우팅과 시세의 범위는 서로 다른 타입이다.
- **CORE-TYPE-13**: `Venue`는 정렬할 수 있다(`Ord`). 순서는 선언 순서이며 뜻은 없다. 지도의 키로 쓰기 위해서다.

### 주문의 라우팅

- **CORE-TYPE-50**: `Routing`은 주문을 어디로 보낼지다. 특정 거래소(`Venue(Venue)`)이거나 증권사의 자동주문전송에 맡기는 것(`Smart`)이다(ADR-0004). `From<Venue>`가 있다.
- **CORE-TYPE-51**: `Routing`의 기본값은 `Venue(Venue::Krx)`다. 자동주문전송은 사용자가 명시해야 한다.
- **CORE-TYPE-52**: `Routing`은 `Clone`, `Copy`, `Debug`, `PartialEq`, `Eq`, `Hash`이고 `#[non_exhaustive]`다. `QuoteSource`와는 서로 바뀌지 않는 다른 타입이다(CORE-TYPE-12).

### 십진 타입

- **CORE-TYPE-20**: 다섯 타입의 값은 십진수로 정확히 보관한다. 부동소수점을 거치지 않는다.
- **CORE-TYPE-21**: `Price`와 `Quantity`는 0 이상 100조(10¹⁴) 이하의 값만 받는다. 벗어나면 `InvalidRequest` 오류다.
- **CORE-TYPE-22**: `Amount`, `PriceChange`, `Percent`는 모든 십진수를 받으므로 `Decimal`에서 만드는 일은 실패하지 않는다(`new`는 값을 바로 돌려준다). 다섯 타입 모두 음의 0(`-0`)은 0으로 바꿔 보관하므로 `-0`으로 출력되지 않으며, `Price`와 `Quantity`도 음의 0을 거부하지 않는다.
- **CORE-TYPE-23**: 문자열에서 만들 때는 부호(`-`만), 숫자, 소수점 하나로 이루어진 표기만 받는다. 빈 문자열, 공백, `+`, 지수 표기, 자릿수 구분자, 소수점만 있는 표기는 `InvalidRequest` 오류다.
- **CORE-TYPE-24**: 소수 자릿수가 28자리를 넘는 표기는 반올림하지 않고 `InvalidRequest` 오류로 거부한다.
- **CORE-TYPE-25**: `f64`와 `f32`에서 만드는 방법은 없다.
- **CORE-TYPE-26**: `Display`는 값을 십진 표기로 출력한다. 받은 소수 자릿수를 유지한다(`178311.97`, `3.90`).
- **CORE-TYPE-27**: 두 값의 비교는 수의 크기로 한다. `3.9`와 `3.90`은 같다.
- **CORE-TYPE-28**: 직렬화하면 JSON 숫자가 아닌 문자열이 된다. 역직렬화는 문자열만 받으며 CORE-TYPE-23을 따른다.
- **CORE-TYPE-29**: `rust_decimal::Decimal`이 공개 API에 나타나는 곳은 `new`, `as_decimal`, `TryFrom<Decimal>`, `From<Decimal>`뿐이다(ADR-0005). 사용자가 같은 판의 `rust_decimal`을 쓸 수 있도록 `hoga_core::rust_decimal`로 다시 내보낸다.

### 연산

- **CORE-TYPE-30**: `Price × Quantity`는 `Amount`다. CORE-TYPE-21의 범위 덕분에 넘치지 않는다. 곱의 유효 숫자가 28자리를 넘으면 `Decimal`의 규칙대로 반올림된다.
- **CORE-TYPE-31**: `Price - Price`는 `PriceChange`다. 결과는 음수일 수 있다.
- **CORE-TYPE-32**: 뜻이 없는 연산은 정의하지 않는다. `Price + Quantity`, `Price + Price`, `Quantity × Quantity`는 컴파일되지 않는다.
- **CORE-TYPE-33**: `Amount`의 덧셈과 뺄셈은 `checked_add`와 `checked_sub`로 하며, 넘치면 `None`이다. 패닉하는 연산자는 제공하지 않는다.
- **CORE-TYPE-34**: `Price`와 `Quantity`의 덧셈과 뺄셈도 `checked_add`와 `checked_sub`로 하며, 결과가 CORE-TYPE-21의 범위를 벗어나면(음수 포함) `None`이다.

### 계좌번호

- **CORE-TYPE-40**: `AccountId::new`는 ASCII 숫자와 붙임표(`-`)로 된 문자열을 받는다. 숫자는 8자 이상 20자 이하여야 하고, 붙임표는 숫자 사이에 하나씩만 올 수 있다. 어긋나면 `InvalidRequest` 오류다. 증권사마다 다른 자릿수와 구성은 증권사 크레이트가 검사한다.
- **CORE-TYPE-41**: 붙임표는 표기일 뿐이다. `12345678-01`과 `1234567801`은 같은 계좌이며 같은 해시를 가진다. `expose`는 붙임표 없이 숫자만 돌려준다.
- **CORE-TYPE-42**: `Debug`와 `Display`는 뒤의 네 자리만 보이고 앞은 `****`로 가린다(ADR-0011). 가린 부분의 길이는 번호의 길이와 무관하다. 전체 번호는 `expose`로만 얻는다.
- **CORE-TYPE-43**: `AccountId`는 직렬화되지 않는다. 설정 파일이나 로그에 전체 번호가 실수로 쓰이지 않게 한다.
- **CORE-TYPE-44**: 오류 메시지에는 받은 값이 들어가지 않는다.
- **CORE-TYPE-45**: `AccountId`는 `Clone`, `Eq`, `Hash`, `Ord`이며 맵의 키로 쓸 수 있다. `FromStr`은 `new`와 같다.

## 오류

| 상황 | 분류 |
|---|---|
| 종목 코드의 형식이 틀림 | `InvalidRequest` |
| 계좌번호의 형식이 틀림 | `InvalidRequest` |
| 수의 표기가 틀림, 범위를 벗어남 | `InvalidRequest` |

오류 메시지에는 받은 값을 넣지 않습니다. 계좌번호 같은 값이 잘못 들어왔을 때 기록에 남지 않게 하기 위해서입니다.

증권사의 응답을 이 타입으로 바꾸다 실패한 경우에는 증권사 크레이트가 `Decode` 오류로 바꿉니다.

## 경계 조건

- **종목 코드의 길이**: 국내 주식은 6자이고 ETN은 `Q`가 붙어 7자입니다. 12자는 여유를 둔 상한이며, 해외 주식을 다룰 때 다시 봅니다.
- **없는 종목**: `Symbol`은 형식만 검사합니다. 실제로 있는 종목인지는 증권사에 물어야 알 수 있습니다.
- **0**: 가격 0과 수량 0은 만들 수 있습니다. 장 시작 전의 시가처럼 증권사가 0을 보내는 경우가 있습니다.
- **계좌번호의 가림**: 뒤의 네 자리가 같은 두 계좌는 출력에서 구분되지 않습니다. 한국투자증권은 뒤의 두 자리가 상품 코드라서, 같은 종합계좌의 상품이 다른 계좌는 구분되고 앞 여섯 자리만 다른 계좌는 구분되지 않습니다. 그런 계좌를 함께 쓰는 프로그램은 자신의 별칭을 함께 기록합니다.
- **`Percent`의 단위**: 값은 백분율입니다. `3.91`은 3.91%이며 0.0391이 아닙니다. 증권사가 보내는 표기를 그대로 담습니다.

## 검증 방법

코드 검토로 확인하는 요구 사항: CORE-TYPE-12. 없는 것을 시험으로 보일 수 없어서입니다.

컴파일되지 않아야 하는 것(CORE-TYPE-6, 7, 25, 32, 43)은 공개 문서의 `compile_fail` 예제로 확인합니다.

## 열린 질문

- `Symbol`의 직렬화 형식.
- 해외 주식의 시장 구분(ADR-0004의 열린 질문).
- 100조라는 상한이 해외 상품에서도 충분한지. 가격이 큰 통화(예: 인도네시아 루피아 표시 지수 상품)를 다룰 때 다시 봅니다.
