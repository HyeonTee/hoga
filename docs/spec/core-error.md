# 오류

- 상태: 구현됨
- 관련 ADR: ADR-0007, ADR-0010, ADR-0011

## 범위

모든 증권사 크레이트가 함께 쓰는 오류 타입 `Error`, 분류 `ErrorKind`, 증권사의 원본 오류 `BrokerError`를 다룹니다. 증권사의 응답을 어느 분류로 바꾸는지는 각 증권사의 명세가 정합니다.

## 공개 API

```rust
pub struct Error { /* 비공개 */ }

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self;
    pub fn with_broker(self, broker: BrokerError) -> Self;
    pub fn with_source(self, source: impl std::error::Error + Send + Sync + 'static) -> Self;
    pub fn kind(&self) -> ErrorKind;
    pub fn broker(&self) -> Option<&BrokerError>;
    pub fn http_status(&self) -> Option<u16>;
    pub fn is_timeout(&self) -> bool;
    pub fn is_connect(&self) -> bool;
    pub fn is_retryable(&self) -> bool;
    pub fn order_definitely_not_placed(&self) -> bool;
    pub fn order_sent_at(&self) -> Option<jiff::Timestamp>;
}

#[non_exhaustive]
pub enum ErrorKind { Auth, RateLimited, InvalidRequest, NotFound, OrderRejected, OrderOutcomeUnknown,
                     MarketClosed, Unsupported, Transport, Configuration, Storage, Decode, Other }

pub struct BrokerError { /* 증권사 이름, 코드, 메시지, HTTP 상태 */ }

impl BrokerError {
    pub fn new(broker: &'static str, code: impl Into<String>, message: impl Into<String>, http_status: Option<u16>) -> Self;
    pub fn broker(&self) -> &'static str;
    pub fn code(&self) -> &str;
    pub fn message(&self) -> &str;
    pub fn http_status(&self) -> Option<u16>;
}
impl Display for BrokerError { /* "코드: 메시지" */ }
impl std::error::Error for BrokerError {}

// 증권사 구현만 쓰는 것 (hoga_core::broker)
pub trait ErrorExt {
    fn order_not_placed(self) -> Self;
    fn with_order_sent_at(self, at: jiff::Timestamp) -> Self;
    fn with_http_status(self, status: u16) -> Self;
    fn timed_out(self) -> Self;
    fn not_connected(self) -> Self;
}
```

## 요구 사항

- **CORE-ERROR-1**: `Error`는 분류, 메시지, 증권사의 원본 오류, HTTP 상태, 원인을 담는다. 메시지와 원인에는 비밀값, 계좌번호, 응답 본문을 넣지 않는다(ADR-0011).
- **CORE-ERROR-2**: `is_retryable`은 분류가 `RateLimited`나 `Transport`일 때만 참이다. 분류를 더하면 이 판단을 고치기 전에는 컴파일되지 않는다(모든 분류를 적은 `match`).
- **CORE-ERROR-3**: "주문이 확실히 접수되지 않았다"는 표시는 증권사 구현만 `broker::ErrorExt::order_not_placed`로 붙일 수 있다. `OrderOutcomeUnknown` 오류에는 붙지 않는다. 표시가 없는 오류는 결과를 모른다는 뜻이다(ADR-0007).
- **CORE-ERROR-4**: `http_status`는 응답을 받았을 때의 HTTP 상태 코드다. 증권사가 판정할 수 있는 오류를 보내지 않은 경우(게이트웨이의 502 등)에도 남는다. `with_broker`로 원본 오류를 붙이면 그 상태 코드가 함께 남는다.
- **CORE-ERROR-5**: `BrokerError`는 어느 증권사의 오류인지를 담는다. 같은 코드도 증권사마다 뜻이 다르기 때문이다. `Display`는 `코드: 메시지`이고, `Error`의 `Display`는 그것을 덧붙인다.
- **CORE-ERROR-6**: `Error`는 복제할 수 있고, 복제본은 원본의 모든 내용을 담는다. `Send`이고 `Sync`다.
- **CORE-ERROR-7**: `is_timeout`과 `is_connect`는 증권사 구현이 `ErrorExt::timed_out`, `not_connected`로 표시한 통신 실패에서만 참이다.
- **CORE-ERROR-8**: `order_sent_at`은 주문, 정정, 취소 요청을 보내기 시작한 시각이다. 증권사 구현이 `ErrorExt::with_order_sent_at`으로 붙인 오류에서만 값이 있다. 결과를 모르는 주문을 주문 내역과 대조하는 데 쓴다(ADR-0007). 오류가 주문의 내용을 담지 않는 것은 주문 타입이 아직 증권사 크레이트에 있고(ADR-0002), 그 내용은 주문을 낸 쪽이 이미 갖고 있기 때문이다.

## 열린 질문

없음.
