//! Tests for the decimal types. `core_type_N` in a name points at `CORE-TYPE-N` in the spec.

use super::*;

fn decimal(text: &str) -> Decimal {
    Decimal::from_str_exact(text).unwrap()
}

#[test]
fn core_type_20_values_from_a_broker_are_kept_exactly() {
    // These values come from a measured quote response.
    let average: Price = "178311.97".parse().unwrap();
    let turnover: Amount = "3130572104020".parse().unwrap();
    let rate: Percent = "3.91".parse().unwrap();

    assert_eq!(average.as_decimal(), decimal("178311.97"));
    assert_eq!(turnover.as_decimal(), decimal("3130572104020"));
    assert_eq!(rate.as_decimal(), decimal("3.91"));
    // Values that floating point cannot represent exactly are kept as they are, too.
    let tenth: Price = "0.1".parse().unwrap();
    let fifth: Price = "0.2".parse().unwrap();
    assert_eq!(tenth.as_decimal() + fifth.as_decimal(), decimal("0.3"));
}

#[test]
fn core_type_21_price_and_quantity_accept_zero_up_to_the_limit() {
    let limit = "100000000000000";

    assert_eq!(LIMIT, decimal(limit));
    for text in ["0", "0.00", "-0", "1", "0.0001", limit] {
        assert!(text.parse::<Price>().is_ok(), "{text}");
        assert!(text.parse::<Quantity>().is_ok(), "{text}");
    }
}

#[test]
fn core_type_21_price_and_quantity_reject_negative_and_too_large_values() {
    for text in ["-1", "-0.0001", "100000000000000.0001", "100000000000001"] {
        let price = text.parse::<Price>().unwrap_err();
        let quantity = text.parse::<Quantity>().unwrap_err();

        assert_eq!(price.kind(), ErrorKind::InvalidRequest, "{text}");
        assert_eq!(quantity.kind(), ErrorKind::InvalidRequest, "{text}");
    }
    assert!(Price::new(decimal("-1")).is_err());
    // Negative zero is zero no matter how it is made.
    for zero in [
        Decimal::from_parts(0, 0, 0, true, 0),
        -Decimal::ZERO,
        decimal("-0.1").trunc(),
        decimal("-0.00"),
    ] {
        assert_eq!(Price::new(zero).unwrap(), Price::ZERO, "{zero}");
        assert_eq!(Quantity::new(zero).unwrap(), Quantity::ZERO, "{zero}");
        assert!(!Price::new(zero).unwrap().as_decimal().is_sign_negative());
    }
    assert!(Quantity::try_from(decimal("-1")).is_err());
}

#[test]
fn core_type_22_signed_types_accept_negative_values() {
    let amount: Amount = "-1773503".parse().unwrap();
    let change: PriceChange = "-110".parse().unwrap();
    let rate: Percent = "-51.72".parse().unwrap();

    assert!(amount < Amount::ZERO);
    assert!(change < PriceChange::ZERO);
    assert!(rate < Percent::ZERO);
    assert_eq!(Amount::from(-5_i32), Amount::from(-5_i64));
}

#[test]
fn core_type_23_only_plain_decimal_notation_is_read() {
    let malformed = [
        "", " ", "+1", "1e5", "1E5", "1_000", "1,000", ".5", "5.", ".", "-", "--1", "1.2.3", " 1",
        "1 ", "0x10", "NaN", "inf", "１２", "1\n", "-.5",
    ];

    for text in malformed {
        let error = text.parse::<Amount>().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidRequest, "{text:?}");
        assert!(text.parse::<Price>().is_err(), "{text:?}");
    }
    for text in ["0", "-0", "007", "12.50", "-12.50", "0.000001"] {
        assert!(text.parse::<Amount>().is_ok(), "{text:?}");
    }
}

#[test]
fn core_type_23_errors_do_not_echo_the_input() {
    let input = "12345678-01";

    let error = input.parse::<Price>().unwrap_err();

    assert!(!error.to_string().contains("1234"), "{error}");
    assert!(!format!("{error:?}").contains("1234"), "{error:?}");
}

#[test]
fn core_type_24_too_many_decimal_places_are_rejected_not_rounded() {
    let at_the_limit = format!("0.{}", "1".repeat(28));
    let beyond = format!("0.{}", "1".repeat(29));

    assert!(at_the_limit.parse::<Amount>().is_ok());
    assert!(beyond.parse::<Amount>().is_err());
    assert!("79228162514264337593543950336".parse::<Amount>().is_err());
}

#[test]
fn core_type_26_display_keeps_the_given_decimal_places() {
    for text in ["178311.97", "3.90", "0", "-0.55", "180800"] {
        assert_eq!(text.parse::<Amount>().unwrap().to_string(), text);
    }
    assert_eq!(format!("{:>8}", Price::from(100_u32)), "     100");
}

#[test]
fn core_type_27_comparison_is_by_numeric_value() {
    use std::collections::HashSet;

    let short: Percent = "3.9".parse().unwrap();
    let long: Percent = "3.90".parse().unwrap();
    let set: HashSet<_> = [short, long].into();

    assert_eq!(short, long);
    assert_eq!(set.len(), 1);
    assert!("9".parse::<Price>().unwrap() < "10".parse::<Price>().unwrap());
    assert!("-2".parse::<Amount>().unwrap() < "-1.5".parse::<Amount>().unwrap());
}

#[test]
fn core_type_28_serialized_form_is_a_string() {
    let price: Price = "178311.97".parse().unwrap();

    let json = serde_json::to_string(&price).unwrap();
    let back: Price = serde_json::from_str(&json).unwrap();

    assert_eq!(json, r#""178311.97""#);
    assert_eq!(back, price);
}

#[test]
fn core_type_28_deserializing_accepts_strings_only_and_checks_them() {
    assert!(serde_json::from_str::<Price>("180800").is_err());
    assert!(serde_json::from_str::<Price>("180800.5").is_err());
    assert!(serde_json::from_str::<Price>(r#""-1""#).is_err());
    assert!(serde_json::from_str::<Price>(r#""1e5""#).is_err());
    assert!(serde_json::from_str::<Amount>("null").is_err());
    // A string that contains an escape, and so cannot be borrowed, is read as well.
    let escaped: Amount = serde_json::from_str(r#""-15""#).unwrap();
    assert_eq!(escaped, Amount::from(-15_i32));

    let error = serde_json::from_str::<Price>(r#""12345678-01""#).unwrap_err();
    assert!(!error.to_string().contains("1234"), "{error}");
}

#[test]
fn core_type_29_decimal_round_trips_through_the_conversions() {
    let value = decimal("12.5");

    assert_eq!(Price::new(value).unwrap().as_decimal(), value);
    assert_eq!(Amount::from(value).as_decimal(), value);
    assert_eq!(Amount::new(value).as_decimal(), value);
}

#[test]
fn core_type_30_price_times_quantity_is_an_amount() {
    let price: Price = "180800".parse().unwrap();
    let quantity = Quantity::from(10_u32);

    assert_eq!(price * quantity, Amount::from(1_808_000_i64));
    assert_eq!(quantity * price, Amount::from(1_808_000_i64));
    let fractional: Price = "12.34".parse().unwrap();
    let half: Quantity = "0.5".parse().unwrap();
    assert_eq!((fractional * half).as_decimal(), decimal("6.17"));
}

#[test]
fn core_type_30_the_largest_price_and_quantity_do_not_overflow() {
    let largest_price = Price::new(LIMIT).unwrap();
    let largest_quantity = Quantity::new(LIMIT).unwrap();

    let amount = largest_price * largest_quantity;

    assert_eq!(
        amount.as_decimal(),
        decimal("10000000000000000000000000000")
    );
    assert!(amount.as_decimal() < Decimal::MAX);
}

#[test]
fn core_type_31_price_minus_price_is_a_signed_change() {
    let now: Price = "180800".parse().unwrap();
    let before: Price = "174000".parse().unwrap();

    assert_eq!(now - before, PriceChange::from(6_800_i32));
    assert_eq!(before - now, PriceChange::from(-6_800_i32));
    assert_eq!(now - now, PriceChange::ZERO);
}

#[test]
fn core_type_33_amount_arithmetic_reports_overflow_instead_of_panicking() {
    let largest = Amount::new(Decimal::MAX);
    let one = Amount::from(1_i32);

    assert_eq!(largest.checked_add(one), None);
    assert_eq!(Amount::new(Decimal::MIN).checked_sub(one), None);
    assert_eq!(
        Amount::from(5_i32).checked_sub(Amount::from(8_i32)),
        Some(Amount::from(-3_i32))
    );
}

#[test]
fn core_type_22_signed_types_accept_every_decimal_and_drop_the_sign_of_zero() {
    for value in [Decimal::MAX, Decimal::MIN, decimal("-0.5")] {
        assert_eq!(Amount::new(value).as_decimal(), value);
        assert_eq!(PriceChange::from(value).as_decimal(), value);
        assert_eq!(Percent::new(value).as_decimal(), value);
    }
    let negative_zero = -decimal("0.00");
    assert_eq!(PriceChange::new(negative_zero).to_string(), "0.00");
    assert_eq!(Percent::from(negative_zero).to_string(), "0.00");
    assert_eq!("-0".parse::<PriceChange>().unwrap().to_string(), "0");
}

#[test]
fn core_type_34_quantities_and_prices_have_checked_arithmetic() {
    let ten = Quantity::from(10_u32);
    let three = Quantity::from(3_u32);

    assert_eq!(ten.checked_sub(three), Some(Quantity::from(7_u32)));
    assert_eq!(three.checked_sub(ten), None);
    assert_eq!(ten.checked_add(three), Some(Quantity::from(13_u32)));
    let largest = Quantity::new(LIMIT).unwrap();
    assert_eq!(largest.checked_add(Quantity::from(1_u32)), None);
    assert_eq!(
        Price::from(5_u32).checked_sub(Price::from(5_u32)),
        Some(Price::ZERO)
    );
}

#[test]
fn the_types_are_small_copy_values() {
    fn assert_copy<T: Copy + Send + Sync>() {}
    fn assert_default<T: Default>() {}

    assert_copy::<Price>();
    assert_copy::<Quantity>();
    assert_copy::<Amount>();
    assert_copy::<PriceChange>();
    assert_copy::<Percent>();
    // Zero is a meaningful order price (a market order), so price and quantity have no default.
    assert_default::<Amount>();
    assert_default::<PriceChange>();
    assert_default::<Percent>();
}
