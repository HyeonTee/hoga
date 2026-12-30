//! Reading the values of a response.
//!
//! Toss Securities sends prices and quantities as strings in decimal notation. A value that
//! is not what hoga expects is a `Decode` error that names the field and never holds the
//! value.

use std::str::FromStr;

use hoga_core::rust_decimal::Decimal;
use hoga_core::{Amount, Error, ErrorKind, Market, Percent, Price, Quantity, Result, Symbol};
use serde_json::Value;

/// The response a field belongs to, named in errors.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fields(pub(crate) &'static str);

impl Fields {
    /// The error for a field that is missing or cannot be read.
    pub(crate) fn unreadable(self, field: &'static str) -> Error {
        Error::new(
            ErrorKind::Decode,
            format!("{} response: cannot read {field}", self.0),
        )
    }

    /// A price in won: a string in decimal notation that is a whole number greater than
    /// zero.
    pub(crate) fn won(self, field: &'static str, value: Option<&Value>) -> Result<Price> {
        value
            .and_then(Value::as_str)
            .and_then(decimal)
            .filter(|number| number.is_integer() && !number.is_zero())
            .and_then(|number| Price::new(number).ok())
            .ok_or_else(|| self.unreadable(field))
    }

    /// A number of shares: a string in decimal notation that is a whole number, zero included.
    pub(crate) fn shares(self, field: &'static str, value: Option<&Value>) -> Result<Quantity> {
        value
            .and_then(Value::as_str)
            .and_then(decimal)
            .filter(Decimal::is_integer)
            .and_then(|number| Quantity::new(number).ok())
            .ok_or_else(|| self.unreadable(field))
    }

    /// A price that need not be a whole number of won, such as an average purchase price: a
    /// string in decimal notation that is not negative.
    pub(crate) fn price(self, field: &'static str, value: Option<&Value>) -> Result<Price> {
        value
            .and_then(Value::as_str)
            .and_then(decimal)
            .and_then(|number| Price::new(number).ok())
            .ok_or_else(|| self.unreadable(field))
    }

    /// An amount of money, which can be negative.
    pub(crate) fn amount(self, field: &'static str, value: Option<&Value>) -> Result<Amount> {
        value
            .and_then(Value::as_str)
            .and_then(signed)
            .map(Amount::new)
            .ok_or_else(|| self.unreadable(field))
    }

    /// A rate the broker writes as a ratio (`0.1077`), as a percentage (`10.77`). The
    /// arithmetic is decimal.
    pub(crate) fn ratio(self, field: &'static str, value: Option<&Value>) -> Result<Percent> {
        value
            .and_then(Value::as_str)
            .and_then(signed)
            .and_then(|ratio| ratio.checked_mul(Decimal::ONE_HUNDRED))
            .map(|percent| Percent::new(percent.normalize()))
            .ok_or_else(|| self.unreadable(field))
    }

    /// Checks that the currency of an element is the won. Korean symbols are priced in it.
    pub(crate) fn expect_won(self, value: Option<&Value>) -> Result<()> {
        match value.and_then(Value::as_str) {
            Some("KRW") => Ok(()),
            Some(_) | None => Err(self.unreadable("currency")),
        }
    }
}

/// A number in plain decimal notation: digits, and optionally a point followed by digits.
/// No sign, exponent or space.
pub(crate) fn decimal(text: &str) -> Option<Decimal> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    (digits(whole) && digits(fraction))
        .then(|| Decimal::from_str(text).ok())
        .flatten()
}

/// A number in plain decimal notation that may start with a minus sign.
pub(crate) fn signed(text: &str) -> Option<Decimal> {
    match text.strip_prefix('-') {
        Some(rest) => decimal(rest).map(|number| -number),
        None => decimal(text),
    }
}

/// The code of a Korean symbol, as the queries take it. Symbols of other markets are refused
/// before anything is sent (ADR-0022).
pub(crate) fn korean_code(symbol: &Symbol) -> Result<&str> {
    // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
    match symbol.market() {
        Market::Kr => Ok(symbol.code()),
        _ => Err(Error::new(
            ErrorKind::Unsupported,
            "hoga-toss supports only symbols on the Korean market",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIELDS: Fields = Fields("test");

    fn won(text: &str) -> Result<Price> {
        FIELDS.won("lastPrice", Some(&Value::String(text.to_owned())))
    }

    #[test]
    fn amounts_and_rates_can_be_negative() {
        let text = |text: &str| Value::String(text.to_owned());

        assert_eq!(
            FIELDS.amount("amount", Some(&text("-700000"))).unwrap(),
            Amount::new(Decimal::from(-700_000))
        );
        assert_eq!(
            FIELDS.ratio("rate", Some(&text("0.1077"))).unwrap(),
            Percent::new("10.77".parse().unwrap())
        );
        assert_eq!(
            FIELDS.ratio("rate", Some(&text("-0.05"))).unwrap(),
            Percent::new(Decimal::from(-5))
        );
        assert_eq!(
            FIELDS
                .price("averagePurchasePrice", Some(&text("65000.5")))
                .unwrap(),
            Price::new("65000.5".parse().unwrap()).unwrap()
        );
        for bad in ["", "-", "--1", "+1", "1e3", "- 1", "NaN"] {
            assert!(FIELDS.amount("amount", Some(&text(bad))).is_err(), "{bad}");
            assert!(FIELDS.ratio("rate", Some(&text(bad))).is_err(), "{bad}");
        }
        assert!(FIELDS.price("price", Some(&text("-1"))).is_err());
        assert!(
            FIELDS
                .amount("amount", Some(&serde_json::json!(1)))
                .is_err()
        );
        assert!(FIELDS.amount("amount", None).is_err());
    }

    #[test]
    fn a_price_is_a_whole_number_of_won_above_zero() {
        assert_eq!(won("72000").unwrap(), Price::from(72_000_u32));
        assert_eq!(won("72000.00").unwrap(), Price::from(72_000_u32));
        assert_eq!(won("1").unwrap(), Price::from(1_u32));

        for bad in [
            "", "0", "0.0", "-1", "+1", "72000.5", "1e3", " 1", "1 ", "1,000", "abc", ".5", "5.",
            "９",
        ] {
            let error = won(bad).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Decode, "{bad}");
            assert!(error.to_string().contains("lastPrice"));
            if bad.len() > 2 {
                assert!(!error.to_string().contains(bad), "{bad}");
            }
        }
        // A number is not a string in decimal notation.
        let number = serde_json::json!(72000);
        assert!(FIELDS.won("lastPrice", Some(&number)).is_err());
        assert!(FIELDS.won("lastPrice", Some(&Value::Null)).is_err());
        assert!(FIELDS.won("lastPrice", None).is_err());
    }

    #[test]
    fn a_quantity_is_a_whole_number_of_shares() {
        let shares = |text: &str| FIELDS.shares("volume", Some(&Value::String(text.to_owned())));

        assert_eq!(shares("8500").unwrap(), Quantity::from(8_500_u32));
        assert_eq!(shares("0").unwrap(), Quantity::from(0_u32));
        for bad in ["", "-1", "0.5", "1e3", "abc"] {
            let error = shares(bad).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Decode, "{bad}");
            assert!(error.to_string().contains("volume"));
        }
        assert!(
            FIELDS
                .shares("volume", Some(&serde_json::json!(8500)))
                .is_err()
        );
        assert!(FIELDS.shares("volume", None).is_err());
    }

    #[test]
    fn only_the_won_is_accepted_as_a_currency() {
        assert!(FIELDS.expect_won(Some(&serde_json::json!("KRW"))).is_ok());
        for bad in [serde_json::json!("USD"), serde_json::json!(1), Value::Null] {
            assert_eq!(
                FIELDS.expect_won(Some(&bad)).unwrap_err().kind(),
                ErrorKind::Decode
            );
        }
        assert!(FIELDS.expect_won(None).is_err());
    }
}
