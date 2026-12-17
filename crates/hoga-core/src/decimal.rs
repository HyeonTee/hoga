//! 가격, 수량, 금액 (ADR-0005, `docs/spec/core-types.md`).
//!
//! 값은 십진수로 정확히 보관한다. 뜻이 다른 값은 타입이 달라서, 가격을 넣을 자리에
//! 수량을 넣는 코드는 컴파일되지 않는다.

use std::fmt;
use std::ops::{Mul, Sub};
use std::str::FromStr;

use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{Error, ErrorKind, Result};

/// 가격과 수량의 상한인 100조(10의 14제곱). 두 값을 곱해도 `Decimal`의 범위(약 7.9 ×
/// 10의 28제곱)를 넘지 않는다.
const LIMIT: Decimal = Decimal::from_parts(0x107A_4000, 0x5AF3, 0, false, 0);

/// 십진 표기를 읽는다. 부호(`-`), 숫자, 소수점 하나만 받는다 (CORE-TYPE-23).
///
/// `Decimal`의 해석기는 `+`와 자릿수 구분자(`_`)도 받는다. 증권사가 보낸 값이 예상과
/// 다르면 조용히 받아들이지 않고 거부하기 위해 형식을 먼저 확인한다.
fn parse(text: &str) -> Option<Decimal> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = match digits.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (digits, None),
    };
    let all_digits =
        |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !all_digits(whole) || !fraction.is_none_or(all_digits) {
        return None;
    }
    // 소수 자릿수가 너무 많으면 반올림하지 않고 실패한다 (CORE-TYPE-24).
    Decimal::from_str_exact(text).ok()
}

macro_rules! decimal_type {
    (
        $(#[$doc:meta])*
        $name:ident, $what:literal, $check:expr, $rule:literal, from: [$($int:ty),+]
    ) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
        pub struct $name(Decimal);

        impl $name {
            /// 0.
            pub const ZERO: Self = Self(Decimal::ZERO);

            /// 십진수에서 만든다.
            ///
            /// # Errors
            ///
            /// 값이 허용 범위를 벗어나면 [`ErrorKind::InvalidRequest`].
            pub fn new(value: Decimal) -> Result<Self> {
                let check: fn(&Decimal) -> bool = $check;
                if check(&value) {
                    Ok(Self(value))
                } else {
                    Err(Error::new(
                        ErrorKind::InvalidRequest,
                        concat!($what, "의 값이 허용 범위를 벗어났습니다. ", $rule),
                    ))
                }
            }

            /// 값을 십진수로 꺼낸다. hoga가 정의하지 않은 계산에 쓴다.
            #[must_use]
            pub fn as_decimal(&self) -> Decimal {
                self.0
            }
        }

        impl FromStr for $name {
            type Err = Error;

            /// 십진 표기에서 만든다. 부호(`-`), 숫자, 소수점 하나만 받는다.
            ///
            /// 오류 메시지에는 받은 문자열이 들어가지 않는다.
            fn from_str(text: &str) -> Result<Self> {
                let value = parse(text).ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidRequest,
                        concat!($what, "의 표기가 십진수가 아닙니다"),
                    )
                })?;
                Self::new(value)
            }
        }

        impl TryFrom<Decimal> for $name {
            type Error = Error;

            fn try_from(value: Decimal) -> Result<Self> {
                Self::new(value)
            }
        }

        $(
            impl From<$int> for $name {
                fn from(value: $int) -> Self {
                    Self(Decimal::from(value))
                }
            }
        )+

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl Serialize for $name {
            /// JSON 숫자가 아닌 문자열로 내보낸다. 숫자를 부동소수점으로 읽는 도구에서
            /// 값이 바뀌지 않게 하기 위해서다.
            fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
                serializer.collect_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
                struct Visitor;

                impl serde::de::Visitor<'_> for Visitor {
                    type Value = $name;

                    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                        f.write_str(concat!($what, "을(를) 나타내는 십진 문자열"))
                    }

                    fn visit_str<E: serde::de::Error>(self, text: &str) -> std::result::Result<$name, E> {
                        // 받은 값은 오류에 넣지 않는다.
                        text.parse().map_err(|_| E::custom(concat!($what, "의 표기가 올바르지 않습니다")))
                    }
                }

                deserializer.deserialize_str(Visitor)
            }
        }
    };
}

fn in_unsigned_range(value: &Decimal) -> bool {
    // `Decimal`은 0의 부호를 지우므로 음의 0은 여기서 음수가 아니다.
    !value.is_sign_negative() && *value <= LIMIT
}

fn any(_: &Decimal) -> bool {
    true
}

decimal_type! {
    /// 가격. 0 이상 100조 이하다.
    ///
    /// ```
    /// use hoga_core::{Amount, Price, PriceChange, Quantity};
    ///
    /// let price: Price = "180800".parse()?;
    /// let quantity = Quantity::from(10_u32);
    ///
    /// assert_eq!(price * quantity, Amount::from(1_808_000_i64));
    /// assert_eq!(Price::from(100_u32) - price, PriceChange::from(-180_700_i64));
    /// assert!("-1".parse::<Price>().is_err());
    /// # Ok::<(), hoga_core::Error>(())
    /// ```
    ///
    /// 가격과 수량을 더하는 것처럼 뜻이 없는 연산은 컴파일되지 않는다.
    ///
    /// ```compile_fail
    /// use hoga_core::{Price, Quantity};
    ///
    /// let wrong = Price::from(100_u32) + Quantity::from(1_u32);
    /// ```
    ///
    /// 부동소수점에서는 만들 수 없다.
    ///
    /// ```compile_fail
    /// use hoga_core::Price;
    ///
    /// let price = Price::from(180800.0_f64);
    /// ```
    Price, "가격", in_unsigned_range, "0 이상 100조 이하여야 합니다", from: [u32]
}

decimal_type! {
    /// 수량. 0 이상 100조 이하다.
    ///
    /// ```
    /// use hoga_core::Quantity;
    ///
    /// let volume: Quantity = "17556721".parse()?;
    /// assert!(volume > Quantity::from(1_u32));
    /// # Ok::<(), hoga_core::Error>(())
    /// ```
    Quantity, "수량", in_unsigned_range, "0 이상 100조 이하여야 합니다", from: [u32]
}

decimal_type! {
    /// 금액. 손익처럼 음수가 될 수 있다.
    ///
    /// ```
    /// use hoga_core::Amount;
    ///
    /// let profit = Amount::from(-1_500_i64);
    /// let total = profit.checked_add(Amount::from(2_000_i64));
    /// assert_eq!(total, Some(Amount::from(500_i64)));
    /// ```
    Amount, "금액", any, "", from: [i32, i64, u32]
}

decimal_type! {
    /// 두 가격의 차. 전일 대비처럼 음수가 될 수 있다.
    ///
    /// ```
    /// use hoga_core::PriceChange;
    ///
    /// let change: PriceChange = "-110".parse()?;
    /// assert!(change < PriceChange::ZERO);
    /// # Ok::<(), hoga_core::Error>(())
    /// ```
    PriceChange, "가격 차이", any, "", from: [i32, i64, u32]
}

decimal_type! {
    /// 백분율. `3.91`은 3.91%이며 0.0391이 아니다.
    ///
    /// ```
    /// use hoga_core::Percent;
    ///
    /// let rate: Percent = "-0.55".parse()?;
    /// assert_eq!(rate.to_string(), "-0.55");
    /// # Ok::<(), hoga_core::Error>(())
    /// ```
    Percent, "백분율", any, "", from: [i32, i64, u32]
}

impl Mul<Quantity> for Price {
    type Output = Amount;

    fn mul(self, quantity: Quantity) -> Amount {
        // 두 값이 100조 이하라 넘치지 않는다. 넘친다면 불변식이 깨진 것이며, 그때도
        // 패닉하지 않는다.
        Amount(self.0.checked_mul(quantity.0).unwrap_or(Decimal::MAX))
    }
}

impl Mul<Price> for Quantity {
    type Output = Amount;

    fn mul(self, price: Price) -> Amount {
        price * self
    }
}

impl Sub for Price {
    type Output = PriceChange;

    fn sub(self, other: Self) -> PriceChange {
        PriceChange(self.0.checked_sub(other.0).unwrap_or(Decimal::MIN))
    }
}

impl Amount {
    /// 두 금액을 더한다. 표현할 수 있는 범위를 넘으면 `None`이다.
    #[must_use]
    pub fn checked_add(self, other: Self) -> Option<Self> {
        self.0.checked_add(other.0).map(Self)
    }

    /// 금액을 뺀다. 표현할 수 있는 범위를 넘으면 `None`이다.
    #[must_use]
    pub fn checked_sub(self, other: Self) -> Option<Self> {
        self.0.checked_sub(other.0).map(Self)
    }
}

#[cfg(test)]
mod tests;
