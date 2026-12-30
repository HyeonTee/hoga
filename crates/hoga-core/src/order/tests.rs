//! Tests for the order types. `core_order_N` in a name points at `CORE-ORDER-N` in
//! `core-order.md`.
//!
//! Each constructor is called with a different value for every argument, so that two arguments
//! of the same type written in the wrong order fail a test.

use std::collections::HashSet;
use std::str::FromStr;

use serde_json::json;

use super::*;

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn price(text: &str) -> Price {
    Price::from_str(text).unwrap()
}

fn quantity(text: &str) -> Quantity {
    Quantity::from_str(text).unwrap()
}

fn placed() -> OrderRef {
    OrderRef::new(samsung(), "0000012345", Routing::Smart).unwrap()
}

fn record() -> OrderRecord {
    OrderRecord::new(
        placed(),
        OrderKind::Amend,
        Some("0000012344".to_owned()),
        Timestamp::from_second(1_800_000_000).unwrap(),
        samsung(),
        Side::Sell,
        quantity("10"),
        Some(price("70100")),
        quantity("4"),
        Some(price("70050")),
        quantity("6"),
    )
    .with_name("삼성전자".to_owned())
}

fn update() -> OrderUpdate {
    OrderUpdate::new(
        "0000012345".to_owned(),
        Some("0000012344".to_owned()),
        OrderKind::Cancel,
        samsung(),
        Side::Buy,
        quantity("10"),
        OrderEvent::Rejected,
    )
    .with_time(Timestamp::from_second(1_800_000_000).unwrap())
}

#[test]
fn core_order_1_an_order_is_finished_with_its_type() {
    let limit = Order::buy(samsung(), quantity("10"))
        .limit(price("70000"))
        .unwrap();
    let market = Order::sell(samsung(), quantity("3")).market().unwrap();

    assert_eq!(limit.symbol(), samsung());
    assert_eq!(limit.side(), Side::Buy);
    assert_eq!(limit.quantity(), quantity("10"));
    assert_eq!(limit.order_type(), OrderType::Limit(price("70000")));
    assert_eq!(market.side(), Side::Sell);
    assert_eq!(market.order_type(), OrderType::Market);
}

#[test]
fn core_order_2_the_quantity_is_a_whole_number_of_at_least_one() {
    for bad in ["0", "0.5", "1.5"] {
        let limit = Order::buy(samsung(), quantity(bad)).limit(price("70000"));
        let market = Order::buy(samsung(), quantity(bad)).market();

        assert_eq!(
            limit.unwrap_err().kind(),
            ErrorKind::InvalidRequest,
            "{bad}"
        );
        assert_eq!(
            market.unwrap_err().kind(),
            ErrorKind::InvalidRequest,
            "{bad}"
        );
    }
    // A whole number written with decimal places is still whole.
    assert!(Order::buy(samsung(), quantity("2.0")).market().is_ok());
}

#[test]
fn core_order_3_a_limit_price_is_above_zero() {
    let error = Order::buy(samsung(), quantity("1"))
        .limit(price("0"))
        .unwrap_err();

    assert_eq!(error.kind(), ErrorKind::InvalidRequest);
}

#[test]
fn core_order_4_an_order_names_no_routing_unless_told_otherwise() {
    let order = Order::buy(samsung(), quantity("1")).market().unwrap();

    assert_eq!(order.routing(), None);
    assert_eq!(
        order.clone().on(Venue::Nxt).routing(),
        Some(Routing::Venue(Venue::Nxt))
    );
    assert_eq!(order.clone().smart().routing(), Some(Routing::Smart));
    assert_eq!(
        order.clone().smart().on(Venue::Krx).routing(),
        Some(Routing::Venue(Venue::Krx))
    );
    assert_ne!(order.clone().on(Venue::Krx), order);
}

#[test]
fn core_order_5_orders_and_order_types_are_plain_values() {
    fn value<T: Clone + std::fmt::Debug + Eq + Send + Sync>() {}
    value::<Order>();
    value::<OrderType>();
    value::<OrderKind>();

    assert_eq!(
        serde_json::to_value(OrderType::Limit(price("70000"))).unwrap(),
        json!({"limit": "70000"})
    );
    assert_eq!(
        serde_json::to_value(OrderType::Market).unwrap(),
        json!("market")
    );
    for (kind, text) in [
        (OrderKind::New, "new"),
        (OrderKind::Amend, "amend"),
        (OrderKind::Cancel, "cancel"),
    ] {
        assert_eq!(serde_json::to_value(kind).unwrap(), json!(text));
    }
}

#[test]
fn core_order_6_a_reference_holds_what_names_the_order() {
    let order = placed();

    assert_eq!(order.symbol(), samsung());
    assert_eq!(order.number(), "0000012345");
    assert_eq!(order.routing(), Routing::Smart);
    assert_eq!(order.branch(), None);

    let order = order.with_branch("00950").unwrap();
    assert_eq!(order.branch(), Some("00950"));
    assert_eq!(order.number(), "0000012345");
}

#[test]
fn core_order_7_a_reference_is_rebuilt_only_from_well_formed_numbers() {
    let too_long = "a".repeat(257);
    for bad in [
        "",
        "12345 ",
        "12 45",
        "١٢٣",
        "주문",
        "12\n45",
        "12\u{7f}",
        too_long.as_str(),
    ] {
        let error = OrderRef::new(samsung(), bad, Routing::default()).unwrap_err();

        assert_eq!(error.kind(), ErrorKind::InvalidRequest, "{bad:?}");
        let shown = format!("{error} {error:?}");
        assert!(bad.is_empty() || !shown.contains(bad), "{shown}");
    }
    for bad in ["", "1234O", "12345 ", "123456789012345678901", "١٢٣", "-1"] {
        let error = placed().with_branch(bad).unwrap_err();

        assert_eq!(error.kind(), ErrorKind::InvalidRequest, "{bad}");
        let shown = format!("{error} {error:?}");
        assert!(bad.is_empty() || !shown.contains(bad), "{shown}");
    }
    // Digits, as KIS and Kiwoom issue them, and an opaque token, as Toss Securities does.
    let opaque = "an-order-id_that-is-not-a-number";
    for good in [
        "1",
        "12345678901234567890",
        opaque,
        "a.b~c=d",
        "a".repeat(256).as_str(),
    ] {
        let order = OrderRef::new(samsung(), good, Routing::default()).unwrap();
        assert_eq!(order.number(), good);
    }
}

#[test]
fn core_order_8_a_reference_is_a_key_that_keeps_numbers_as_given() {
    let padded = placed();
    let bare = OrderRef::new(samsung(), "12345", Routing::Smart).unwrap();
    let elsewhere = OrderRef::new(samsung(), "0000012345", Routing::default()).unwrap();
    let branched = placed().with_branch("00950").unwrap();

    assert_eq!(padded.number(), "0000012345");
    assert_ne!(padded, bare);
    assert_ne!(padded, elsewhere);
    assert_ne!(padded, branched);
    let keys: HashSet<_> = [placed(), placed(), branched].into_iter().collect();
    assert_eq!(keys.len(), 2);
}

#[test]
fn core_order_9_a_reference_serializes_as_its_four_parts() {
    assert_eq!(
        serde_json::to_value(placed()).unwrap(),
        json!({"symbol": "KR:005930", "number": "0000012345", "routing": "smart", "branch": null})
    );
    assert_eq!(
        serde_json::to_value(placed().with_branch("00950").unwrap()).unwrap()["branch"],
        json!("00950")
    );
}

#[test]
fn core_order_10_a_record_holds_each_value_under_its_name() {
    assert_eq!(
        serde_json::to_value(record()).unwrap(),
        json!({
            "order": {
                "symbol": "KR:005930",
                "number": "0000012345",
                "routing": "smart",
                "branch": null,
            },
            "kind": "amend",
            "original": "0000012344",
            "ordered_at": "2027-01-15T08:00:00Z",
            "symbol": "KR:005930",
            "name": "삼성전자",
            "side": "sell",
            "quantity": "10",
            "price": "70100",
            "filled_quantity": "4",
            "average_fill_price": "70050",
            "remaining_quantity": "6",
            "filled_amount": null,
            "canceled_quantity": null,
            "rejected_quantity": null,
        })
    );
}

#[test]
fn core_order_11_what_only_some_brokers_give_of_a_record_is_optional() {
    let record = record()
        .with_filled_amount(Amount::from_str("280200").unwrap())
        .with_canceled_quantity(quantity("2"))
        .with_rejected_quantity(quantity("1"));

    assert_eq!(
        record.filled_amount,
        Some(Amount::from_str("280200").unwrap())
    );
    assert_eq!(record.canceled_quantity, Some(quantity("2")));
    assert_eq!(record.rejected_quantity, Some(quantity("1")));
    assert_eq!(record.remaining_quantity, quantity("6"));
    assert_eq!(record.name.as_deref(), Some("삼성전자"));

    let bare = OrderRecord::new(
        placed(),
        OrderKind::New,
        None,
        Timestamp::from_second(1_800_000_000).unwrap(),
        samsung(),
        Side::Buy,
        quantity("10"),
        None,
        quantity("0"),
        None,
        quantity("10"),
    );
    assert_eq!(bare.name, None);
    assert_eq!(
        (
            bare.filled_amount,
            bare.canceled_quantity,
            bare.rejected_quantity
        ),
        (None, None, None)
    );
}

#[test]
fn core_order_12_an_update_holds_each_value_under_its_name() {
    let update = update();

    assert_eq!(update.order_number, "0000012345");
    assert_eq!(update.original.as_deref(), Some("0000012344"));
    assert_eq!(update.kind, OrderKind::Cancel);
    assert_eq!(update.symbol, samsung());
    assert_eq!(update.side, Side::Buy);
    assert_eq!(update.order_quantity, quantity("10"));
    assert_eq!(
        update.time,
        Some(Timestamp::from_second(1_800_000_000).unwrap())
    );
    assert_eq!(update.event, OrderEvent::Rejected);
    assert_eq!(update.clone(), update);
}

#[test]
fn core_order_13_what_only_some_brokers_give_of_an_update_is_optional() {
    let bare = OrderUpdate::new(
        "0000012345".to_owned(),
        None,
        OrderKind::New,
        samsung(),
        Side::Buy,
        quantity("10"),
        OrderEvent::Rejected,
    );
    assert_eq!(bare.account, None);
    assert_eq!(bare.branch, None);
    assert_eq!(bare.open_quantity, None);
    assert_eq!(bare.filled_quantity, None);
    assert_eq!(bare.time, None);

    let account = AccountId::new("50123456-01").unwrap();
    let full = update()
        .with_account(account.clone())
        .with_branch("00950".to_owned())
        .with_open_quantity(quantity("6"))
        .with_filled_quantity(quantity("4"));

    assert_eq!(full.filled_quantity, Some(quantity("4")));
    assert_eq!(full.account, Some(account));
    assert_eq!(full.branch.as_deref(), Some("00950"));
    assert_eq!(full.open_quantity, Some(quantity("6")));
    // Only the end of the account number is printed.
    let shown = format!("{full:?} {full:#?}");
    assert!(shown.contains("****5601"), "{shown}");
    assert!(!shown.contains("50123456"), "{shown}");
}

#[test]
fn core_order_14_an_event_names_its_variant() {
    let cases = [
        (
            OrderEvent::Accepted {
                quantity: quantity("3"),
                price: Some(price("70000")),
            },
            json!({"accepted": {"quantity": "3", "price": "70000"}}),
        ),
        (
            OrderEvent::Confirmed {
                quantity: quantity("3"),
                price: None,
            },
            json!({"confirmed": {"quantity": "3", "price": null}}),
        ),
        (
            OrderEvent::Filled {
                quantity: quantity("2"),
                price: price("70050"),
            },
            json!({"filled": {"quantity": "2", "price": "70050"}}),
        ),
        (OrderEvent::Rejected, json!("rejected")),
    ];
    for (event, expected) in cases {
        assert_eq!(serde_json::to_value(&event).unwrap(), expected);
    }
}
