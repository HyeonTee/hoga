//! A wrapper type for secrets (ADR-0011).

use std::fmt;

use zeroize::Zeroizing;

/// The fixed text printed by `Debug`.
const REDACTED: &str = "[REDACTED]";

/// A string that must not be revealed, such as an app key, an app secret or a token.
///
/// `Debug` prints a fixed text in place of the value. `Display` and `Serialize` are not
/// implemented. The contents are erased when the value is dropped.
#[derive(Clone)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    /// Wraps a value.
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// Returns the wrapped value.
    ///
    /// Do not put the returned value in a log or an error message.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kis_auth_5_debug_never_shows_the_value() {
        let secret = Secret::new("super-secret-value");

        assert_eq!(format!("{secret:?}"), REDACTED);
        assert_eq!(format!("{secret:#?}"), REDACTED);
    }

    #[test]
    fn expose_returns_the_original_value() {
        assert_eq!(Secret::new("value").expose(), "value");
    }
}
