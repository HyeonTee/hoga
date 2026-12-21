//! Tokens and token stores (`docs/spec/core-token-store.md`, ADR-0008).

mod file;
mod memory;

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub use file::FileTokenStore;
use jiff::Timestamp;
pub use memory::MemoryTokenStore;
use sha2::{Digest, Sha256};

use crate::error::{Error, ErrorKind, Result};
use crate::secret::Secret;

/// The future returned by [`TokenStore`] methods.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The length of the fingerprint used in file names (CORE-TOKEN-3).
const SHORT_FINGERPRINT_LEN: usize = 16;

/// The maximum length of a token. Measured tokens are around 350 characters.
const MAX_TOKEN_LEN: usize = 8 * 1024;

/// The name of one token.
///
/// It consists of the broker, the environment and the fingerprint of the app key. It
/// contains no secret, so it is safe to use in logs and file names. Paper trading and live,
/// and different app keys, have different names.
///
/// `Display` prints a short name that a store can use to tell entries apart, for example
/// `kis-paper-ba7816bf8f01cfea`.
///
/// ```
/// use hoga_core::{Secret, TokenKey};
///
/// let key = TokenKey::new("kis", "paper", &Secret::new("abc"))?;
/// assert_eq!(key.to_string(), "kis-paper-ba7816bf8f01cfea");
/// # Ok::<(), hoga_core::Error>(())
/// ```
///
/// The app key is accepted only as a [`Secret`]. Passing the app key where a label belongs
/// does not compile.
///
/// ```compile_fail
/// use hoga_core::{Secret, TokenKey};
///
/// let app_key = Secret::new("abc");
/// let key = TokenKey::new("kis", &app_key, "paper");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TokenKey {
    broker: String,
    environment: String,
    fingerprint: String,
}

impl TokenKey {
    /// Creates a name from a broker, an environment and an app key.
    ///
    /// The app key is stored as its SHA-256 fingerprint; the original value is not kept.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Configuration`] if the broker label or the environment label is
    /// empty or contains a character other than a lowercase ASCII letter or a digit. The
    /// labels are used in file names, so characters that could escape the directory are not
    /// accepted.
    pub fn new(broker: &str, environment: &str, app_key: &Secret) -> Result<Self> {
        check_label("broker", broker)?;
        check_label("environment", environment)?;
        let digest = Sha256::digest(app_key.expose().as_bytes());
        let mut fingerprint = String::with_capacity(digest.len() * 2);
        for byte in digest {
            fingerprint.push(hex_digit(byte >> 4));
            fingerprint.push(hex_digit(byte & 0x0f));
        }
        Ok(Self {
            broker: broker.to_owned(),
            environment: environment.to_owned(),
            fingerprint,
        })
    }

    /// Returns the broker, for example `kis`.
    #[must_use]
    pub fn broker(&self) -> &str {
        &self.broker
    }

    /// Returns the environment, for example `paper` or `live`.
    #[must_use]
    pub fn environment(&self) -> &str {
        &self.environment
    }

    /// Returns the SHA-256 of the app key as 64 hexadecimal characters.
    #[must_use]
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }
}

/// Converts one 4-bit value to a lowercase hexadecimal digit. Does not allocate.
fn hex_digit(nibble: u8) -> char {
    char::from_digit(u32::from(nibble), 16).unwrap_or('0')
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
            format!("token key: the {what} label must contain only lowercase letters and digits"),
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

/// An access token and its expiry time.
///
/// The shape of the token is validated on construction. From then on the type guarantees
/// that the token is not empty, is at most 8 KiB, and is ASCII without whitespace or control
/// characters. It can therefore be used as an HTTP header value as is.
///
/// `Debug` does not print the token. The token is available only through
/// [`expose_token`](Self::expose_token).
///
/// ```
/// use hoga_core::StoredToken;
/// use jiff::Timestamp;
///
/// let expires_at = Timestamp::from_second(1_797_572_111)?;
/// assert!(StoredToken::new("eyJ0eXAi.body.sig", expires_at).is_ok());
/// assert!(StoredToken::new("bad\ntoken", expires_at).is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct StoredToken {
    token: Secret,
    expires_at: Timestamp,
}

impl StoredToken {
    /// Creates a token from values read from a store.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::Decode`] if the token is empty, is longer than 8 KiB, or contains
    /// whitespace, a control character or a non-ASCII character. The error does not contain
    /// the token.
    pub fn new(token: impl Into<String>, expires_at: Timestamp) -> Result<Self> {
        Self::from_secret(Secret::new(token), expires_at)
    }

    /// Creates a token from one that is already wrapped in a [`Secret`]. The token is not
    /// copied.
    ///
    /// # Errors
    ///
    /// Same as [`new`](Self::new).
    pub fn from_secret(token: Secret, expires_at: Timestamp) -> Result<Self> {
        let text = token.expose();
        let valid = !text.is_empty()
            && text.len() <= MAX_TOKEN_LEN
            && text.bytes().all(|byte| byte.is_ascii_graphic());
        if !valid {
            return Err(Error::new(
                ErrorKind::Decode,
                "token is empty, too long, or contains a character that is not allowed",
            ));
        }
        Ok(Self { token, expires_at })
    }

    /// Returns the token.
    ///
    /// Use it only to write the token to a store. Do not put it in a log or an error
    /// message.
    #[must_use]
    pub fn expose_token(&self) -> &str {
        self.token.expose()
    }

    /// Returns the time at which the token expires.
    #[must_use]
    pub fn expires_at(&self) -> Timestamp {
        self.expires_at
    }
}

/// A place to keep tokens.
///
/// The provided implementations are [`MemoryTokenStore`] and [`FileTokenStore`]. Implement
/// this trait to keep tokens somewhere else, such as the operating system keychain or an
/// external store.
///
/// An implementation must store only the contents of a [`StoredToken`]. It neither receives
/// nor stores the app key and the app secret. The methods may be called concurrently from
/// different threads.
pub trait TokenStore: Send + Sync + 'static {
    /// Loads the stored token, or returns `None` if there is none.
    ///
    /// The caller decides whether a token has expired, so an expired token is returned as
    /// is.
    fn load<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<Option<StoredToken>>>;

    /// Saves a token, replacing any token with the same name.
    fn save<'a>(&'a self, key: &'a TokenKey, token: &'a StoredToken) -> BoxFuture<'a, Result<()>>;

    /// Removes a token. It is not an error if there is none.
    fn remove<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<()>>;
}

/// Lets a store be shared with other parts of the program.
///
/// ```
/// use std::sync::Arc;
///
/// use hoga_core::{MemoryTokenStore, TokenStore};
///
/// fn takes(store: impl TokenStore) {}
///
/// let store = Arc::new(MemoryTokenStore::new());
/// takes(Arc::clone(&store));
/// ```
impl<T: TokenStore + ?Sized> TokenStore for Arc<T> {
    fn load<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<Option<StoredToken>>> {
        (**self).load(key)
    }

    fn save<'a>(&'a self, key: &'a TokenKey, token: &'a StoredToken) -> BoxFuture<'a, Result<()>> {
        (**self).save(key, token)
    }

    fn remove<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<()>> {
        (**self).remove(key)
    }
}

impl<T: TokenStore + ?Sized> TokenStore for Box<T> {
    fn load<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<Option<StoredToken>>> {
        (**self).load(key)
    }

    fn save<'a>(&'a self, key: &'a TokenKey, token: &'a StoredToken) -> BoxFuture<'a, Result<()>> {
        (**self).save(key, token)
    }

    fn remove<'a>(&'a self, key: &'a TokenKey) -> BoxFuture<'a, Result<()>> {
        (**self).remove(key)
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    pub(crate) const APP_KEY: &str = "PSabcdefghijklmnopqrstuvwxyz01234567";
    pub(crate) const TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzUxMiJ9.token-body.signature";

    pub(crate) fn key(environment: &str) -> TokenKey {
        TokenKey::new("kis", environment, &Secret::new(APP_KEY)).unwrap()
    }

    pub(crate) fn stored(value: &str, expires_at: Timestamp) -> StoredToken {
        StoredToken::new(value, expires_at).unwrap()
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
    fn core_token_1_key_is_made_of_broker_environment_and_fingerprint() {
        let key = key("paper");

        assert_eq!(key.broker(), "kis");
        assert_eq!(key.environment(), "paper");
        assert_eq!(key.fingerprint().len(), 64);
        assert!(key.fingerprint().bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn core_token_1_fingerprint_is_the_sha256_of_the_app_key() {
        let key = TokenKey::new("kis", "paper", &Secret::new("abc")).unwrap();

        assert_eq!(
            key.fingerprint(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn core_token_1_paper_and_live_have_different_keys() {
        assert_ne!(key("paper"), key("live"));
        assert_eq!(key("live").environment(), "live");
    }

    #[test]
    fn core_token_1_different_app_keys_have_different_keys() {
        assert_ne!(
            key("paper"),
            TokenKey::new("kis", "paper", &Secret::new("another-app-key")).unwrap()
        );
    }

    #[test]
    fn core_token_1_key_does_not_reveal_the_app_key() {
        let key = key("paper");

        let shown = format!("{key} {key:?}");

        assert!(!shown.contains(APP_KEY));
    }

    #[test]
    fn core_token_3_display_uses_the_first_16_characters_of_the_fingerprint() {
        let key = key("paper");

        let expected = format!("kis-paper-{}", &key.fingerprint()[..16]);

        assert_eq!(key.to_string(), expected);
    }

    #[test]
    fn core_token_3_labels_that_could_leave_the_directory_are_rejected() {
        for (broker, environment) in [
            ("", "paper"),
            ("kis", ""),
            ("../kis", "paper"),
            ("kis", "pa/per"),
            ("kis", "paper."),
            ("KIS", "paper"),
            ("kis", "pa per"),
        ] {
            let error = TokenKey::new(broker, environment, &Secret::new(APP_KEY)).unwrap_err();
            assert_eq!(
                error.kind(),
                ErrorKind::Configuration,
                "{broker:?} {environment:?}"
            );
        }
    }

    #[test]
    fn core_token_9_stored_token_debug_does_not_show_the_token() {
        let token = stored(TOKEN, at(1_797_572_111));

        let shown = format!("{token:?} {token:#?}");

        assert!(!shown.contains(TOKEN));
        assert!(!shown.contains("eyJ0"));
        assert_eq!(token.expose_token(), TOKEN);
    }

    #[test]
    fn core_token_10_tokens_that_cannot_be_a_header_value_are_rejected() {
        let long = "a".repeat(MAX_TOKEN_LEN + 1);
        for bad in [
            "",
            " ",
            "bad token",
            "bad\ntoken",
            "tab\t",
            "\u{7f}",
            "tokén",
            &long,
        ] {
            let error = StoredToken::new(bad, at(1)).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Decode, "{bad:?}");
            if bad.is_ascii() && bad.len() > 3 && bad.len() < 100 {
                assert!(!format!("{error} {error:?}").contains(bad), "{bad:?}");
            }
        }
        assert!(StoredToken::new("a".repeat(MAX_TOKEN_LEN), at(1)).is_ok());
        assert!(StoredToken::new(TOKEN, at(1)).is_ok());
    }

    #[tokio::test]
    async fn core_token_11_shared_and_boxed_stores_are_stores() {
        fn assert_store<T: TokenStore>(_: &T) {}
        let key = key("paper");
        let shared = Arc::new(MemoryTokenStore::new());
        let boxed: Box<dyn TokenStore> = Box::new(Arc::clone(&shared));
        assert_store(&shared);
        assert_store(&boxed);

        boxed
            .save(&key, &stored("token", at(2_000_000_000)))
            .await
            .unwrap();

        // The wrapper and the original are the same store.
        let loaded = shared.load(&key).await.unwrap().unwrap();
        assert_eq!(loaded.expose_token(), "token");
        boxed.remove(&key).await.unwrap();
        assert!(shared.load(&key).await.unwrap().is_none());
    }

    #[test]
    fn token_store_can_be_used_as_a_trait_object() {
        fn assert_object_safe(_: &dyn TokenStore) {}
        assert_object_safe(&MemoryTokenStore::new());
    }
}
