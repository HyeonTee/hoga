# 모드와 환경

- 상태: 구현됨
- 관련 ADR: ADR-0006

## 범위

클라이언트의 모드(환경과 주문 권한)를 나타내는 타입을 다룹니다. 모드를 고르는 빌더는 각 증권사의 클라이언트 명세(예: [kis-client](kis-client.md))가 다룹니다.

`hoga-core`의 `mode` 모듈에 있고, 자주 쓰는 모드와 trait은 크레이트 최상위에서도 내보냅니다.

## 공개 API

```rust
pub enum Paper {}
pub enum LiveReadOnly {}
pub enum LiveTrading {}

/// 환경. 인증 정보의 타입 매개변수로 쓰인다.
pub trait Environment { const NAME: &'static str; const LIVE: bool; }
pub enum PaperEnvironment {}
pub enum LiveEnvironment {}

/// 주문 권한.
pub trait OrderPermission { const ALLOWED: bool; }
pub enum Permitted {}
pub enum Forbidden {}

pub trait Mode {
    type Environment: Environment;
    type Orders: OrderPermission;
    const NAME: &'static str;
    const LIVE: bool = <Self::Environment as Environment>::LIVE;
    const ALLOWS_ORDERS: bool = <Self::Orders as OrderPermission>::ALLOWED;
}

pub trait OrdersAllowed: Mode<Orders = Permitted> {}
impl<M: Mode<Orders = Permitted>> OrdersAllowed for M {}
```

## 요구 사항

- **CORE-MODE-1**: 모드는 `Paper`, `LiveReadOnly`, `LiveTrading` 셋뿐이다. `Mode`, `Environment`, `OrderPermission`은 hoga 밖에서 구현할 수 없다.
- **CORE-MODE-2**: `Paper`의 환경은 `PaperEnvironment`, `LiveReadOnly`와 `LiveTrading`의 환경은 `LiveEnvironment`다. `Mode::LIVE`는 환경에서 정해진다.
- **CORE-MODE-3**: `Paper`와 `LiveTrading`의 주문 권한은 `Permitted`, `LiveReadOnly`는 `Forbidden`이다. `OrdersAllowed`는 주문 권한이 `Permitted`인 모드에만 구현되며, `Mode::ALLOWS_ORDERS`는 주문 권한에서 정해진다. 그래서 `ALLOWS_ORDERS`와 `OrdersAllowed`는 어긋날 수 없다.
- **CORE-MODE-4**: 모드와 환경, 주문 권한은 값이 없는 타입이다. 실행 중에는 아무 비용도 없다.

## 검증 방법

`LiveReadOnly`가 `OrdersAllowed`가 아님은 `compile_fail` 예제로, `Paper`와 `LiveTrading`이 그렇다는 것은 짝을 이루는 컴파일되는 예제로 확인합니다.

## 열린 질문

없음.
