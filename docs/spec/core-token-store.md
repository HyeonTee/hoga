# 토큰과 토큰 저장소

- 상태: 구현됨
- 관련 ADR: ADR-0002, ADR-0008, ADR-0011, ADR-0015

## 범위

다루는 것:

- 토큰 한 벌의 이름(`TokenKey`)과 저장하는 값(`StoredToken`)
- 토큰 저장소의 trait(`TokenStore`)과 두 구현(`MemoryTokenStore`, `FileTokenStore`)

다루지 않는 것:

- 토큰을 언제 읽고 발급하고 갱신하는지. 증권사마다 다르며 각 증권사의 인증 명세(예: [kis-auth](kis-auth.md))가 다룹니다.

증권사와 무관한 타입이라 `hoga-core`에 있고, 증권사 크레이트가 다시 내보냅니다(ADR-0016). KIS-AUTH-41~47이었던 요구 사항을 옮겨 왔습니다.

## 공개 API

```rust
/// 토큰 한 벌을 가리키는 이름. 비밀값을 담지 않는다.
pub struct TokenKey { /* 증권사, 환경, 앱 키의 지문 */ }

impl TokenKey {
    pub fn new(broker: &str, environment: &str, app_key: &Secret) -> Result<Self>;
}

/// 토큰과 만료 시각. 만들 때 토큰을 검증한다.
pub struct StoredToken { /* 토큰(비밀값), 만료 시각(jiff::Timestamp) */ }

impl StoredToken {
    pub fn new(token: impl Into<String>, expires_at: Timestamp) -> Result<Self>;
    pub fn from_secret(token: Secret, expires_at: Timestamp) -> Result<Self>;
}

pub trait TokenStore: Send + Sync + 'static {
    fn load<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<Option<StoredToken>>>;
    fn save<'a>(&'a self, key: &'a TokenKey, token: &'a StoredToken) -> BoxFuture<'a, Result<()>>;
    fn remove<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<()>>;
}

impl<T: TokenStore + ?Sized> TokenStore for Arc<T> { /* 위임 */ }
impl<T: TokenStore + ?Sized> TokenStore for Box<T> { /* 위임 */ }

pub struct MemoryTokenStore { /* 비공개 */ }
pub struct FileTokenStore { /* 비공개 */ }

impl FileTokenStore {
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self>;
}
```

`TokenStore`는 `dyn`으로 보관하므로 future를 박싱해 돌려줍니다. 호출이 하루에 몇 번뿐이라 박싱 비용은 문제가 되지 않습니다.

## 요구 사항

### 이름과 값

- **CORE-TOKEN-1**: `TokenKey`는 증권사 표기, 환경 표기, 앱 키의 SHA-256 지문으로 이루어진다. 앱 키는 `Secret`으로만 받으며, 원래 값은 남기지 않는다. 인자의 순서를 바꿔 앱 키를 표기 자리에 넣는 코드는 컴파일되지 않는다.
- **CORE-TOKEN-9**: `StoredToken`의 `Debug`와 `TokenKey`의 `Debug`, `Display`에는 토큰과 앱 키의 어떤 부분도 나타나지 않는다(ADR-0011).
- **CORE-TOKEN-10**: `StoredToken`은 토큰이 비어 있거나, 8KiB보다 길거나, 보이는 ASCII 문자(`!`~`~`)가 아닌 문자를 포함하면 만들어지지 않고 `Decode` 오류다. 그래서 `StoredToken`의 토큰은 항상 HTTP 헤더 값이 된다. 오류에는 토큰이 들어가지 않는다.

### 저장소

- **CORE-TOKEN-2**: 저장되는 내용은 토큰, 만료 시각, 형식 버전뿐이다. 앱 키와 시크릿은 어떤 형태로도 저장하지 않는다.
- **CORE-TOKEN-3**: `FileTokenStore`는 `TokenKey`마다 파일 하나를 쓴다. 파일 이름은 증권사, 환경, 지문의 앞 16자로 만든다. 증권사와 환경의 표기는 영문 소문자와 숫자만 받으며, 그 밖의 문자가 있으면 `TokenKey`를 만들 때 `Configuration` 오류다. 파일 이름이 디렉터리를 벗어나지 않게 하기 위해서다.
- **CORE-TOKEN-4**: 유닉스 계열에서 토큰 파일은 권한 `0600`으로 만든다. 이미 있는 파일을 소유자 외의 사용자가 읽거나 쓸 수 있으면 읽지 않고 `Configuration` 오류를 돌려준다. 권한은 연 파일에서 확인한다.
- **CORE-TOKEN-5**: 디렉터리가 없으면 권한 `0700`으로 만든다. 이미 있는 디렉터리를 소유자 외의 사용자가 쓸 수 있으면 `FileTokenStore::new`가 `Configuration` 오류를 돌려준다.
- **CORE-TOKEN-6**: 저장은 같은 디렉터리의 새 임시 파일에 쓰고 동기화한 뒤 이름을 바꾸는 방식으로 한다. 쓰는 도중 프로세스가 중단되어도 기존 파일은 온전하다. 임시 파일의 이름은 프로세스 번호와 시각, 순번으로 만들며 이미 있는 파일은 건드리지 않고 다른 이름을 고른다. 이름을 바꾼 뒤 디렉터리도 동기화한다(유닉스 계열, 실패해도 무시).
- **CORE-TOKEN-7**: 파일의 내용을 해석할 수 없거나, 형식 버전을 모르거나, 토큰이 CORE-TOKEN-10을 통과하지 못하거나, 파일이 일반 파일이 아니거나, 64KiB보다 크면 토큰이 없는 것으로 본다. 다음 저장에서 덮어쓴다.
- **CORE-TOKEN-8**: `MemoryTokenStore`는 디스크에 아무것도 쓰지 않는다.
- **CORE-TOKEN-11**: `Arc<T>`와 `Box<T>`는 `T`가 `TokenStore`이면 `TokenStore`다. 저장소를 프로그램의 다른 곳과 함께 쓸 수 있다.

## 오류

| 분류 | 경우 |
|---|---|
| `Configuration` | 표기가 잘못된 `TokenKey`, 권한이 너무 넓은 파일이나 디렉터리, 디렉터리가 아닌 경로 |
| `Storage` | 파일을 읽거나 쓰지 못함 |
| `Decode` | `StoredToken`에 쓸 수 없는 토큰(CORE-TOKEN-10) |

## 경계 조건

- **권한 모델이 다른 운영체제**: CORE-TOKEN-4와 CORE-TOKEN-5의 권한 검사와 설정을 하지 않습니다.
- **파일의 소유자**: 소유자 외의 사용자가 접근할 수 있는지는 보지만, 파일의 소유자가 지금 사용자인지는 보지 않습니다. 표준 라이브러리만으로는 `unsafe` 없이 현재 사용자의 번호를 얻을 수 없기 때문입니다. 디렉터리를 소유자만 쓸 수 있게 두면(CORE-TOKEN-5) 다른 사용자가 파일을 바꿔 놓을 수 없습니다.
- **동시 저장**: 두 프로세스가 같은 파일을 동시에 저장하면 나중에 이름을 바꾼 쪽이 남습니다. 어느 쪽이든 온전한 파일입니다.
- **남은 임시 파일**: 중단된 저장이 남긴 임시 파일은 지우지 않습니다. 다른 프로세스가 쓰는 중일 수 있기 때문입니다.

## 열린 질문

없음.
