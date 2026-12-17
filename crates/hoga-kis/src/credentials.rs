//! 인증 정보 (KIS-AUTH-1 ~ KIS-AUTH-5).

use std::env::VarError;
use std::fmt;
use std::marker::PhantomData;

use hoga_core::mode::{Environment, LiveEnvironment, PaperEnvironment};
use hoga_core::{Error, ErrorKind, Result, Secret, TokenKey};
use reqwest::header::HeaderValue;

use crate::environment::Site;

/// 한국투자증권이 발급한 앱 키와 시크릿. 어느 환경의 키인지가 타입에 들어 있다.
///
/// 모의투자 키는 [`Credentials::paper`], 실전 키는 [`Credentials::live`]로 만든다.
/// 빌더는 자기 모드의 환경에 맞는 인증 정보만 받으므로, 모의투자 키를 실전 클라이언트에
/// 넣는 코드는 컴파일되지 않는다 (KIS-CLIENT-9).
///
/// 만들 때 한 번 검증하며, 그 뒤로는 값이 비어 있지 않고 공백과 제어 문자가 없는
/// ASCII임을 타입이 보증한다. `Debug`는 값을 출력하지 않는다.
///
/// ```
/// use hoga_kis::Credentials;
///
/// let credentials = Credentials::paper("my-app-key", "my-app-secret")?;
/// assert!(!format!("{credentials:?}").contains("my-app-secret"));
/// # Ok::<(), hoga_kis::Error>(())
/// ```
pub struct Credentials<E: Environment> {
    keys: Keys,
    environment: PhantomData<fn() -> E>,
}

impl Credentials<PaperEnvironment> {
    /// 모의투자의 앱 키와 시크릿으로 인증 정보를 만든다.
    ///
    /// # Errors
    ///
    /// 앱 키나 시크릿이 비어 있거나, 공백·제어 문자·ASCII가 아닌 문자를 포함하면
    /// [`ErrorKind::Configuration`]. 오류에는 값이 들어가지 않는다.
    pub fn paper(app_key: impl Into<String>, app_secret: impl Into<String>) -> Result<Self> {
        Self::checked(app_key, app_secret)
    }
}

impl Credentials<LiveEnvironment> {
    /// 실전의 앱 키와 시크릿으로 인증 정보를 만든다.
    ///
    /// # Errors
    ///
    /// [`Credentials::paper`]와 같다.
    pub fn live(app_key: impl Into<String>, app_secret: impl Into<String>) -> Result<Self> {
        Self::checked(app_key, app_secret)
    }
}

impl<E: Environment> Credentials<E> {
    /// 환경을 타입 매개변수로 받아 만든다. 공개 생성자는 환경마다 따로 둔다.
    pub(crate) fn checked(
        app_key: impl Into<String>,
        app_secret: impl Into<String>,
    ) -> Result<Self> {
        let app_key = Secret::new(app_key);
        let app_secret = Secret::new(app_secret);
        check(app_key.expose()).map_err(|reason| invalid("앱 키", reason))?;
        check(app_secret.expose()).map_err(|reason| invalid("시크릿", reason))?;
        Self::from_secrets(app_key, app_secret)
    }

    /// 환경에 해당하는 환경 변수에서 읽는다. `.env` 파일은 읽지 않는다 (KIS-AUTH-4).
    pub(crate) fn from_env() -> Result<Self> {
        Self::from_lookup(|name| std::env::var(name))
    }

    fn from_lookup(lookup: impl Fn(&str) -> std::result::Result<String, VarError>) -> Result<Self> {
        let site = Site::of::<E>();
        Self::from_secrets(
            read_var(&lookup, site.app_key_var())?,
            read_var(&lookup, site.app_secret_var())?,
        )
    }

    fn from_secrets(app_key: Secret, app_secret: Secret) -> Result<Self> {
        Ok(Self {
            keys: Keys {
                app_key_header: secret_header(&app_key)?,
                app_secret_header: secret_header(&app_secret)?,
                app_key,
                app_secret,
                site: Site::of::<E>(),
            },
            environment: PhantomData,
        })
    }

    /// 환경을 지운 값. 빌더가 보관한다.
    pub(crate) fn into_keys(self) -> Keys {
        self.keys
    }
}

impl<E: Environment> Clone for Credentials<E> {
    fn clone(&self) -> Self {
        Self {
            keys: self.keys.clone(),
            environment: PhantomData,
        }
    }
}

impl<E: Environment> fmt::Debug for Credentials<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("environment", &E::NAME)
            .field("app_key", &self.keys.app_key)
            .field("app_secret", &self.keys.app_secret)
            .finish()
    }
}

/// 검증한 앱 키와 시크릿, 그리고 요청에 붙일 헤더 값.
///
/// 헤더 값은 만들 때 한 번 만들어 둔다. 검증을 통과한 값은 항상 헤더 값이 된다.
#[derive(Clone)]
pub(crate) struct Keys {
    app_key: Secret,
    app_secret: Secret,
    app_key_header: HeaderValue,
    app_secret_header: HeaderValue,
    site: Site,
}

impl Keys {
    pub(crate) fn app_key(&self) -> &str {
        self.app_key.expose()
    }

    pub(crate) fn app_secret(&self) -> &str {
        self.app_secret.expose()
    }

    /// 요청의 `appkey` 헤더. 디버그 출력에서 가려진다.
    pub(crate) fn app_key_header(&self) -> &HeaderValue {
        &self.app_key_header
    }

    /// 요청의 `appsecret` 헤더. 디버그 출력에서 가려진다.
    pub(crate) fn app_secret_header(&self) -> &HeaderValue {
        &self.app_secret_header
    }

    /// 이 키를 발급한 환경.
    #[cfg(test)]
    pub(crate) fn site(&self) -> Site {
        self.site
    }

    /// 이 인증 정보로 받는 토큰의 이름 (KIS-AUTH-40).
    pub(crate) fn token_key(&self) -> Result<TokenKey> {
        TokenKey::new("kis", self.site.as_str(), &self.app_key)
    }
}

impl fmt::Debug for Keys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keys")
            .field("site", &self.site)
            .field("app_key", &self.app_key)
            .field("app_secret", &self.app_secret)
            .finish()
    }
}

/// 값이 인증 정보로 쓸 수 있는 모양인지 본다. 길이는 보지 않는다.
fn check(value: &str) -> std::result::Result<(), &'static str> {
    if value.is_empty() {
        Err("비어 있습니다")
    } else if value.chars().any(char::is_whitespace) {
        Err("공백 문자가 들어 있습니다")
    } else if !value.bytes().all(|byte| byte.is_ascii_graphic()) {
        Err("제어 문자나 ASCII가 아닌 문자가 들어 있습니다")
    } else {
        Ok(())
    }
}

/// 검증한 값을 헤더 값으로 만든다. HTTP 라이브러리가 디버그 출력에서 가리도록 표시한다.
fn secret_header(secret: &Secret) -> Result<HeaderValue> {
    // 검증을 통과한 값은 보이는 ASCII뿐이라 실패하지 않는다.
    let mut header = HeaderValue::from_str(secret.expose()).map_err(|_| {
        Error::new(
            ErrorKind::Configuration,
            "인증 정보를 HTTP 헤더 값으로 만들 수 없습니다",
        )
    })?;
    header.set_sensitive(true);
    Ok(header)
}

fn invalid(what: &str, reason: &str) -> Error {
    Error::new(ErrorKind::Configuration, format!("{what}: {reason}"))
}

fn read_var(
    lookup: &impl Fn(&str) -> std::result::Result<String, VarError>,
    name: &str,
) -> Result<Secret> {
    // `VarError::NotUnicode`는 변수의 값을 담고 있으므로 원인으로 붙이지 않는다.
    let value = match lookup(name) {
        Ok(value) => Secret::new(value),
        Err(VarError::NotPresent) => return Err(invalid_var(name, "설정되어 있지 않습니다")),
        Err(VarError::NotUnicode(_)) => return Err(invalid_var(name, "유니코드가 아닙니다")),
    };
    check(value.expose()).map_err(|reason| invalid_var(name, reason))?;
    Ok(value)
}

fn invalid_var(name: &str, reason: &str) -> Error {
    invalid(&format!("환경 변수 {name}"), reason)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::ffi::OsString;

    use super::*;

    const KEY: &str = "PSabcdefghijklmnopqrstuvwxyz01234567";
    const SECRET: &str = "s3cr3t+value/with=symbols";

    fn lookup_in(
        vars: &[(&'static str, &'static str)],
    ) -> impl Fn(&str) -> std::result::Result<String, VarError> + use<> {
        let vars: HashMap<&str, &str> = vars.iter().copied().collect();
        move |name| {
            vars.get(name)
                .map(|value| (*value).to_owned())
                .ok_or(VarError::NotPresent)
        }
    }

    fn assert_configuration_error<E: Environment>(result: Result<Credentials<E>>) -> Error {
        let error = result.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Configuration);
        error
    }

    #[test]
    fn kis_auth_1_accepts_ordinary_values_without_checking_length() {
        let keys = Credentials::paper("k", "s").unwrap().into_keys();

        assert_eq!(keys.app_key(), "k");
        assert_eq!(keys.app_secret(), "s");
        assert_eq!(keys.site(), Site::Paper);
        assert_eq!(
            Credentials::live("k", "s").unwrap().into_keys().site(),
            Site::Live
        );
    }

    #[test]
    fn kis_auth_1_rejects_empty_values() {
        assert_configuration_error(Credentials::paper("", SECRET));
        assert_configuration_error(Credentials::live(KEY, ""));
    }

    #[test]
    fn kis_auth_1_rejects_values_containing_whitespace() {
        for bad in [" key", "key ", "ke y", "key\n", "key\t", "key\u{3000}"] {
            assert_configuration_error(Credentials::paper(bad, SECRET));
            assert_configuration_error(Credentials::paper(KEY, bad));
        }
    }

    #[test]
    fn kis_auth_1_rejects_values_that_cannot_be_a_header() {
        for bad in ["ab\u{1}cd", "s\u{7f}", "키값", "key\u{0}"] {
            assert_configuration_error(Credentials::paper(bad, SECRET));
            assert_configuration_error(Credentials::live(KEY, bad));
        }
    }

    #[test]
    fn kis_auth_1_headers_are_built_once_and_hidden() {
        let keys = Credentials::paper(KEY, SECRET).unwrap().into_keys();

        assert_eq!(keys.app_key_header().to_str().unwrap(), KEY);
        assert_eq!(keys.app_secret_header().to_str().unwrap(), SECRET);
        assert!(keys.app_key_header().is_sensitive());
        assert!(keys.app_secret_header().is_sensitive());
    }

    #[test]
    fn kis_auth_2_paper_reads_only_the_paper_variables() {
        let lookup = lookup_in(&[
            ("HOGA_KIS_PAPER_APP_KEY", "paper-key"),
            ("HOGA_KIS_PAPER_APP_SECRET", "paper-secret"),
            ("HOGA_KIS_LIVE_APP_KEY", "live-key"),
            ("HOGA_KIS_LIVE_APP_SECRET", "live-secret"),
        ]);

        let keys = Credentials::<PaperEnvironment>::from_lookup(lookup)
            .unwrap()
            .into_keys();

        assert_eq!(keys.app_key(), "paper-key");
        assert_eq!(keys.app_secret(), "paper-secret");
    }

    #[test]
    fn kis_auth_2_live_reads_only_the_live_variables() {
        let lookup = lookup_in(&[
            ("HOGA_KIS_PAPER_APP_KEY", "paper-key"),
            ("HOGA_KIS_PAPER_APP_SECRET", "paper-secret"),
            ("HOGA_KIS_LIVE_APP_KEY", "live-key"),
            ("HOGA_KIS_LIVE_APP_SECRET", "live-secret"),
        ]);

        let keys = Credentials::<LiveEnvironment>::from_lookup(lookup)
            .unwrap()
            .into_keys();

        assert_eq!(keys.app_key(), "live-key");
        assert_eq!(keys.app_secret(), "live-secret");
    }

    #[test]
    fn kis_auth_2_does_not_fall_back_to_the_other_environment() {
        let lookup = lookup_in(&[
            ("HOGA_KIS_LIVE_APP_KEY", "live-key"),
            ("HOGA_KIS_LIVE_APP_SECRET", "live-secret"),
        ]);

        assert_configuration_error(Credentials::<PaperEnvironment>::from_lookup(lookup));
    }

    #[test]
    fn kis_auth_3_missing_variable_is_named_in_the_error() {
        let lookup = lookup_in(&[("HOGA_KIS_PAPER_APP_KEY", "paper-key")]);

        let error =
            assert_configuration_error(Credentials::<PaperEnvironment>::from_lookup(lookup));

        assert!(error.to_string().contains("HOGA_KIS_PAPER_APP_SECRET"));
    }

    #[test]
    fn kis_auth_3_invalid_variable_is_named_without_its_value() {
        let lookup = lookup_in(&[
            ("HOGA_KIS_PAPER_APP_KEY", "paper-key"),
            ("HOGA_KIS_PAPER_APP_SECRET", "has a-space-inside"),
        ]);

        let error =
            assert_configuration_error(Credentials::<PaperEnvironment>::from_lookup(lookup));

        let shown = format!("{error} {error:?}");
        assert!(shown.contains("HOGA_KIS_PAPER_APP_SECRET"));
        assert!(!shown.contains("a-space-inside"));
    }

    #[test]
    fn kis_auth_3_non_unicode_variable_is_named_without_its_value() {
        let lookup = |_: &str| Err(VarError::NotUnicode(OsString::from("raw-secret-bytes")));

        let error =
            assert_configuration_error(Credentials::<PaperEnvironment>::from_lookup(lookup));

        let shown = format!("{error} {error:?}");
        assert!(shown.contains("HOGA_KIS_PAPER_APP_KEY"));
        assert!(!shown.contains("raw-secret-bytes"));
    }

    #[test]
    fn kis_auth_5_debug_shows_neither_key_nor_secret() {
        let credentials = Credentials::paper(KEY, SECRET).unwrap();
        let keys = credentials.clone().into_keys();

        let shown = format!("{credentials:?} {credentials:#?} {keys:?}");

        assert!(!shown.contains(KEY));
        assert!(!shown.contains(SECRET));
        assert!(!shown.contains(&KEY[..8]));
    }

    #[test]
    fn kis_auth_5_rejection_error_does_not_show_the_values() {
        let error = Credentials::paper("bad key value", "bad secret value").unwrap_err();

        let shown = format!("{error} {error:?}");

        assert!(!shown.contains("bad key value"));
        assert!(!shown.contains("bad secret value"));
    }

    #[test]
    fn kis_auth_40_token_key_names_the_broker_and_the_environment() {
        let paper = Credentials::paper("abc", SECRET)
            .unwrap()
            .into_keys()
            .token_key()
            .unwrap();
        let live = Credentials::live("abc", SECRET)
            .unwrap()
            .into_keys()
            .token_key()
            .unwrap();

        assert_eq!(paper.to_string(), "kis-paper-ba7816bf8f01cfea");
        assert_eq!(live.to_string(), "kis-live-ba7816bf8f01cfea");
    }

    #[test]
    fn kis_auth_40_token_key_does_not_depend_on_the_secret() {
        let one = Credentials::paper(KEY, "secret-one").unwrap().into_keys();
        let two = Credentials::paper(KEY, "secret-two").unwrap().into_keys();

        assert_eq!(one.token_key().unwrap(), two.token_key().unwrap());
    }
}
