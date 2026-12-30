//! Credentials (TOSS-AUTH-1 to TOSS-AUTH-5).

use std::env::VarError;
use std::fmt;

use hoga_core::{Error, ErrorKind, Result, Secret, TokenKey};

/// The environment variable the client ID is read from (TOSS-AUTH-2).
const CLIENT_ID_VAR: &str = "HOGA_TOSS_LIVE_CLIENT_ID";
/// The environment variable the client secret is read from (TOSS-AUTH-2).
const CLIENT_SECRET_VAR: &str = "HOGA_TOSS_LIVE_CLIENT_SECRET";

/// A client ID and client secret issued by Toss Securities.
///
/// Toss Securities has one environment, the live one, so the only constructor is
/// [`Credentials::live`]. The name says that the keys reach real accounts.
///
/// The values are validated once on construction. After that the type guarantees that they
/// are non-empty ASCII without whitespace or control characters. `Debug` does not print the
/// values.
///
/// ```
/// use hoga_toss::Credentials;
///
/// let credentials = Credentials::live("my-client-id", "my-client-secret")?;
/// assert!(!format!("{credentials:?}").contains("my-client-secret"));
/// # Ok::<(), hoga_toss::Error>(())
/// ```
#[derive(Clone)]
pub struct Credentials {
    keys: Keys,
}

impl Credentials {
    /// Creates credentials from a client ID and a client secret.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Configuration`] if the client ID or the client secret is empty or
    /// contains whitespace, a control character or a non-ASCII character. The error does not
    /// contain the values.
    pub fn live(client_id: impl Into<String>, client_secret: impl Into<String>) -> Result<Self> {
        let client_id = Secret::new(client_id);
        let client_secret = Secret::new(client_secret);
        check(client_id.expose()).map_err(|reason| invalid("client ID", reason))?;
        check(client_secret.expose()).map_err(|reason| invalid("client secret", reason))?;
        Ok(Self::from_secrets(client_id, client_secret))
    }

    /// Reads from the environment variables. `.env` files are not read (TOSS-AUTH-4).
    pub(crate) fn from_env() -> Result<Self> {
        Self::from_lookup(|name| std::env::var(name))
    }

    fn from_lookup(lookup: impl Fn(&str) -> std::result::Result<String, VarError>) -> Result<Self> {
        Ok(Self::from_secrets(
            read_var(&lookup, CLIENT_ID_VAR)?,
            read_var(&lookup, CLIENT_SECRET_VAR)?,
        ))
    }

    fn from_secrets(client_id: Secret, client_secret: Secret) -> Self {
        Self {
            keys: Keys {
                client_id,
                client_secret,
            },
        }
    }

    /// The validated values. The builder keeps them.
    pub(crate) fn into_keys(self) -> Keys {
        self.keys
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("client_id", &self.keys.client_id)
            .field("client_secret", &self.keys.client_secret)
            .finish()
    }
}

/// A validated client ID and client secret. They are sent only in the body of the token
/// issuance request.
#[derive(Clone)]
pub(crate) struct Keys {
    client_id: Secret,
    client_secret: Secret,
}

impl Keys {
    pub(crate) fn client_id(&self) -> &str {
        self.client_id.expose()
    }

    pub(crate) fn client_secret(&self) -> &str {
        self.client_secret.expose()
    }

    /// The name of the token obtained with these credentials (TOSS-AUTH-40). Both modes use
    /// the live environment, so they share it.
    pub(crate) fn token_key(&self) -> Result<TokenKey> {
        TokenKey::new("toss", "live", &self.client_id)
    }
}

impl fmt::Debug for Keys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keys")
            .field("client_id", &self.client_id)
            .field("client_secret", &self.client_secret)
            .finish()
    }
}

/// Checks that a value has a shape usable as a credential. The length and the prefix are not
/// checked.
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

    const ID: &str = "tsck_live_abcdefghijklmnopqrstuvwxyz0123";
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
    fn toss_auth_1_accepts_ordinary_values_without_checking_length_or_prefix() {
        let keys = Credentials::live("k", "s").unwrap().into_keys();

        assert_eq!(keys.client_id(), "k");
        assert_eq!(keys.client_secret(), "s");
    }

    #[test]
    fn toss_auth_1_rejects_empty_values() {
        assert_configuration_error(Credentials::live("", SECRET));
        assert_configuration_error(Credentials::live(ID, ""));
    }

    #[test]
    fn toss_auth_1_rejects_values_containing_whitespace() {
        for bad in [" key", "key ", "ke y", "key\n", "key\t", "key\u{3000}"] {
            assert_configuration_error(Credentials::live(bad, SECRET));
            assert_configuration_error(Credentials::live(ID, bad));
        }
    }

    #[test]
    fn toss_auth_1_rejects_values_that_are_not_visible_ascii() {
        for bad in ["ab\u{1}cd", "s\u{7f}", "키값", "key\u{0}"] {
            assert_configuration_error(Credentials::live(bad, SECRET));
            assert_configuration_error(Credentials::live(ID, bad));
        }
    }

    #[test]
    fn toss_auth_2_reads_the_live_variables() {
        let lookup = lookup_in(&[
            ("HOGA_TOSS_LIVE_CLIENT_ID", "live-id"),
            ("HOGA_TOSS_LIVE_CLIENT_SECRET", "live-secret"),
            ("HOGA_TOSS_PAPER_CLIENT_ID", "not-read"),
        ]);

        let keys = Credentials::from_lookup(lookup).unwrap().into_keys();

        assert_eq!(keys.client_id(), "live-id");
        assert_eq!(keys.client_secret(), "live-secret");
    }

    #[test]
    fn toss_auth_3_missing_variable_is_named_in_the_error() {
        let lookup = lookup_in(&[("HOGA_TOSS_LIVE_CLIENT_ID", "live-id")]);

        let error = assert_configuration_error(Credentials::from_lookup(lookup));

        assert!(error.to_string().contains("HOGA_TOSS_LIVE_CLIENT_SECRET"));
    }

    #[test]
    fn toss_auth_3_invalid_variable_is_named_without_its_value() {
        let lookup = lookup_in(&[
            ("HOGA_TOSS_LIVE_CLIENT_ID", "live-id"),
            ("HOGA_TOSS_LIVE_CLIENT_SECRET", "has a-space-inside"),
        ]);

        let error = assert_configuration_error(Credentials::from_lookup(lookup));

        let shown = format!("{error} {error:?}");
        assert!(shown.contains("HOGA_TOSS_LIVE_CLIENT_SECRET"));
        assert!(!shown.contains("a-space-inside"));
    }

    #[test]
    fn toss_auth_3_non_unicode_variable_is_named_without_its_value() {
        let lookup = |_: &str| Err(VarError::NotUnicode(OsString::from("raw-secret-bytes")));

        let error = assert_configuration_error(Credentials::from_lookup(lookup));

        let shown = format!("{error} {error:?}");
        assert!(shown.contains("HOGA_TOSS_LIVE_CLIENT_ID"));
        assert!(!shown.contains("raw-secret-bytes"));
    }

    #[test]
    fn toss_auth_5_debug_shows_neither_id_nor_secret() {
        let credentials = Credentials::live(ID, SECRET).unwrap();
        let keys = credentials.clone().into_keys();

        let shown = format!("{credentials:?} {credentials:#?} {keys:?}");

        assert!(!shown.contains(ID));
        assert!(!shown.contains(SECRET));
        assert!(!shown.contains(&ID[..12]));
    }

    #[test]
    fn toss_auth_5_rejection_error_does_not_show_the_values() {
        let error = Credentials::live("bad id value", "bad secret value").unwrap_err();

        let shown = format!("{error} {error:?}");

        assert!(!shown.contains("bad id value"));
        assert!(!shown.contains("bad secret value"));
    }

    #[test]
    fn toss_auth_40_token_key_names_the_broker_and_the_live_environment() {
        let key = Credentials::live("abc", SECRET)
            .unwrap()
            .into_keys()
            .token_key()
            .unwrap();

        assert_eq!(key.to_string(), "toss-live-ba7816bf8f01cfea");
    }

    #[test]
    fn toss_auth_40_token_key_does_not_depend_on_the_secret() {
        let one = Credentials::live(ID, "secret-one").unwrap().into_keys();
        let two = Credentials::live(ID, "secret-two").unwrap().into_keys();

        assert_eq!(one.token_key().unwrap(), two.token_key().unwrap());
    }
}
