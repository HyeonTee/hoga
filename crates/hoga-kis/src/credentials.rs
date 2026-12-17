//! 인증 정보 (KIS-AUTH-1 ~ KIS-AUTH-5).

use std::env::VarError;
use std::fmt;

use hoga_core::{Error, ErrorKind, Result, Secret, TokenKey};

use crate::environment::Environment;

/// 한국투자증권이 발급한 앱 키와 시크릿.
///
/// 만들 때 한 번 검증하며, 그 뒤로는 값이 비어 있지 않고 공백을 포함하지 않음을 타입이
/// 보증한다. `Debug`는 값을 출력하지 않는다.
///
/// ```
/// use hoga_kis::Credentials;
///
/// let credentials = Credentials::new("my-app-key", "my-app-secret")?;
/// assert!(!format!("{credentials:?}").contains("my-app-secret"));
/// # Ok::<(), hoga_kis::Error>(())
/// ```
#[derive(Clone)]
pub struct Credentials {
    app_key: Secret,
    app_secret: Secret,
}

impl Credentials {
    /// 앱 키와 시크릿으로 인증 정보를 만든다.
    ///
    /// # Errors
    ///
    /// 앱 키나 시크릿이 비어 있거나 공백 문자를 포함하면
    /// [`ErrorKind::Configuration`] 오류를 돌려준다.
    pub fn new(app_key: impl Into<String>, app_secret: impl Into<String>) -> Result<Self> {
        let app_key = Secret::new(app_key);
        let app_secret = Secret::new(app_secret);
        check(app_key.expose()).map_err(|reason| invalid("앱 키", reason))?;
        check(app_secret.expose()).map_err(|reason| invalid("시크릿", reason))?;
        Ok(Self {
            app_key,
            app_secret,
        })
    }

    /// 환경에 해당하는 환경 변수에서 읽는다. `.env` 파일은 읽지 않는다 (KIS-AUTH-4).
    #[cfg_attr(
        test,
        expect(
            dead_code,
            reason = "빌더가 붙기 전에는 쓰는 곳이 없다. 변수를 고르고 검증하는 부분은 from_lookup으로 시험한다"
        )
    )]
    pub(crate) fn from_env(environment: Environment) -> Result<Self> {
        Self::from_lookup(environment, |name| std::env::var(name))
    }

    fn from_lookup(
        environment: Environment,
        lookup: impl Fn(&str) -> std::result::Result<String, VarError>,
    ) -> Result<Self> {
        Ok(Self {
            app_key: read_var(&lookup, environment.app_key_var())?,
            app_secret: read_var(&lookup, environment.app_secret_var())?,
        })
    }

    pub(crate) fn app_key(&self) -> &str {
        self.app_key.expose()
    }

    pub(crate) fn app_secret(&self) -> &str {
        self.app_secret.expose()
    }

    /// 이 인증 정보로 받는 토큰의 이름 (KIS-AUTH-40).
    pub(crate) fn token_key(&self, environment: Environment) -> Result<TokenKey> {
        TokenKey::new("kis", environment.as_str(), self.app_key.expose())
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("app_key", &self.app_key)
            .field("app_secret", &self.app_secret)
            .finish()
    }
}

/// 값이 인증 정보로 쓸 수 있는 모양인지 본다. 길이와 문자 종류는 보지 않는다.
fn check(value: &str) -> std::result::Result<(), &'static str> {
    if value.is_empty() {
        Err("비어 있습니다")
    } else if value.chars().any(char::is_whitespace) {
        Err("공백 문자가 들어 있습니다")
    } else {
        Ok(())
    }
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

    fn assert_configuration_error(result: Result<Credentials>) -> Error {
        let error = result.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Configuration);
        error
    }

    #[test]
    fn kis_auth_1_accepts_ordinary_values_without_checking_length() {
        let credentials = Credentials::new("k", "s").unwrap();

        assert_eq!(credentials.app_key(), "k");
        assert_eq!(credentials.app_secret(), "s");
    }

    #[test]
    fn kis_auth_1_rejects_empty_values() {
        assert_configuration_error(Credentials::new("", SECRET));
        assert_configuration_error(Credentials::new(KEY, ""));
    }

    #[test]
    fn kis_auth_1_rejects_values_containing_whitespace() {
        for bad in [" key", "key ", "ke y", "key\n", "key\t", "key\u{3000}"] {
            assert_configuration_error(Credentials::new(bad, SECRET));
            assert_configuration_error(Credentials::new(KEY, bad));
        }
    }

    #[test]
    fn kis_auth_2_paper_reads_only_the_paper_variables() {
        let lookup = lookup_in(&[
            ("HOGA_KIS_PAPER_APP_KEY", "paper-key"),
            ("HOGA_KIS_PAPER_APP_SECRET", "paper-secret"),
            ("HOGA_KIS_LIVE_APP_KEY", "live-key"),
            ("HOGA_KIS_LIVE_APP_SECRET", "live-secret"),
        ]);

        let credentials = Credentials::from_lookup(Environment::Paper, lookup).unwrap();

        assert_eq!(credentials.app_key(), "paper-key");
        assert_eq!(credentials.app_secret(), "paper-secret");
    }

    #[test]
    fn kis_auth_2_live_reads_only_the_live_variables() {
        let lookup = lookup_in(&[
            ("HOGA_KIS_PAPER_APP_KEY", "paper-key"),
            ("HOGA_KIS_PAPER_APP_SECRET", "paper-secret"),
            ("HOGA_KIS_LIVE_APP_KEY", "live-key"),
            ("HOGA_KIS_LIVE_APP_SECRET", "live-secret"),
        ]);

        let credentials = Credentials::from_lookup(Environment::Live, lookup).unwrap();

        assert_eq!(credentials.app_key(), "live-key");
        assert_eq!(credentials.app_secret(), "live-secret");
    }

    #[test]
    fn kis_auth_2_does_not_fall_back_to_the_other_environment() {
        let lookup = lookup_in(&[
            ("HOGA_KIS_LIVE_APP_KEY", "live-key"),
            ("HOGA_KIS_LIVE_APP_SECRET", "live-secret"),
        ]);

        assert_configuration_error(Credentials::from_lookup(Environment::Paper, lookup));
    }

    #[test]
    fn kis_auth_3_missing_variable_is_named_in_the_error() {
        let lookup = lookup_in(&[("HOGA_KIS_PAPER_APP_KEY", "paper-key")]);

        let error =
            assert_configuration_error(Credentials::from_lookup(Environment::Paper, lookup));

        assert!(error.to_string().contains("HOGA_KIS_PAPER_APP_SECRET"));
    }

    #[test]
    fn kis_auth_3_invalid_variable_is_named_without_its_value() {
        let lookup = lookup_in(&[
            ("HOGA_KIS_PAPER_APP_KEY", "paper-key"),
            ("HOGA_KIS_PAPER_APP_SECRET", "has a-space-inside"),
        ]);

        let error =
            assert_configuration_error(Credentials::from_lookup(Environment::Paper, lookup));

        let shown = format!("{error} {error:?}");
        assert!(shown.contains("HOGA_KIS_PAPER_APP_SECRET"));
        assert!(!shown.contains("a-space-inside"));
    }

    #[test]
    fn kis_auth_3_non_unicode_variable_is_named_without_its_value() {
        let lookup = |_: &str| Err(VarError::NotUnicode(OsString::from("raw-secret-bytes")));

        let error =
            assert_configuration_error(Credentials::from_lookup(Environment::Paper, lookup));

        let shown = format!("{error} {error:?}");
        assert!(shown.contains("HOGA_KIS_PAPER_APP_KEY"));
        assert!(!shown.contains("raw-secret-bytes"));
    }

    #[test]
    fn kis_auth_5_debug_shows_neither_key_nor_secret() {
        let credentials = Credentials::new(KEY, SECRET).unwrap();

        let shown = format!("{credentials:?} {credentials:#?}");

        assert!(!shown.contains(KEY));
        assert!(!shown.contains(SECRET));
        assert!(!shown.contains(&KEY[..8]));
    }

    #[test]
    fn kis_auth_5_rejection_error_does_not_show_the_values() {
        let error = Credentials::new("bad key value", "bad secret value").unwrap_err();

        let shown = format!("{error} {error:?}");

        assert!(!shown.contains("bad key value"));
        assert!(!shown.contains("bad secret value"));
    }

    #[test]
    fn kis_auth_40_token_key_names_the_broker_and_the_environment() {
        let credentials = Credentials::new("abc", SECRET).unwrap();

        let paper = credentials.token_key(Environment::Paper).unwrap();
        let live = credentials.token_key(Environment::Live).unwrap();

        assert_eq!(paper.to_string(), "kis-paper-ba7816bf8f01cfea");
        assert_eq!(live.to_string(), "kis-live-ba7816bf8f01cfea");
    }

    #[test]
    fn kis_auth_40_token_key_does_not_depend_on_the_secret() {
        let one = Credentials::new(KEY, "secret-one").unwrap();
        let two = Credentials::new(KEY, "secret-two").unwrap();

        assert_eq!(
            one.token_key(Environment::Paper).unwrap(),
            two.token_key(Environment::Paper).unwrap()
        );
    }
}
