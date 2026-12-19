# 한국투자증권 클라이언트와 빌더

- 상태: 초안
- 관련 ADR: ADR-0003, ADR-0006, ADR-0008, ADR-0009, ADR-0011, ADR-0016
- 증권사 사실: [docs/brokers/kis.md](../brokers/kis.md)

## 요구 사항별 상태

| 상태 | 요구 사항 |
|---|---|
| 구현됨 | KIS-CLIENT-1~18, 20~24, 30~33 |
| 구현 전 | 기능 trait(`MarketData`, `Account`, `Trading`)의 구현. 각 기능의 명세에서 다룹니다 |

## 범위

다루는 것:

- 클라이언트 `Kis<M>`와 모드
- 빌더의 단계와 설정
- `build()`가 하는 일
- 실전 주문 권한을 낮추는 변환

다루지 않는 것:

- 인증 정보와 토큰. [kis-auth](kis-auth.md)에서 다룹니다.
- 요청을 보내는 방법. [kis-http](kis-http.md)에서 다룹니다.
- 시세, 계좌, 주문의 개별 기능. 각 기능의 명세에서 다룹니다.
- 실시간 연결과 평문 연결의 허용(ADR-0012). 실시간 명세에서 다룹니다.

## 공개 API

모드와 환경 타입은 `hoga-core`에 있고([core-mode](core-mode.md)) `hoga-kis`가 다시 내보냅니다. 빌더의 상태 표시(`NoCredentials` 등)는 `hoga_kis::builder` 모듈에 있습니다.

```rust
// hoga-core (core-mode.md)
pub enum Paper {}
pub enum LiveReadOnly {}
pub enum LiveTrading {}
pub trait Mode { type Environment: Environment; type Orders: OrderPermission; /* ... */ }
pub trait OrdersAllowed: Mode<Orders = Permitted> {}

// hoga-kis
/// 환경이 타입에 들어 있는 인증 정보 (kis-auth.md).
pub struct Credentials<E: Environment> { /* ... */ }

#[derive(Clone)]
pub struct Kis<M: Mode = Paper> { /* ... */ }

impl Kis<Paper> {
    pub fn builder() -> KisBuilder<Paper, NoCredentials, NoTokenStore>;
}

impl Kis<LiveTrading> {
    pub fn read_only(&self) -> Kis<LiveReadOnly>;
}

/// `M`은 모드, `C`는 인증 정보를 넣었는지, `S`는 토큰 저장 방식을 골랐는지.
pub struct KisBuilder<M, C, S> { /* ... */ }

// 모드는 인증 정보를 넣기 전에 고른다.
impl<S> KisBuilder<Paper, NoCredentials, S> {
    pub fn live(self) -> KisBuilder<LiveReadOnly, NoCredentials, S>;
}
impl<S> KisBuilder<LiveReadOnly, NoCredentials, S> {
    pub fn allow_live_orders(self) -> KisBuilder<LiveTrading, NoCredentials, S>;
}

impl<M: Mode, S> KisBuilder<M, NoCredentials, S> {
    pub fn credentials(self, credentials: Credentials<M::Environment>) -> KisBuilder<M, HasCredentials, S>;
    pub fn credentials_from_env(self) -> Result<KisBuilder<M, HasCredentials, S>>;
}

impl<M, C> KisBuilder<M, C, NoTokenStore> {
    pub fn token_in_memory(self) -> KisBuilder<M, C, HasTokenStore>;
    pub fn token_cache_dir(self, dir: impl Into<PathBuf>) -> Result<KisBuilder<M, C, HasTokenStore>>;
    pub fn token_store(self, store: impl TokenStore) -> KisBuilder<M, C, HasTokenStore>;
}

impl<M, C, S> KisBuilder<M, C, S> {
    pub fn base_url(self, url: impl Into<String>) -> Self;
    pub fn connect_timeout(self, timeout: Duration) -> Self;
    pub fn request_timeout(self, timeout: Duration) -> Self;
    pub fn retry(self, policy: RetryPolicy) -> Self;
    pub fn rate_limit(self, limit: RateLimit) -> Self;
    pub fn when_limited(self, mode: WhenLimited) -> Self;
    pub fn rate_limiter(self, limiter: RateLimiter) -> Self;
    pub fn token_refresh_margin(self, margin: Duration) -> Self;
}

impl<M: Mode> KisBuilder<M, HasCredentials, HasTokenStore> {
    pub async fn build(self) -> Result<Kis<M>>;
}
```

## 요구 사항

### 모드

- **KIS-CLIENT-1**: `Kis::builder()`의 모드는 `Paper`다. `.live()`를 호출하면 `LiveReadOnly`, 거기서 `.allow_live_orders()`를 호출하면 `LiveTrading`이 된다(ADR-0006).
- **KIS-CLIENT-2**: `.allow_live_orders()`는 `LiveReadOnly` 빌더에만 있다. `Paper` 빌더에서 호출하는 코드는 컴파일되지 않는다.
- **KIS-CLIENT-3**: `.live()`와 `.allow_live_orders()`는 인증 정보를 넣기 전의 빌더에만 있다. 인증 정보를 넣은 뒤 모드를 바꾸는 코드는 컴파일되지 않는다. 모의투자의 환경 변수에서 읽은 인증 정보로 실전 클라이언트를 만드는 일을 막기 위해서다.
- **KIS-CLIENT-4**: 모드는 `Paper`, `LiveReadOnly`, `LiveTrading` 셋뿐이며 `Mode`를 hoga 밖에서 구현할 수 없다(CORE-MODE-1).
- **KIS-CLIENT-5**: 모드의 환경(CORE-MODE-2)을 따라 접속 주소의 기본값(KIS-HTTP-1), 읽는 환경 변수(KIS-AUTH-2), 토큰의 이름(KIS-AUTH-40), 호출 간격의 기본값(KIS-HTTP-57)이 정해진다.
- **KIS-CLIENT-6**: 주문, 정정, 취소 요청을 보내는 내부 경로는 `Kis<M: OrdersAllowed>`에만 있다(CORE-MODE-3). 그 경로를 쓰는 기능을 `Kis<LiveReadOnly>`로 호출하는 코드는 컴파일되지 않는다. 조회 경로는 모든 모드에 있다.
- **KIS-CLIENT-7**: `Kis<LiveTrading>::read_only()`는 연결, 토큰, rate limiter를 함께 쓰는 `Kis<LiveReadOnly>`를 돌려준다. 요청을 보내지 않는다. `Paper`와 `LiveReadOnly`에는 이 메서드가 없다.
- **KIS-CLIENT-8**: 만들어진 클라이언트의 모드를 `LiveTrading`으로 바꾸는 방법은 없다.
- **KIS-CLIENT-9**: `credentials`는 빌더의 모드와 같은 환경의 인증 정보(`Credentials<M::Environment>`)만 받는다. 모의투자 키(`Credentials::paper`)를 실전 빌더에 넣거나 실전 키를 모의투자 빌더에 넣는 코드는 컴파일되지 않는다(ADR-0006).

### 빌더의 단계

- **KIS-CLIENT-10**: 인증 정보를 넣지 않은 빌더로 `build()`를 호출하는 코드는 컴파일되지 않는다.
- **KIS-CLIENT-11**: 토큰 저장 방식을 고르지 않은 빌더로 `build()`를 호출하는 코드는 컴파일되지 않는다(KIS-AUTH-48).
- **KIS-CLIENT-12**: 인증 정보와 토큰 저장 방식은 각각 한 번만 정할 수 있다. 두 번 정하는 코드는 컴파일되지 않는다.
- **KIS-CLIENT-13**: `token_cache_dir`는 `FileTokenStore::new`와 같은 검사를 하고 같은 오류를 돌려준다(KIS-AUTH-44).
- **KIS-CLIENT-14**: 설정 메서드는 값을 검사하지 않고 받아 둔다. 잘못된 값은 `build()`에서 `Configuration` 오류가 된다. 접속 주소(KIS-HTTP-2), 0인 시간 제한(KIS-HTTP-20), 6시간 이상인 갱신 여유가 해당한다.
- **KIS-CLIENT-15**: `rate_limit`으로 기본값보다 짧은 호출 간격을 주면 `build()`가 `tracing`에 경고를 남긴다(ADR-0009). 긴 간격은 경고 없이 받는다.
- **KIS-CLIENT-16**: `rate_limiter`로 제한기를 직접 주면 그 제한기를 쓰고 등록부의 제한기를 쓰지 않는다. `rate_limit`과 `when_limited`의 값은 쓰이지 않는다. 테스트에서 제한기를 끄거나 격리하는 데 쓴다(ADR-0009).
- **KIS-CLIENT-17**: 빌더와 클라이언트의 `Debug` 출력에는 앱 키, 시크릿, 토큰의 어떤 부분도 나타나지 않는다(KIS-AUTH-5). 빌더에 준 접속 주소는 KIS-HTTP-2의 검사를 통과한 경우에만 보여 주고, 아니면 `<잘못된 주소>`로 보여 준다. 주소에 들어 있을 수 있는 사용자 정보가 드러나지 않게 하기 위해서다.
- **KIS-CLIENT-18**: 접속 주소가 모드와 다른 환경의 공식 주소(KIS-HTTP-1)이면 `build()`는 `Configuration` 오류를 돌려준다. 실전 클라이언트의 요청이 모의투자 서버로, 또는 그 반대로 나가지 않게 한다.

### `build()`

- **KIS-CLIENT-20**: `build()`는 쓸 수 있는 토큰을 얻은 뒤에 클라이언트를 돌려준다(KIS-AUTH-22). 메모리, 저장소, 발급의 순서로 찾는다(KIS-AUTH-20).
- **KIS-CLIENT-21**: 토큰을 얻지 못하면 `build()`는 그 오류를 돌려준다. 잘못된 인증 정보는 `Auth`, 발급 제한은 `RateLimited`(KIS-AUTH-26), 통신 실패는 `Transport`다.
- **KIS-CLIENT-22**: 같은 프로세스에서 같은 인증 정보, 같은 환경, 같은 접속 주소로 만든 클라이언트는 토큰 발급 상태와 rate limiter를 함께 쓴다(ADR-0009). 두 번째 `build()`는 발급 요청을 보내지 않는다.
- **KIS-CLIENT-23**: `LiveTrading` 클라이언트를 만들면 `build()`가 `tracing`에 경고를 남긴다(ADR-0006). 다른 모드에서는 남기지 않는다.
- **KIS-CLIENT-24**: `build()`는 tokio 런타임 안에서 호출해야 한다. 밖에서 호출하면 `Configuration` 오류다.

### 클라이언트

- **KIS-CLIENT-30**: 클라이언트는 복제할 수 있다. 복제본은 연결, 토큰, rate limiter를 원본과 함께 쓴다.
- **KIS-CLIENT-31**: 클라이언트와 그 복제본이 모두 해제되면 연결이 닫히고, 진행 중인 토큰 갱신이 끝난다(KIS-HTTP-13, KIS-AUTH-39). 따로 호출할 정리 함수는 없다.
- **KIS-CLIENT-32**: 클라이언트는 `Send`이고 `Sync`다.
- **KIS-CLIENT-33**: hoga는 모드를 환경 변수나 설정 파일에서 읽지 않는다(ADR-0006).

## 오류

| 상황 | 분류 |
|---|---|
| 환경 변수가 없거나 형식이 틀림 | `Configuration` (`credentials_from_env`) |
| 토큰 디렉터리의 권한이 너무 넓음 | `Configuration` (`token_cache_dir`) |
| 접속 주소, 시간 제한, 갱신 여유가 잘못됨, 다른 환경의 공식 주소 | `Configuration` (`build`) |
| 토큰 파일의 권한이 너무 넓음 | `Configuration` (`build`) |
| 같은 앱 키를 다른 시크릿으로 쓰는 클라이언트가 있음(KIS-AUTH-58) | `Configuration` (`build`) |
| 인증 정보가 틀림 | `Auth` (`build`) |
| 토큰 발급 제한 | `RateLimited` (`build`) |
| 연결 실패, 시간 초과 | `Transport` (`build`) |

## 경계 조건

- **메모리 저장과 재실행**: `token_in_memory()`를 고른 프로그램을 1분 안에 다시 띄우면 `build()`가 `RateLimited`로 실패합니다(KIS-AUTH-26). 발급할 때마다 알림톡도 갑니다([kis](../brokers/kis.md)).
- **같은 키, 다른 설정**: 같은 키로 만든 두 클라이언트가 호출 간격을 다르게 주면 긴 쪽을 함께 씁니다(CORE-RATE-25). 토큰 저장 방식을 다르게 고르면 발급받은 토큰은 발급을 수행한 클라이언트의 저장소에만 저장됩니다.
- **`build()`를 중간에 버림**: 토큰을 얻는 작업은 계속되다가, 그 상태를 쓰는 클라이언트가 없으므로 중단됩니다(KIS-AUTH-39). 발급 요청이 이미 나갔다면 다음 `build()`는 61초 제한에 걸릴 수 있습니다.
- **접속 주소를 바꾼 경우**: 주소가 다르면 다른 서버로 보고 토큰 발급 상태와 rate limiter를 공유하지 않습니다. 토큰 저장소의 이름에는 주소가 들어가지 않으므로, 주소만 바꿔 같은 저장소를 쓰면 다른 서버의 토큰을 읽습니다. 테스트에서는 저장소도 따로 둡니다.

## 검증 방법

코드 검토로 확인하는 요구 사항: KIS-CLIENT-4, 8, 33. KIS-CLIENT-4는 CORE-MODE-1의 `compile_fail` 예제가 확인하고, 나머지 둘은 그런 방법이나 코드가 없다는 요구라 시험으로 보일 수 없습니다.

컴파일되지 않아야 하는 것(KIS-CLIENT-2, 3, 6, 7, 9, 10~12)은 공개 문서의 `compile_fail` 예제로 확인합니다. 짝을 이루는 컴파일되는 예제를 함께 두어, 예제가 엉뚱한 이유로 실패하지 않음을 보입니다. 나머지는 루프백의 가짜 서버로 확인합니다.

`credentials_from_env`가 모드에 맞는 변수를 읽는 것은, 모드에서 환경을 정하는 부분과 환경에서 변수를 읽는 부분(KIS-AUTH-2의 시험)으로 나누어 확인합니다. 프로세스의 환경 변수를 바꾸는 시험은 `unsafe`가 필요해 하지 않습니다.

## 열린 질문

- 실전 환경에서 `build()`가 같은 방식으로 동작하는지. 실전 키로 확인합니다.
