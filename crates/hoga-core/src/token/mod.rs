//! 토큰과 토큰 저장소 (KIS-AUTH-40 ~ KIS-AUTH-47, ADR-0008).

mod file;
mod memory;

use std::fmt;
use std::future::Future;
use std::pin::Pin;

pub use file::FileTokenStore;
use jiff::Timestamp;
pub use memory::MemoryTokenStore;
use sha2::{Digest, Sha256};

use crate::error::{Error, ErrorKind, Result};
use crate::secret::Secret;

/// [`TokenStore`]가 돌려주는 future.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 파일 이름에 쓰는 지문의 길이 (KIS-AUTH-42).
const SHORT_FINGERPRINT_LEN: usize = 16;

/// 토큰 한 벌을 가리키는 이름.
///
/// 증권사, 환경, 앱 키의 지문으로 이루어진다. 비밀값을 담지 않으므로 로그와 파일 이름에
/// 써도 된다. 모의투자와 실전, 서로 다른 앱 키는 서로 다른 이름을 가진다.
///
/// `Display`는 저장소에서 항목을 구분하는 데 쓸 수 있는 짧은 이름을 출력한다.
/// 예: `kis-paper-ba7816bf8f01cfea`.
///
/// ```
/// use hoga_core::TokenKey;
///
/// let key = TokenKey::new("kis", "paper", "abc")?;
/// assert_eq!(key.to_string(), "kis-paper-ba7816bf8f01cfea");
/// # Ok::<(), hoga_core::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TokenKey {
    broker: String,
    environment: String,
    fingerprint: String,
}

impl TokenKey {
    /// 증권사, 환경, 앱 키로 이름을 만든다.
    ///
    /// 앱 키는 SHA-256 지문으로 바꿔 보관하며 원래 값은 남기지 않는다.
    ///
    /// # Errors
    ///
    /// 증권사나 환경의 표기가 비어 있거나 영문 소문자와 숫자가 아닌 문자를 포함하면
    /// [`ErrorKind::Configuration`]. 이 표기는 파일 이름에 쓰이므로 경로를 벗어날 수
    /// 있는 문자를 받지 않는다.
    pub fn new(broker: &str, environment: &str, app_key: &str) -> Result<Self> {
        check_label("증권사", broker)?;
        check_label("환경", environment)?;
        let fingerprint = Sha256::digest(app_key.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Ok(Self {
            broker: broker.to_owned(),
            environment: environment.to_owned(),
            fingerprint,
        })
    }

    /// 증권사. 예: `kis`.
    #[must_use]
    pub fn broker(&self) -> &str {
        &self.broker
    }

    /// 환경. 예: `paper`, `live`.
    #[must_use]
    pub fn environment(&self) -> &str {
        &self.environment
    }

    /// 앱 키의 SHA-256을 16진수로 적은 64자.
    #[must_use]
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }
}

fn check_label(what: &str, label: &str) -> Result<()> {
    let valid = !label.is_empty()
        && label
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
    if valid {
        Ok(())
    } else {
        Err(Error::new(
            ErrorKind::Configuration,
            format!("토큰 이름의 {what} 표기는 영문 소문자와 숫자로만 이루어져야 합니다"),
        ))
    }
}

impl fmt::Display for TokenKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let short = self
            .fingerprint
            .get(..SHORT_FINGERPRINT_LEN)
            .unwrap_or(&self.fingerprint);
        write!(f, "{}-{}-{short}", self.broker(), self.environment())
    }
}

/// 접근 토큰과 그 만료 시각.
///
/// `Debug`는 토큰을 출력하지 않는다. 토큰은 [`expose_token`](Self::expose_token)으로만
/// 꺼낼 수 있다.
#[derive(Debug, Clone)]
pub struct StoredToken {
    token: Secret,
    expires_at: Timestamp,
}

impl StoredToken {
    /// 저장소에서 읽은 값으로 토큰을 만든다.
    pub fn new(token: impl Into<String>, expires_at: Timestamp) -> Self {
        Self::from_secret(Secret::new(token), expires_at)
    }

    /// 이미 비밀값 타입으로 감싼 토큰으로 만든다. 토큰을 복사하지 않는다.
    #[must_use]
    pub fn from_secret(token: Secret, expires_at: Timestamp) -> Self {
        Self { token, expires_at }
    }

    /// 토큰을 꺼낸다. 저장소에 쓰는 용도로만 쓰고, 로그나 오류 메시지에 넣지 않는다.
    #[must_use]
    pub fn expose_token(&self) -> &str {
        self.token.expose()
    }

    /// 토큰이 만료되는 시각.
    #[must_use]
    pub fn expires_at(&self) -> Timestamp {
        self.expires_at
    }
}

/// 토큰을 보관하는 곳.
///
/// 기본 구현은 [`MemoryTokenStore`]와 [`FileTokenStore`]다. 다른 곳(운영체제 키체인,
/// 외부 저장소)에 두려면 이 trait을 구현한다.
///
/// 구현은 [`StoredToken`]의 내용만 저장해야 하며, 앱 키와 시크릿은 받지도 저장하지도
/// 않는다. 메서드는 서로 다른 스레드에서 동시에 호출될 수 있다.
pub trait TokenStore: Send + Sync + 'static {
    /// 저장된 토큰을 읽는다. 없으면 `None`이다.
    ///
    /// 만료 여부는 호출하는 쪽이 판단하므로, 만료된 토큰도 그대로 돌려준다.
    fn load<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<Option<StoredToken>>>;

    /// 토큰을 저장한다. 같은 이름의 토큰이 있으면 바꾼다.
    fn save<'a>(&'a self, key: &'a TokenKey, token: &'a StoredToken) -> BoxFuture<'a, Result<()>>;

    /// 토큰을 지운다. 없어도 오류가 아니다.
    fn remove<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<()>>;
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    pub(crate) const APP_KEY: &str = "PSabcdefghijklmnopqrstuvwxyz01234567";
    pub(crate) const TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzUxMiJ9.token-body.signature";

    pub(crate) fn key(environment: &str) -> TokenKey {
        TokenKey::new("kis", environment, APP_KEY).unwrap()
    }

    pub(crate) fn at(unix_seconds: i64) -> Timestamp {
        Timestamp::from_second(unix_seconds).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;

    #[test]
    fn kis_auth_40_key_is_made_of_broker_environment_and_fingerprint() {
        let key = key("paper");

        assert_eq!(key.broker(), "kis");
        assert_eq!(key.environment(), "paper");
        assert_eq!(key.fingerprint().len(), 64);
        assert!(key.fingerprint().bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn kis_auth_40_fingerprint_is_the_sha256_of_the_app_key() {
        let key = TokenKey::new("kis", "paper", "abc").unwrap();

        assert_eq!(
            key.fingerprint(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn kis_auth_40_paper_and_live_have_different_keys() {
        assert_ne!(key("paper"), key("live"));
        assert_eq!(key("live").environment(), "live");
    }

    #[test]
    fn kis_auth_40_different_app_keys_have_different_keys() {
        assert_ne!(
            key("paper"),
            TokenKey::new("kis", "paper", "another-app-key").unwrap()
        );
    }

    #[test]
    fn kis_auth_40_key_does_not_reveal_the_app_key() {
        let key = key("paper");

        let shown = format!("{key} {key:?}");

        assert!(!shown.contains(APP_KEY));
    }

    #[test]
    fn kis_auth_42_display_uses_the_first_16_characters_of_the_fingerprint() {
        let key = key("paper");

        let expected = format!("kis-paper-{}", &key.fingerprint()[..16]);

        assert_eq!(key.to_string(), expected);
    }

    #[test]
    fn kis_auth_42_labels_that_could_leave_the_directory_are_rejected() {
        for (broker, environment) in [
            ("", "paper"),
            ("kis", ""),
            ("../kis", "paper"),
            ("kis", "pa/per"),
            ("kis", "paper."),
            ("KIS", "paper"),
            ("kis", "pa per"),
        ] {
            let error = TokenKey::new(broker, environment, APP_KEY).unwrap_err();
            assert_eq!(
                error.kind(),
                ErrorKind::Configuration,
                "{broker:?} {environment:?}"
            );
        }
    }

    #[test]
    fn kis_auth_5_stored_token_debug_does_not_show_the_token() {
        let token = StoredToken::new(TOKEN, at(1_797_572_111));

        let shown = format!("{token:?} {token:#?}");

        assert!(!shown.contains(TOKEN));
        assert!(!shown.contains("eyJ0"));
        assert_eq!(token.expose_token(), TOKEN);
    }

    #[test]
    fn token_store_can_be_used_as_a_trait_object() {
        fn assert_object_safe(_: &dyn TokenStore) {}
        assert_object_safe(&MemoryTokenStore::new());
    }
}
