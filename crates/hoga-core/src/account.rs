//! Account numbers (ADR-0011, `docs/spec/core-types.md`).

use std::fmt;
use std::str::FromStr;

use crate::{Error, ErrorKind, Result};

const MIN_DIGITS: usize = 8;
const MAX_DIGITS: usize = 20;
/// Number of trailing digits shown in output.
const VISIBLE: usize = 4;

/// An account number.
///
/// An account number is personal financial information. `Debug` and `Display` show only the
/// last four digits, so accounts can be told apart in logs without revealing the full number.
/// The full number is available only through [`expose`](Self::expose).
///
/// Hyphens are only notation: the same number with or without them is the same account.
///
/// ```
/// use hoga_core::AccountId;
///
/// let account = AccountId::new("12345678-01")?;
/// assert_eq!(account, AccountId::new("1234567801")?);
/// assert_eq!(account.to_string(), "****7801");
/// assert_eq!(format!("{account:?}"), "AccountId(****7801)");
/// assert_eq!(account.expose(), "1234567801");
/// # Ok::<(), hoga_core::Error>(())
/// ```
///
/// Serialization is not provided (CORE-TYPE-43), so the full number cannot end up in a
/// configuration file or a log by accident.
///
/// ```compile_fail
/// use hoga_core::AccountId;
///
/// fn serializable<T: serde::Serialize>() {}
///
/// serializable::<AccountId>();
/// ```
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccountId {
    /// The digits, without hyphens.
    digits: Box<str>,
}

impl AccountId {
    /// Creates an account number. Single hyphens are allowed between digits.
    ///
    /// Only the format is checked. The number of digits a particular broker requires is
    /// checked when one of that broker's features is called.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::InvalidRequest`] if the text contains a character other than a
    /// digit or a hyphen, has fewer than 8 or more than 20 digits, or has a hyphen at the
    /// start, at the end, or next to another hyphen. The error message does not contain the
    /// input.
    pub fn new(text: &str) -> Result<Self> {
        let mut digits = String::with_capacity(text.len());
        // A hyphen may only come right after a digit, and a digit must follow it.
        let mut after_digit = false;
        for character in text.chars() {
            match character {
                '0'..='9' => {
                    digits.push(character);
                    after_digit = true;
                }
                '-' if after_digit => after_digit = false,
                _ => return Err(invalid()),
            }
        }
        if !after_digit || !(MIN_DIGITS..=MAX_DIGITS).contains(&digits.len()) {
            return Err(invalid());
        }
        Ok(Self {
            digits: digits.into_boxed_str(),
        })
    }

    /// Returns the full number: digits only, without hyphens.
    ///
    /// Do not put the returned value in a log or an error message.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.digits
    }

    /// The last four digits, which are the part shown in output.
    fn tail(&self) -> &str {
        // The digits are ASCII and there are at least 8 of them, so the tail always exists.
        // If it ever did not, nothing would be shown.
        self.digits
            .len()
            .checked_sub(VISIBLE)
            .and_then(|start| self.digits.get(start..))
            .unwrap_or("")
    }
}

fn invalid() -> Error {
    Error::new(
        ErrorKind::InvalidRequest,
        "account number must be 8 to 20 digits; hyphens are allowed only between digits",
    )
}

impl FromStr for AccountId {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        Self::new(text)
    }
}

impl fmt::Display for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "****{}", self.tail())
    }
}

impl fmt::Debug for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AccountId(****{})", self.tail())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashSet};

    use super::*;

    const FULL: &str = "1234567801";

    #[test]
    fn core_type_40_digits_with_single_hyphens_between_them_are_accepted() {
        for text in ["12345678", "1234567801", "12345678-01", "1234-5678-01"] {
            assert!(AccountId::new(text).is_ok(), "{text}");
        }
        assert!(AccountId::new(&"1".repeat(20)).is_ok());
    }

    #[test]
    fn core_type_40_other_shapes_are_rejected() {
        let too_long = "1".repeat(21);
        for text in [
            "",
            "1234567",
            too_long.as_str(),
            "-1234567801",
            "1234567801-",
            "12345678--01",
            "12345678 01",
            "1234567a01",
            "１２３４５６７８０１",
            "-",
        ] {
            let error = AccountId::new(text).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidRequest, "{text}");
        }
    }

    #[test]
    fn core_type_41_hyphens_do_not_make_a_different_account() {
        let plain = AccountId::new(FULL).unwrap();
        let hyphenated = AccountId::new("12345678-01").unwrap();

        assert_eq!(plain, hyphenated);
        assert_eq!(hyphenated.expose(), FULL);
        let set: HashSet<_> = [plain, hyphenated].into_iter().collect();
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn core_type_42_output_shows_only_the_last_four_digits() {
        let short = AccountId::new("12345678").unwrap();
        let long = AccountId::new("12345678-01").unwrap();

        assert_eq!(long.to_string(), "****7801");
        assert_eq!(format!("{long:?}"), "AccountId(****7801)");
        assert_eq!(format!("{long:#?}"), "AccountId(****7801)");
        // The length of the masked part does not depend on the length of the number.
        assert_eq!(short.to_string(), "****5678");
        assert!(!format!("{long} {long:?}").contains("123456"));
    }

    #[test]
    fn core_type_44_errors_do_not_repeat_the_input() {
        let error = AccountId::new("1234567801x").unwrap_err();

        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("1234567801"), "{shown}");
    }

    #[test]
    fn core_type_45_accounts_can_be_map_keys_and_parsed() {
        let first: AccountId = "12345678-01".parse().unwrap();
        let second: AccountId = "12345678-02".parse().unwrap();

        let ordered: BTreeSet<_> = [second.clone(), first.clone()].into_iter().collect();
        assert_eq!(
            ordered.into_iter().collect::<Vec<_>>(),
            [first.clone(), second]
        );
        assert_eq!(first.clone(), first);
        assert!("x".parse::<AccountId>().is_err());
    }
}
