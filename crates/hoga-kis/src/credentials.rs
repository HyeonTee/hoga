//! Credentials (KIS-AUTH-1 to KIS-AUTH-5).

use std::env::VarError;
use std::fmt;
use std::marker::PhantomData;

use hoga_core::mode::{Environment, LiveEnvironment, PaperEnvironment};
use hoga_core::{Error, ErrorKind, Result, Secret, TokenKey};
use reqwest::header::HeaderValue;

use crate::environment::Site;

/// An app key and app secret issued by Korea Investment & Securities (KIS). The type records
/// which environment the keys belong to.
///
/// Create paper trading keys with [`Credentials::paper`] and live keys with
/// [`Credentials::live`]. The builder takes only credentials for its mode's environment, so
/// code that puts paper trading keys into a live client does not compile (KIS-CLIENT-9).
///
/// The values are validated once on construction. After that the type guarantees that they
/// are non-empty ASCII without whitespace or control characters. `Debug` does not print the
/// values.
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
    /// Creates credentials from a paper trading app key and app secret.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Configuration`] if the app key or app secret is empty or contains
    /// whitespace, a control character or a non-ASCII character. The error does not contain
    /// the values.
    pub fn paper(app_key: impl Into<String>, app_secret: impl Into<String>) -> Result<Self> {
        Self::checked(app_key, app_secret)
    }
}

impl Credentials<LiveEnvironment> {
    /// Creates credentials from a live app key and app secret.
    ///
    /// # Errors
    ///
    /// The same as [`Credentials::paper`].
    pub fn live(app_key: impl Into<String>, app_secret: impl Into<String>) -> Result<Self> {
        Self::checked(app_key, app_secret)
    }
}

impl<E: Environment> Credentials<E> {
    /// Creates credentials with the environment as a type parameter. The public constructors
    /// are separate per environment.
    pub(crate) fn checked(
        app_key: impl Into<String>,
        app_secret: impl Into<String>,
    ) -> Result<Self> {
        let app_key = Secret::new(app_key);
        let app_secret = Secret::new(app_secret);
        check(app_key.expose()).map_err(|reason| invalid("app key", reason))?;
        check(app_secret.expose()).map_err(|reason| invalid("app secret", reason))?;
        Self::from_secrets(app_key, app_secret)
    }

    /// Reads from the environment variables of the environment. `.env` files are not read
    /// (KIS-AUTH-4).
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

    /// The value with the environment erased. The builder keeps it.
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

/// A validated app key and app secret, with the header values to attach to requests.
///
/// The header values are built once on construction. A value that passed validation always
/// converts to a header value.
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

    /// The `appkey` header of a request. It is redacted in debug output.
    pub(crate) fn app_key_header(&self) -> &HeaderValue {
        &self.app_key_header
    }

    /// The `appsecret` header of a request. It is redacted in debug output.
    pub(crate) fn app_secret_header(&self) -> &HeaderValue {
        &self.app_secret_header
    }

    /// The environment that issued these keys.
    #[cfg(test)]
    pub(crate) fn site(&self) -> Site {
        self.site
    }

    /// The name of the token obtained with these credentials (KIS-AUTH-40).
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

/// Checks that a value has a shape usable as a credential. The length is not checked.
fn check(value: &str) -> std::result::Result<(), &'static str> {
    if value.is_empty() {
        Err("is empty")
    } else if value.chars().any(char::is_whitespace) {
        Err("contains whitespace")
    } else if !value.bytes().all(|byte| byte.is_ascii_graphic()) {
        Err("contains a control character or a non-ASCII character")
    } else {
        Ok(())
    }
}

/// Turns a validated value into a header value, marked so that the HTTP library redacts it in
/// debug output.
fn secret_header(secret: &Secret) -> Result<HeaderValue> {
    // A value that passed validation is visible ASCII only, so this does not fail.
    let mut header = HeaderValue::from_str(secret.expose()).map_err(|_| {
        Error::new(
            ErrorKind::Configuration,
            "cannot turn the credentials into an HTTP header value",
        )
    })?;
    header.set_sensitive(true);
    Ok(header)
}

fn invalid(what: &str, reason: &str) -> Error {
    Error::new(ErrorKind::Configuration, format!("{what} {reason}"))
}

fn read_var(
    lookup: &impl Fn(&str) -> std::result::Result<String, VarError>,
    name: &str,
) -> Result<Secret> {
    // `VarError::NotUnicode` holds the variable's value, so it is not attached as the source.
    let value = match lookup(name) {
        Ok(value) => Secret::new(value),
        Err(VarError::NotPresent) => return Err(invalid_var(name, "is not set")),
        Err(VarError::NotUnicode(_)) => return Err(invalid_var(name, "is not valid Unicode")),
    };
    check(value.expose()).map_err(|reason| invalid_var(name, reason))?;
    Ok(value)
}

fn invalid_var(name: &str, reason: &str) -> Error {
    invalid(&format!("environment variable {name}"), reason)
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
