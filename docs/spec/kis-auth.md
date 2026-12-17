# 한국투자증권 인증

- 상태: 초안
- 관련 ADR: ADR-0002, ADR-0006, ADR-0007, ADR-0008, ADR-0009, ADR-0010, ADR-0011, ADR-0015
- 증권사 사실: [docs/brokers/kis.md](../brokers/kis.md)

## 요구 사항별 상태

문서 전체는 열린 질문이 남아 있어 `초안`입니다. 요구 사항은 아래처럼 나뉩니다. `확정`은 열린 질문의 답과 무관한 것이고, `초안`은 답에 따라 바뀔 수 있어 아직 구현하지 않는 것입니다.

| 상태 | 요구 사항 |
|---|---|
| 구현됨 | KIS-AUTH-1, 3, 5, 10~16, 20, 21, 23~25, 30~47, 토큰 발급 오류의 분류 |
| 확정, 구현 전 | KIS-AUTH-2, 4 (변수를 고르고 읽는 부분은 구현됨), KIS-AUTH-22, 26 (토큰을 얻는 쪽은 구현됨), KIS-AUTH-48. 모두 빌더가 필요함 |
| 초안 | KIS-AUTH-50~52 (만료된 토큰의 오류 코드를 실측한 뒤 확정함) |

## 범위

다루는 것:

- 인증 정보(앱 키, 시크릿)를 받고 검증하는 방법
- 접근 토큰의 발급, 만료 계산, 캐시, 갱신
- 토큰 저장소(`TokenStore`)와 파일 저장소
- 인증과 관련된 오류의 분류

다루지 않는 것:

- 실시간 접속 키. 실시간 명세에서 다룹니다.
- 빌더의 모드 전환과 `Trading` 구현 여부. 클라이언트 명세에서 다룹니다.
- 요청의 시간 제한, 연결 관리, rate limiter. 각각의 명세에서 다룹니다.

`TokenStore`, `TokenKey`, `StoredToken`, 두 저장소 구현, 오류 타입은 `hoga-core`에 있고 `hoga-kis`가 다시 내보냅니다(ADR-0002, ADR-0016). `Credentials`와 빌더는 `hoga-kis`에 있습니다.

## 공개 API

```rust
/// 앱 키와 시크릿. Debug는 값을 출력하지 않는다.
pub struct Credentials { /* 비공개 */ }

impl Credentials {
    pub fn new(app_key: impl Into<String>, app_secret: impl Into<String>) -> Result<Self>;
}

impl<M> KisBuilder<M> {
    pub fn credentials(self, credentials: Credentials) -> Self;
    /// 빌더의 모드에 해당하는 환경 변수에서 읽는다.
    pub fn credentials_from_env(self) -> Result<Self>;
    /// 만료 몇 분 전부터 갱신을 시도할지. 기본값 10분.
    pub fn token_refresh_margin(self, margin: Duration) -> Self;
}

/// 토큰 저장 방식은 셋 중 하나를 반드시 고른다. 고르기 전의 빌더에는 `build()`가 없다.
impl<M> KisBuilder<M, NoTokenStore> {
    /// 메모리에만 둔다. 프로세스를 1분 안에 다시 띄우면 발급 제한에 걸린다.
    pub fn token_in_memory(self) -> KisBuilder<M, HasTokenStore>;
    /// 지정한 디렉터리에 파일로 둔다.
    pub fn token_cache_dir(self, dir: impl Into<PathBuf>) -> Result<KisBuilder<M, HasTokenStore>>;
    /// 직접 구현한 저장소를 쓴다.
    pub fn token_store(self, store: impl TokenStore) -> KisBuilder<M, HasTokenStore>;
}

/// 토큰 한 벌을 가리키는 이름. 비밀값을 담지 않는다.
pub struct TokenKey { /* 증권사, 환경, 앱 키의 지문 */ }

pub struct StoredToken { /* 토큰(비밀값), 만료 시각(jiff::Timestamp) */ }

pub trait TokenStore: Send + Sync + 'static {
    fn load<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<Option<StoredToken>>>;
    fn save<'a>(&'a self, key: &'a TokenKey, token: &'a StoredToken) -> BoxFuture<'a, Result<()>>;
    fn remove<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<()>>;
}

pub struct MemoryTokenStore { /* 비공개 */ }
pub struct FileTokenStore { /* 비공개 */ }

impl FileTokenStore {
    /// 토큰 파일을 둘 디렉터리를 받는다.
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self>;
}
```

빌더의 타입 매개변수 이름(`NoTokenStore`, `HasTokenStore`)은 설명을 위한 것이며 구현할 때 확정합니다. 인증 정보도 같은 방식으로, 넣기 전에는 `build()`가 없습니다.

`TokenStore`는 `dyn`으로 보관하므로 future를 박싱해 돌려줍니다. 호출이 하루에 몇 번뿐이라 박싱 비용은 문제가 되지 않습니다.

## 요구 사항

### 인증 정보

- **KIS-AUTH-1**: `Credentials::new`는 앱 키나 시크릿이 비어 있거나 공백 문자를 포함하면 `Configuration` 오류를 돌려준다. 길이와 문자 종류는 검사하지 않는다.
- **KIS-AUTH-2**: `credentials_from_env`는 빌더의 모드에 해당하는 변수만 읽는다. `Paper`는 `HOGA_KIS_PAPER_APP_KEY`와 `HOGA_KIS_PAPER_APP_SECRET`을, `LiveReadOnly`와 `LiveTrading`은 `HOGA_KIS_LIVE_APP_KEY`와 `HOGA_KIS_LIVE_APP_SECRET`을 읽는다.
- **KIS-AUTH-3**: 필요한 변수가 없거나 KIS-AUTH-1을 통과하지 못하면 `credentials_from_env`는 `Configuration` 오류를 돌려준다. 오류 메시지에는 변수 이름이 들어가고 값은 들어가지 않는다.
- **KIS-AUTH-4**: hoga는 `.env` 파일을 읽지 않는다. 프로세스의 환경 변수만 읽는다.
- **KIS-AUTH-5**: `Credentials`, 빌더, 클라이언트, `StoredToken`의 `Debug` 출력에는 앱 키, 시크릿, 토큰의 어떤 부분도 나타나지 않는다.

### 토큰 발급 요청

- **KIS-AUTH-10**: 발급 요청은 `POST /oauth2/tokenP`이며, 본문은 `grant_type`(`client_credentials`), `appkey`, `appsecret`을 담은 JSON이다. 접속 주소는 모드의 환경을 따른다.
- **KIS-AUTH-11**: 응답의 `access_token`을 토큰으로, `access_token_token_expired`를 만료 시각으로 쓴다. `expires_in`은 읽지 않는다.
- **KIS-AUTH-12**: `access_token_token_expired`는 `YYYY-MM-DD HH:MM:SS` 형식의 한국 표준시(UTC+9)로 해석해 `jiff::Timestamp`로 바꾼다(ADR-0015).
- **KIS-AUTH-13**: HTTP 200 응답에 `access_token`이 없거나 비어 있으면, 또는 만료 시각이 없거나 해석할 수 없거나 현재 시각보다 이르면 `Decode` 오류이며 그 토큰은 쓰지 않는다.
- **KIS-AUTH-14**: hoga는 발급 요청을 자동으로 다시 보내지 않는다. 시간 초과도 마찬가지다. 발급 요청은 매번 새 연결로 나가므로 HTTP 라이브러리도 그 요청을 다시 보내지 않는다(KIS-HTTP-43과 같은 이유).
- **KIS-AUTH-15**: 한 프로세스 안에서 같은 `TokenKey`에 대한 발급 요청은 직전 발급 요청을 보낸 뒤 61초가 지나야 다시 보낼 수 있다. 직전 요청의 성공 여부와 무관하다. 이 상태는 같은 `TokenKey`와 같은 접속 주소로 만든 모든 클라이언트가 공유한다(ADR-0009의 등록부).

- **KIS-AUTH-16**: 발급 요청은 보내기 직전에 rate limiter를 거치며, 주문과 같은 순서로 차례를 기다린다(ADR-0009). 제한기가 거부하면 요청은 나가지 않는다.

### 토큰을 얻는 순서

- **KIS-AUTH-20**: 토큰이 필요하면 메모리, 저장소, 발급의 순서로 찾는다. 앞 단계에서 쓸 수 있는 토큰을 얻으면 뒤 단계로 가지 않는다.
- **KIS-AUTH-21**: "쓸 수 있는 토큰"은 만료 시각이 현재 시각보다 늦은 토큰이다. "갱신할 토큰"은 쓸 수 있지만 만료까지 남은 시간이 갱신 여유(`token_refresh_margin`)보다 짧은 토큰이다.
- **KIS-AUTH-22**: `build()`는 쓸 수 있는 토큰을 얻은 뒤에 클라이언트를 돌려준다. 얻지 못하면 그 오류를 돌려준다. 잘못된 인증 정보는 첫 요청이 아니라 `build()`에서 드러난다.
- **KIS-AUTH-23**: 발급에 성공하면 토큰을 메모리에 두고 저장소에 저장한다. 저장에 실패해도 그 토큰으로 요청을 계속하며, 실패를 `tracing`에 경고로 남긴다.
- **KIS-AUTH-24**: 저장소에서 읽기에 실패하면 토큰이 없는 것으로 보고 다음 단계로 가며, 실패를 `tracing`에 경고로 남긴다. KIS-AUTH-43의 권한 오류는 예외다.
- **KIS-AUTH-26**: `build()`의 발급 요청이 `EGW00133`(발급 제한)으로 거부되고 KIS-AUTH-38로도 토큰을 얻지 못하면, `build()`는 기다리지 않고 `RateLimited` 오류를 돌려준다. 오류 메시지에는 발급이 1분에 한 번으로 제한된다는 내용이 들어간다.
- **KIS-AUTH-25**: 모든 API 요청은 `authorization: Bearer <토큰>` 헤더와 함께 `appkey`, `appsecret` 헤더를 붙인다.

### 갱신

- **KIS-AUTH-30**: 요청을 보내려 할 때 메모리의 토큰이 갱신할 토큰이면 갱신을 시작한다. 갱신이 진행되는 동안 다른 요청은 기다리지 않고 기존 토큰으로 나간다.
- **KIS-AUTH-31**: 메모리의 토큰이 쓸 수 없는 토큰이면, 요청은 새 토큰을 얻을 때까지 기다린다.
- **KIS-AUTH-32**: 같은 `TokenKey`와 같은 접속 주소에 대해 진행 중인 갱신은 한 프로세스 안에서 하나뿐이다. 클라이언트를 따로 만들었어도 같다(ADR-0009의 등록부). 동시에 토큰을 필요로 한 요청들은 그 하나의 결과를 함께 받는다. 실패했다면 같은 오류를 받는다.
- **KIS-AUTH-33**: 갱신은 저장소를 먼저 다시 읽는다. 저장소에 메모리의 것보다 만료가 늦고 갱신 여유보다 많이 남은 토큰이 있으면 그것을 쓰고 발급 요청을 보내지 않는다.
- **KIS-AUTH-34**: 갱신을 시작하게 만든 요청의 future가 중간에 버려져도 갱신은 끝까지 진행된다.
- **KIS-AUTH-35**: 발급 응답의 만료 시각이 메모리의 토큰보다 늦지 않으면(같은 토큰을 다시 받은 경우) 메모리와 저장소를 바꾸지 않는다.
- **KIS-AUTH-36**: 갱신이 실패했고 기존 토큰이 아직 쓸 수 있는 토큰이면, 요청은 기존 토큰으로 계속 나가고 실패를 `tracing`에 경고로 남긴다. 다음 갱신 시도는 KIS-AUTH-15를 따른다.
- **KIS-AUTH-37**: 쓸 수 있는 토큰이 없고 KIS-AUTH-15 때문에 발급 요청을 보낼 수 없으면, 요청은 61초가 지나기를 기다리지 않고 직전 발급의 오류를 돌려받는다. 이때도 저장소는 먼저 읽으며(KIS-AUTH-20), 그사이 다른 프로세스가 저장한 토큰이 있으면 그것을 쓴다.
- **KIS-AUTH-38**: 발급 요청이 `EGW00133`(발급 제한)으로 거부되면 저장소를 한 번 다시 읽는다. 쓸 수 있는 토큰이 있으면 그것을 쓴다. 같은 키를 쓰는 다른 프로세스가 방금 발급받은 경우다.
- **KIS-AUTH-39**: 같은 발급 상태를 쓰는 클라이언트와 그 복제본이 모두 해제되면 진행 중인 갱신도 끝난다. 남아서 도는 작업이 없다.

### 증권사가 토큰을 거부할 때

- **KIS-AUTH-50**: API 응답이 토큰 무효(`EGW00121`)이면 그 토큰을 메모리와 저장소에서 지운다.
- **KIS-AUTH-51**: 토큰 무효로 거부된 요청이 조회이면, 새 토큰을 얻은 뒤 그 조회를 한 번만 다시 보낸다. 다시 거부되면 `Auth` 오류를 돌려준다.
- **KIS-AUTH-52**: 토큰 무효로 거부된 요청이 주문, 정정, 취소이면 다시 보내지 않고 `Auth` 오류를 돌려준다(ADR-0007). KIS-AUTH-50에 따라 토큰은 지워지므로 다음 요청은 새 토큰으로 나간다.

### 저장소

- **KIS-AUTH-40**: `TokenKey`는 증권사(`kis`), 환경(`paper` 또는 `live`), 앱 키의 SHA-256 지문으로 이루어진다. `LiveReadOnly`와 `LiveTrading`은 같은 환경이며 토큰을 함께 쓴다.
- **KIS-AUTH-41**: 저장되는 내용은 토큰, 만료 시각, 형식 버전뿐이다. 앱 키와 시크릿은 어떤 형태로도 저장하지 않는다.
- **KIS-AUTH-42**: `FileTokenStore`는 `TokenKey`마다 파일 하나를 쓴다. 파일 이름은 증권사, 환경, 지문의 앞 16자로 만든다. 증권사와 환경의 표기는 영문 소문자와 숫자만 받으며, 그 밖의 문자가 있으면 `TokenKey`를 만들 때 `Configuration` 오류다. 파일 이름이 디렉터리를 벗어나지 않게 하기 위해서다.
- **KIS-AUTH-43**: 유닉스 계열에서 토큰 파일은 권한 `0600`으로 만든다. 이미 있는 파일을 소유자 외의 사용자가 읽거나 쓸 수 있으면 읽지 않고 `Configuration` 오류를 돌려준다. 이 오류는 `build()`를 실패시킨다.
- **KIS-AUTH-44**: 디렉터리가 없으면 권한 `0700`으로 만든다. 이미 있는 디렉터리를 소유자 외의 사용자가 쓸 수 있으면 `FileTokenStore::new`가 `Configuration` 오류를 돌려준다.
- **KIS-AUTH-45**: 저장은 같은 디렉터리의 임시 파일에 쓴 뒤 이름을 바꾸는 방식으로 한다. 쓰는 도중 프로세스가 중단되어도 기존 파일은 온전하다.
- **KIS-AUTH-46**: 파일의 내용을 해석할 수 없거나 형식 버전을 모르면 토큰이 없는 것으로 본다(KIS-AUTH-24). 다음 저장에서 덮어쓴다.
- **KIS-AUTH-47**: `MemoryTokenStore`는 디스크에 아무것도 쓰지 않는다.
- **KIS-AUTH-48**: 저장 방식을 고르지 않은 빌더로 `build()`를 호출하는 코드는 컴파일되지 않는다. hoga는 저장 방식과 파일 경로의 기본값을 정하지 않는다(ADR-0008).

## 내부 구조

공개 API가 아니며 구현의 뼈대를 적어 둡니다.

- 토큰을 얻는 일(저장소 읽기, 발급 요청, 저장)은 요청과 별개의 작업에서 합니다. 그래서 그 일을 시작하게 만든 요청이 버려져도 끝까지 진행되고(KIS-AUTH-34), 기다리는 요청들은 그 작업의 결과를 함께 받습니다(KIS-AUTH-32).
- 메모리의 토큰, 직전 발급 시각과 오류, 진행 중인 작업은 `hoga-core`의 등록부(`SharedRegistry`)로 공유합니다. 이름은 호출 제한기와 같은 `SharedKey`입니다.
- 작업은 공유 상태를 약한 참조로만 들고, 상태는 해제될 때 작업을 중단시킵니다(KIS-AUTH-39).
- 발급 요청을 보내는 곳과 시계는 내부 trait(`Issuer`, `Clock`)으로 끼웁니다. 시험은 가짜 발급기와 멈춘 시계로 만료와 61초 제한을 기다리지 않고 확인합니다.

## 오류

이 명세가 쓰는 분류 중 두 가지는 증권사의 응답이 아니라 hoga 쪽에서 생기는 오류입니다(ADR-0010).

| 분류 | 뜻 |
|---|---|
| `Configuration` | hoga의 설정이 잘못됨. 인증 정보가 없거나 형식이 틀린 경우, 토큰 파일이나 디렉터리의 권한이 너무 넓은 경우. 요청을 보내기 전에 드러남 |
| `Storage` | 토큰 저장소를 읽거나 쓰지 못함 |

토큰 발급 요청의 오류입니다. 응답은 HTTP 403이고 본문에 `error_code`와 `error_description`이 있습니다.

| 응답 | 분류 | 재시도 가능 |
|---|---|---|
| `EGW00103` 유효하지 않은 앱 키 | `Auth` | 아니오 |
| `EGW00105` 유효하지 않은 시크릿 | `Auth` | 아니오 |
| `EGW00104` 시크릿 없음 | `Auth` | 아니오 |
| `EGW00101` 유효하지 않은 요청 | `InvalidRequest` | 아니오 |
| `EGW00133` 발급 제한 (1분에 1회) | `RateLimited` | 예 |
| 그 밖의 `error_code` | `Other` | 아니오 |
| 연결 실패, 시간 초과 | `Transport` | 예 |
| 본문을 해석할 수 없음, KIS-AUTH-13 | `Decode` | 아니오 |

API 요청에서 인증과 관련된 오류입니다. 응답은 HTTP 500이고 본문에 `rt_cd`, `msg_cd`, `msg1`이 있습니다.

| 응답 | 분류 | hoga의 동작 |
|---|---|---|
| `EGW00121` 유효하지 않은 토큰 | `Auth` | KIS-AUTH-50~52 |
| `EGW00205` 인증 헤더 형식 오류 | `Auth` | 없음. hoga의 결함이므로 보고 대상 |

모든 오류는 증권사의 원본 코드와 메시지를 보존합니다(ADR-0010). "재시도 가능"은 `Error::is_retryable()`의 값이며, hoga가 자동으로 재시도한다는 뜻이 아닙니다.

## 경계 조건

- **시계**: 만료 판단은 시스템 시계를 씁니다. 테스트에서는 시각을 주입합니다(ADR-0015). 시계가 한국투자증권 서버보다 늦으면 만료된 토큰을 쓸 수 있는 것으로 볼 수 있습니다. 갱신 여유가 이 차이를 흡수하고, 넘어서는 경우는 KIS-AUTH-50~52가 처리합니다.
- **갱신 여유가 너무 큰 경우**: 여유가 토큰의 유효 기간에 가까우면 발급받은 직후부터 갱신할 토큰이 됩니다. 이때도 KIS-AUTH-15와 KIS-AUTH-35 때문에 발급 요청은 61초에 한 번을 넘지 않습니다. 빌더는 여유가 6시간 이상이면 `Configuration` 오류를 돌려줍니다.
- **오래 쉰 클라이언트**: 토큰이 만료된 뒤의 첫 요청은 발급이 끝날 때까지 기다립니다(KIS-AUTH-31). 발급에 2~5초가 걸리는 것을 실측했습니다. 그 요청이 주문이어도 같습니다.
- **같은 키를 쓰는 여러 프로세스**: 파일 저장소를 함께 쓰면 토큰을 공유합니다(KIS-AUTH-33, KIS-AUTH-38). 두 프로세스가 같은 순간에 발급을 요청하면 한쪽은 `EGW00133`을 받고 저장소에서 상대의 토큰을 읽습니다. 상대가 아직 저장하기 전이면 그 요청은 실패합니다.
- **저장소를 함께 쓰지 않는 여러 프로세스**: 서로의 발급을 알 수 없어 `EGW00133`으로 실패할 수 있습니다. 메모리 저장을 고른 프로그램을 1분 안에 다시 띄우는 경우도 같습니다(KIS-AUTH-26). `token_in_memory()`의 문서에 이 사실을 적습니다.
- **같은 키로 만든 여러 클라이언트**: 한 프로세스 안에서는 발급 상태를 공유하므로 발급 요청이 겹치지 않습니다(KIS-AUTH-15, KIS-AUTH-32). 저장 방식을 서로 다르게 골랐다면 발급받은 토큰은 발급을 수행한 클라이언트의 저장소에만 저장됩니다.
- **권한 모델이 다른 운영체제**: KIS-AUTH-43과 KIS-AUTH-44의 권한 검사와 설정을 하지 않습니다. 문서에 이 사실을 적습니다.
- **동시 저장**: 두 프로세스가 같은 파일을 동시에 저장하면 나중에 이름을 바꾼 쪽이 남습니다. 어느 쪽이든 온전한 파일입니다.

## 열린 질문

- 기존 토큰이 새 토큰 발급 뒤에도 원래 만료 일시까지 유효한지. 발급 8시간 뒤에 재발급하면 새 토큰이 나오고 기존 토큰도 44초 뒤까지 쓸 수 있음은 실측했습니다(KIS-AUTH-30의 전제). 원래 만료 일시까지인지는 2026-12-18 14:35 직전에 확인합니다.
- 만료된 토큰으로 요청했을 때의 오류 코드. 변조한 토큰은 `EGW00121`임을 실측했지만 만료된 토큰이 같은 코드인지는 확인하지 못했습니다. 다르면 KIS-AUTH-50의 조건에 추가합니다.
- 갱신 여유의 기본값 10분은 근거 없이 정한 값입니다. 첫 질문의 답에 따라 조정합니다.
- 실전 환경에서 위 동작이 같은지. 실전 키로 확인합니다.
