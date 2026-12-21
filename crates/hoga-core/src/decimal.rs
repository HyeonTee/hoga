//! Prices, quantities and amounts (ADR-0005, `docs/spec/core-types.md`).
//!
//! Values are stored exactly, as decimals. Values with different meanings have different
//! types, so code that passes a quantity where a price is expected does not compile.

use std::fmt;
use std::ops::{Mul, Sub};
use std::str::FromStr;

use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{Error, ErrorKind, Result};

/// The upper bound for prices and quantities: 100 trillion (10^14). The product of two such
/// values stays within the range of `Decimal` (about 7.9 × 10^28).
const LIMIT: Decimal = Decimal::from_parts(0x107A_4000, 0x5AF3, 0, false, 0);

/// Parses decimal notation. Only a sign (`-`), digits and a single decimal point are
/// accepted (CORE-TYPE-23).
///
/// The `Decimal` parser also accepts `+` and digit separators (`_`). The format is checked
/// first so that a value from a broker that differs from what is expected is rejected and
/// not silently accepted.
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
    // Too many fractional digits is a failure, not a reason to round (CORE-TYPE-24).
    Decimal::from_str_exact(text).ok()
}

/// Clears the sign of zero. The number of fractional digits is kept (`-0.00` becomes `0.00`).
fn normalize(mut value: Decimal) -> Decimal {
    if value.is_zero() {
        value.set_sign_positive(true);
    }
    value
}

/// The part shared by all five types.
macro_rules! decimal_common {
    ($name:ident, $what:literal) => {
        impl $name {
            /// Zero.
            pub const ZERO: Self = Self(Decimal::ZERO);

            /// Returns the value as a decimal, for calculations hoga does not define.
            #[must_use]
            pub fn as_decimal(&self) -> Decimal {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl Serialize for $name {
            /// Serializes as a string, not a JSON number, so that tools which read numbers
            /// as floating point do not change the value.
            fn serialize<S: Serializer>(
                &self,
                serializer: S,
            ) -> std::result::Result<S::Ok, S::Error> {
                serializer.collect_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(
                deserializer: D,
            ) -> std::result::Result<Self, D::Error> {
                struct Visitor;

                impl serde::de::Visitor<'_> for Visitor {
                    type Value = $name;

                    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                        f.write_str(concat!($what, " as a decimal string"))
                    }

                    fn visit_str<E: serde::de::Error>(
                        self,
                        text: &str,
                    ) -> std::result::Result<$name, E> {
                        // The input is not put in the error.
                        text.parse()
                            .map_err(|_| E::custom(concat!($what, " has an invalid format")))
                    }
                }

                deserializer.deserialize_str(Visitor)
            }
        }
    };
}

fn not_decimal(what: &'static str) -> Error {
    Error::new(
        ErrorKind::InvalidRequest,
        format!("{what} is not a decimal number"),
    )
}

/// A type that accepts only values from 0 to 100 trillion. The range is checked on
/// construction, so construction can fail.
macro_rules! bounded_decimal {
    (
        $(#[$doc:meta])*
        $name:ident, $what:literal, from: [$($int:ty),+]
    ) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(Decimal);

        impl $name {
            /// Creates a value from a decimal. It must be from 0 to 100 trillion.
            ///
            /// # Errors
            ///
            /// Returns [`ErrorKind::InvalidRequest`] if the value is out of range.
            pub fn new(value: Decimal) -> Result<Self> {
                let value = normalize(value);
                if value.is_sign_negative() || value > LIMIT {
                    return Err(Error::new(
                        ErrorKind::InvalidRequest,
                        concat!($what, " is out of range; it must be from 0 to 100 trillion"),
                    ));
                }
                Ok(Self(value))
            }

            /// Adds two values. Returns `None` if the sum exceeds 100 trillion.
            #[must_use]
            pub fn checked_add(self, other: Self) -> Option<Self> {
                self.0.checked_add(other.0).and_then(|sum| Self::new(sum).ok())
            }

            /// Subtracts a value. Returns `None` if the result is negative.
            #[must_use]
            pub fn checked_sub(self, other: Self) -> Option<Self> {
                self.0.checked_sub(other.0).and_then(|difference| Self::new(difference).ok())
            }
        }

        impl FromStr for $name {
            type Err = Error;

            /// Parses decimal notation. Only a sign (`-`), digits and a single decimal point
            /// are accepted.
            ///
            /// The error message does not contain the input.
            fn from_str(text: &str) -> Result<Self> {
                Self::new(parse(text).ok_or_else(|| not_decimal($what))?)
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
                    // Every value of this integer type is within the range.
                    Self(Decimal::from(value))
                }
            }
        )+

        decimal_common!($name, $what);
    };
}

/// A type that accepts negative values. Every decimal is valid, so construction cannot fail.
macro_rules! signed_decimal {
    (
        $(#[$doc:meta])*
        $name:ident, $what:literal, from: [$($int:ty),+]
    ) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
        pub struct $name(Decimal);

        impl $name {
            /// Creates a value from a decimal. Every value is accepted.
            #[must_use]
            pub fn new(value: Decimal) -> Self {
                Self(normalize(value))
            }
        }

        impl FromStr for $name {
            type Err = Error;

            /// Parses decimal notation. Only a sign (`-`), digits and a single decimal point
            /// are accepted.
            ///
            /// The error message does not contain the input.
            fn from_str(text: &str) -> Result<Self> {
                Ok(Self::new(parse(text).ok_or_else(|| not_decimal($what))?))
            }
        }

        impl From<Decimal> for $name {
            fn from(value: Decimal) -> Self {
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

        decimal_common!($name, $what);
    };
}

bounded_decimal! {
    /// A price, from 0 to 100 trillion.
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
    /// Operations that have no meaning, such as adding a price and a quantity, do not compile
    /// (CORE-TYPE-32).
    ///
    /// ```compile_fail
    /// use hoga_core::{Price, Quantity};
    ///
    /// let wrong = Price::from(100_u32) + Quantity::from(1_u32);
    /// ```
    ///
    /// A price cannot be created from a floating-point number (CORE-TYPE-25).
    ///
    /// ```compile_fail
    /// use hoga_core::Price;
    ///
    /// let price = Price::from(180800.0_f64);
    /// ```
    Price, "price", from: [u32]
}

bounded_decimal! {
    /// A quantity, from 0 to 100 trillion.
    ///
    /// ```
    /// use hoga_core::Quantity;
    ///
    /// let volume: Quantity = "17556721".parse()?;
    /// assert!(volume > Quantity::from(1_u32));
    /// # Ok::<(), hoga_core::Error>(())
    /// ```
    Quantity, "quantity", from: [u32]
}

signed_decimal! {
    /// An amount of money. It can be negative, as a profit and loss can.
    ///
    /// ```
    /// use hoga_core::Amount;
    ///
    /// let profit = Amount::from(-1_500_i64);
    /// let total = profit.checked_add(Amount::from(2_000_i64));
    /// assert_eq!(total, Some(Amount::from(500_i64)));
    /// ```
    Amount, "amount", from: [i32, i64, u32]
}

signed_decimal! {
    /// The difference between two prices. It can be negative, as a change from the previous
    /// close can.
    ///
    /// ```
    /// use hoga_core::PriceChange;
    ///
    /// let change: PriceChange = "-110".parse()?;
    /// assert!(change < PriceChange::ZERO);
    /// # Ok::<(), hoga_core::Error>(())
    /// ```
    PriceChange, "price change", from: [i32, i64, u32]
}

signed_decimal! {
    /// A percentage. `3.91` means 3.91%, not 0.0391.
    ///
    /// ```
    /// use hoga_core::Percent;
    ///
    /// let rate: Percent = "-0.55".parse()?;
    /// assert_eq!(rate.to_string(), "-0.55");
    /// # Ok::<(), hoga_core::Error>(())
    /// ```
    Percent, "percentage", from: [i32, i64, u32]
}

impl Mul<Quantity> for Price {
    type Output = Amount;

    /// Both values are at most 100 trillion, so the product does not overflow. If the product
    /// has more than 28 significant digits, it is rounded at the last digit (CORE-TYPE-30).
    fn mul(self, quantity: Quantity) -> Amount {
        // The range makes `None` impossible, but even if it happened this would not panic.
        Amount::new(self.0.checked_mul(quantity.0).unwrap_or(Decimal::MAX))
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
        // Both values are from 0 to 100 trillion, so the difference does not overflow.
        PriceChange::new(self.0.checked_sub(other.0).unwrap_or(Decimal::MIN))
    }
}

impl Amount {
    /// Adds two amounts. Returns `None` if the sum is outside the representable range.
    #[must_use]
    pub fn checked_add(self, other: Self) -> Option<Self> {
        self.0.checked_add(other.0).map(Self::new)
    }

    /// Subtracts an amount. Returns `None` if the result is outside the representable range.
    #[must_use]
    pub fn checked_sub(self, other: Self) -> Option<Self> {
        self.0.checked_sub(other.0).map(Self::new)
    }
}

#[cfg(test)]
mod tests;
