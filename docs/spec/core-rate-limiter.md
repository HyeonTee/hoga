# 호출 제한기

- 상태: 초안
- 관련 ADR: ADR-0002, ADR-0007, ADR-0009
- 증권사 사실: [docs/brokers/kis.md](../brokers/kis.md)의 "호출 제한"

## 요구 사항별 상태

| 상태 | 요구 사항 |
|---|---|
| 구현됨 | CORE-RATE-1~8, 10~13, 20~27, 30~32 |
| 구현 전 | 지표로 대기를 드러내는 것(ADR-0009). 지표를 내보내는 방법이 정해지지 않았습니다. 지금은 `tracing`과 `acquire`의 반환값으로만 드러납니다 |

## 범위

다루는 것:

- 요청 사이의 간격을 지키는 방법
- 기다리는 요청이 나가는 순서
- 같은 키를 쓰는 클라이언트 사이의 공유

다루지 않는 것:

- 증권사와 환경별 기본 간격. 증권사 명세와 `docs/brokers/`에서 정합니다.
- 기본값보다 빠른 간격을 골랐을 때의 경고. 기본값을 아는 증권사 크레이트의 빌더가 합니다.
- 증권사가 호출 제한으로 거부한 뒤의 재시도. 요청을 보내는 계층에서 다룹니다([kis-http](kis-http.md)).
- 여러 프로세스 사이의 조율(ADR-0009).
- 실시간 연결의 구독 한도.

## 공개 API

`hoga-core`에 있습니다.

```rust
/// 요청 사이에 두는 최소 간격.
pub struct RateLimit { /* 0보다 길고 1시간 이하인 간격 */ }

impl RateLimit {
    pub fn every(interval: Duration) -> Result<Self>;
    pub fn per_second(count: NonZeroU32) -> Self;
    pub fn interval(&self) -> Duration;
}

/// 기다리는 요청 사이의 순서.
#[non_exhaustive]
pub enum Priority { Normal, Urgent }

/// 바로 나갈 수 없을 때의 동작.
#[non_exhaustive]
pub enum WhenLimited { Wait, Reject }

// hoga_core::broker. 증권사 크레이트를 구현할 때 쓴다.
/// 제한기 하나를 가리키는 이름. 증권사, 환경, 앱 키의 지문, 접속 주소.
pub struct SharedKey { /* 증권사, 환경, 앱 키의 지문, 접속 주소 */ }

impl SharedKey {
    pub fn new(token_key: &TokenKey, base_url: &str) -> Self;
}

#[derive(Clone)]
pub struct RateLimiter { /* ... */ }

impl RateLimiter {
    /// 같은 이름으로 만든 제한기와 상태를 공유한다.
    pub fn shared(key: SharedKey, limit: RateLimit) -> Self;
    /// 누구와도 공유하지 않는다. 테스트용.
    pub fn isolated(limit: RateLimit) -> Self;
    /// 제한하지 않는다. 테스트용.
    pub fn unlimited() -> Self;
    pub fn when_limited(self, mode: WhenLimited) -> Self;
    pub fn limit(&self) -> Option<RateLimit>;
    /// 차례를 기다린다. 기다린 시간을 돌려준다.
    pub async fn acquire(&self, priority: Priority) -> Result<Duration>;
}
```

`SharedKey`와 등록부(`SharedRegistry<T>`)는 제한기만의 것이 아닙니다. 같은 키를 쓰는 클라이언트가 함께 써야 하는 다른 상태(토큰 발급 상태, [kis-auth](kis-auth.md))도 같은 이름과 같은 방식으로 공유합니다(ADR-0009). 둘 다 증권사 크레이트를 구현할 때만 쓰므로 `hoga_core::broker` 모듈에 있고, 증권사 크레이트는 다시 내보내지 않습니다.

```rust
// hoga_core::broker
pub struct SharedRegistry<T> { /* 이름에서 상태로 가는 약한 참조 */ }

impl<T> SharedRegistry<T> {
    pub fn new() -> Self;
    /// 살아 있는 상태가 있으면 그것을, 없으면 새로 만들어 등록한 것을 돌려준다.
    /// 프로세스 전역 `static`으로 둔 등록부에서만 부를 수 있다.
    pub fn get_or_insert_with(&'static self, key: &SharedKey, make: impl FnOnce() -> T) -> Arc<Registered<T>>;
    pub fn contains(&self, key: &SharedKey) -> bool;
}

/// 등록부에 든 상태. `Deref`로 안의 값을 쓴다. 해제되면 등록부에서 자기 항목을 지운다.
pub struct Registered<T> { /* ... */ }

impl<T> Registered<T> {
    /// 어느 등록부에도 들지 않은 상태.
    pub fn unregistered(value: T) -> Arc<Self>;
}
```

항목을 지우는 일은 상태가 해제될 때 저절로 일어나므로, 상태를 만드는 쪽이 따로 정리 함수를 부르지 않습니다.

`Priority::Urgent`는 주문, 정정, 취소에 씁니다. 증권사 크레이트가 요청의 종류를 우선순위로 옮깁니다.

## 요구 사항

"차례"는 `acquire`가 성공으로 끝나는 것을 말합니다.

### 간격

- **CORE-RATE-1**: 쉬고 있던 제한기의 첫 `acquire`는 기다리지 않고 차례를 받는다.
- **CORE-RATE-2**: 한 제한기에서 연이은 두 차례의 시각은 간격 이상 떨어져 있다. 우선순위와 무관하다.
- **CORE-RATE-3**: 쓰지 않은 시간은 쌓이지 않는다. 오래 쉰 뒤에도 차례는 한 번에 하나씩, 간격을 두고 나간다.
- **CORE-RATE-4**: `acquire`는 기다린 시간을 돌려준다. 기다리지 않았으면 0이다.
- **CORE-RATE-5**: `acquire`가 기다렸으면 기다린 시간과 우선순위를 `tracing`의 `debug` 이벤트로 남긴다.
- **CORE-RATE-6**: `RateLimit::every`는 간격이 0이거나 1시간보다 길면 `Configuration` 오류를 돌려준다. 다음 차례의 시각을 계산하다 넘치는 일이 없게 하기 위해서다. 그래도 넘치는 계산은 패닉하지 않고 먼 미래로 맞춘다.
- **CORE-RATE-7**: `RateLimiter::unlimited()`의 `acquire`는 항상 기다리지 않고 차례를 받는다.
- **CORE-RATE-8**: 차례를 받은 뒤의 일은 제한기가 알지 못한다. 요청이 얼마나 걸리든, 실패하든, 다음 차례의 시각은 바뀌지 않는다.

### 순서

- **CORE-RATE-10**: 기다리는 요청 중 `Urgent`가 `Normal`보다 먼저 차례를 받는다. 나중에 온 `Urgent`도 먼저 기다리던 `Normal`을 앞선다.
- **CORE-RATE-11**: 같은 우선순위 안에서는 먼저 `acquire`를 부른 쪽이 먼저 차례를 받는다.
- **CORE-RATE-12**: 기다리던 `acquire`의 future가 버려지면 그 요청은 줄에서 빠진다. 차례를 쓰지 않으며, 뒤에서 기다리던 요청은 그 요청이 없었던 것과 같은 시각에 차례를 받는다.
- **CORE-RATE-13**: `WhenLimited::Reject`인 제한기의 `acquire`는 바로 차례를 받을 수 없으면 기다리지 않고 `RateLimited` 오류를 돌려준다. 줄에 서지 않으며 다른 요청의 차례를 늦추지 않는다. 이 설정은 핸들마다 따로이고, 상태를 공유하는 다른 핸들에는 영향을 주지 않는다.

### 공유

- **CORE-RATE-20**: 같은 `SharedKey`로 `shared`를 부르면 같은 상태를 쓰는 제한기를 얻는다. 한쪽이 받은 차례는 다른 쪽의 다음 차례를 간격만큼 늦춘다.
- **CORE-RATE-21**: `SharedKey`는 증권사, 환경, 앱 키의 지문, 접속 주소 중 하나라도 다르면 다른 이름이다. 다른 이름의 제한기는 서로 영향을 주지 않는다.
- **CORE-RATE-22**: 복제한 제한기는 원본과 상태를 공유한다.
- **CORE-RATE-23**: 한 이름의 제한기와 그 복제본이 모두 해제되면 상태도 해제된다. 그 뒤에 같은 이름으로 만든 제한기는 쉬고 있는 새 상태에서 시작한다.
- **CORE-RATE-24**: 등록부는 해제된 상태의 항목을 남겨 두지 않는다. 서로 다른 이름을 만들고 해제하기를 반복해도 등록부가 커지지 않는다.
- **CORE-RATE-25**: 이미 있는 이름으로 `shared`를 부르면서 다른 간격을 주면, 공유 상태는 둘 중 긴 간격을 쓴다. 간격이 달랐다는 사실을 `tracing`에 경고로 남긴다. 상태가 살아 있는 동안 간격은 짧아지지 않는다.
- **CORE-RATE-26**: `isolated`와 `unlimited`로 만든 제한기는 등록부에 들어가지 않으며, 같은 이름의 `shared` 제한기와도 상태를 공유하지 않는다.
- **CORE-RATE-27**: `SharedKey`의 `Debug` 출력에는 앱 키가 들어가지 않는다.

### 동시성

- **CORE-RATE-30**: `RateLimiter`는 `Send`이고 `Sync`이며, `acquire`의 future는 `Send`다.
- **CORE-RATE-31**: 여러 작업이 동시에 `acquire`를 불러도 CORE-RATE-2가 성립한다.
- **CORE-RATE-32**: 제한기는 백그라운드 작업을 만들지 않는다. 기다리는 요청이 없으면 하는 일이 없다.

## 오류

| 상황 | 분류 |
|---|---|
| `RateLimit::every`에 0이거나 1시간보다 긴 간격 | `Configuration` |
| `Reject` 설정에서 바로 차례를 받을 수 없음 | `RateLimited` |

`Wait` 설정의 `acquire`는 오류를 돌려주지 않습니다. `acquire`의 오류에는 "주문이 확실히 접수되지 않음" 표시가 없습니다. 그 표시는 요청을 보내는 계층이 붙입니다(KIS-HTTP-44).

## 경계 조건

- **조회의 굶주림**: `Urgent`가 간격마다 계속 들어오면 `Normal`은 차례를 받지 못합니다(ADR-0009의 결과). 기다린 시간은 CORE-RATE-4와 CORE-RATE-5로 드러납니다.
- **시계**: 간격은 tokio의 단조 시계로 잽니다. 시스템 시각이 바뀌어도 영향이 없습니다. tokio 런타임의 시간 기능이 켜져 있어야 하며(ADR-0012), 꺼진 런타임에서 기다려야 하는 `acquire`는 tokio가 패닉합니다.
- **서로 다른 런타임**: 한 프로세스의 여러 런타임이 같은 이름의 제한기를 써도 상태는 하나입니다.
- **줄의 길이**: 기다리는 요청의 수에는 제한이 없습니다. 요청마다 기다리는 시간은 앞에 선 요청의 수에 간격을 곱한 만큼입니다.
- **줄에서 빠지기**: 기다리던 요청이 버려지면 자기 자리를 지웁니다. 줄의 번호는 늘어나기만 하므로 이진 탐색으로 찾으며, 줄의 맨 앞이었을 때만 다음 요청을 깨웁니다.
- **맨 앞의 요청이 멈춘 경우**: 차례는 줄의 맨 앞에 선 요청이 깨어나 가져가야 나갑니다. 맨 앞의 요청을 기다리는 작업이 오래 실행되지 않으면(예: 바쁜 런타임) 뒤의 요청도 그만큼 늦어집니다. 버려진 요청은 곧바로 빠지므로 이 지연은 실행이 밀린 경우에만 생깁니다.
- **간격이 다른 두 클라이언트**: CORE-RATE-25에 따라 긴 쪽으로 맞춰집니다. 간격을 짧게 준 클라이언트는 자신이 고른 것보다 느려집니다. 안전한 쪽으로 틀리기 위한 선택입니다.
- **증권사의 처리 지연**: 제한기는 보내는 시각의 간격만 지킵니다. 증권사가 요청을 늦게 처리해 뒤의 요청과 겹쳐 세면 거부가 나올 수 있습니다([kis](../brokers/kis.md)). 이 경우의 재시도는 요청을 보내는 계층이 합니다.

## 검증 방법

시간에 관한 요구 사항은 tokio의 멈춘 시계(`start_paused`)로 시험합니다. 실제로 기다리지 않으므로 시각을 정확히 비교할 수 있습니다. 등록부를 쓰는 시험은 시험마다 다른 이름을 써서 서로 영향을 주지 않습니다.

## 열린 질문

- 장중에 처리 지연이 클 때 "전송 시각 기준 1초 간격"이 충분한지. 장외에는 30건 모두 성공했지만 장중에는 재지 않았습니다. 부족하면 동시에 진행 중인 요청 수를 제한하는 설정을 더합니다.
- 증권사가 호출 제한으로 거부했을 때 제한기가 스스로 간격을 늘려야 하는지. 지금은 조회의 재시도 간격에만 맡깁니다.
- 증권사가 기능별로 다른 한도를 두는 경우의 표현(ADR-0009의 열린 질문).
