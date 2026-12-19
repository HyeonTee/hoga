//! 계좌번호 (ADR-0011, `docs/spec/core-types.md`).

use std::fmt;
use std::str::FromStr;

use crate::{Error, ErrorKind, Result};

const MIN_DIGITS: usize = 8;
const MAX_DIGITS: usize = 20;
/// 출력에서 보이는 뒤쪽 자릿수.
const VISIBLE: usize = 4;

/// 계좌번호.
///
/// 계좌번호는 개인 금융 정보다. `Debug`와 `Display`는 뒤의 네 자리만 보여서, 로그에서
/// 계좌를 서로 구분할 수는 있지만 전체 번호는 드러나지 않는다. 전체 번호는
/// [`expose`](Self::expose)로만 얻는다.
///
/// 붙임표는 표기일 뿐이라 있든 없든 같은 계좌다.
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
/// 직렬화는 제공하지 않는다 (CORE-TYPE-43). 전체 번호가 설정 파일이나 로그에 실수로
/// 쓰이지 않게 한다.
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
    /// 붙임표를 뺀 숫자.
    digits: Box<str>,
}

impl AccountId {
    /// 계좌번호를 만든다. 붙임표는 숫자 사이에 하나씩 넣을 수 있다.
    ///
    /// 형식만 검사한다. 증권사마다 다른 자릿수는 그 증권사의 기능을 부를 때 검사한다.
    ///
    /// # Errors
    ///
    /// 숫자와 붙임표가 아닌 문자가 있거나, 숫자가 8자보다 적거나 20자보다 많거나,
    /// 붙임표가 맨 앞이나 맨 뒤에 있거나 연달아 있으면 [`ErrorKind::InvalidRequest`].
    /// 오류 메시지에는 받은 값이 들어가지 않는다.
    pub fn new(text: &str) -> Result<Self> {
        let mut digits = String::with_capacity(text.len());
        // 붙임표는 숫자 바로 뒤에만 올 수 있고, 그 뒤에는 숫자가 와야 한다.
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

    /// 전체 번호. 붙임표 없이 숫자만이다. 꺼낸 값을 로그나 오류 메시지에 넣지 않는다.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.digits
    }

    /// 출력에 보이는 뒤의 네 자리.
    fn tail(&self) -> &str {
        // 숫자는 ASCII이고 8자 이상이라 항상 있다. 없으면 아무것도 보이지 않는다.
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
        "계좌번호는 8자 이상 20자 이하의 숫자여야 합니다. 붙임표는 숫자 사이에만 넣을 수 있습니다",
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
        // 가린 부분의 길이는 번호의 길이와 무관하다.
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
