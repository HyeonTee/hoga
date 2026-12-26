//! Tests for the symbol list types. `core_symbol_N` in a name points at `CORE-SYMBOL-N` in
//! `core-symbols.md`.

use std::str::FromStr;

use jiff::civil::date;
use serde_json::json;

use super::*;

fn listed() -> ListedSymbol {
    ListedSymbol::new(
        Symbol::kr("005930").unwrap(),
        "삼성전자".to_owned(),
        Listing::Kospi,
        SecurityKind::Stock,
        true,
    )
}

fn state() -> SymbolState {
    SymbolState::new(true, false, Some(TradingWarning::InvestmentWarning))
}

#[test]
fn core_symbol_1_a_listed_symbol_holds_each_value_under_its_name() {
    assert_eq!(
        serde_json::to_value(listed()).unwrap(),
        json!({
            "symbol": "KR:005930",
            "name": "삼성전자",
            "listing": "kospi",
            "kind": "stock",
            "nxt": true,
            "isin": null,
            "listed_on": null,
            "shares": null,
            "base_price": null,
            "state": null,
        })
    );
    let keys: Vec<String> = serde_json::to_string(&listed())
        .unwrap()
        .split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .filter(|part| {
            [
                "symbol",
                "name",
                "listing",
                "kind",
                "nxt",
                "isin",
                "listed_on",
                "shares",
                "base_price",
                "state",
            ]
            .contains(&part.as_str())
        })
        .collect();
    assert_eq!(
        keys,
        [
            "symbol",
            "name",
            "listing",
            "kind",
            "nxt",
            "isin",
            "listed_on",
            "shares",
            "base_price",
            "state"
        ]
    );
}

#[test]
fn core_symbol_2_what_only_some_brokers_give_starts_absent_and_is_set_by_name() {
    let bare = listed();
    assert_eq!(bare.isin, None);
    assert_eq!(bare.listed_on, None);
    assert_eq!(bare.shares, None);
    assert_eq!(bare.base_price, None);
    assert_eq!(bare.state, None);

    let full = listed()
        .with_isin("KR7005930003".to_owned())
        .with_listed_on(date(1975, 6, 11))
        .with_shares(Quantity::from_str("5846278608").unwrap())
        .with_base_price(Price::from_str("185600").unwrap())
        .with_state(state());
    assert_eq!(
        serde_json::to_value(&full).unwrap(),
        json!({
            "symbol": "KR:005930",
            "name": "삼성전자",
            "listing": "kospi",
            "kind": "stock",
            "nxt": true,
            "isin": "KR7005930003",
            "listed_on": "1975-06-11",
            "shares": "5846278608",
            "base_price": "185600",
            "state": {
                "halted": true,
                "administrative_issue": false,
                "warning": "investment_warning",
            },
        })
    );
}

#[test]
fn core_symbol_3_a_state_holds_each_value_under_its_name() {
    let state = SymbolState::new(false, true, None);
    assert!(!state.halted);
    assert!(state.administrative_issue);
    assert_eq!(state.warning, None);
    assert_eq!(
        serde_json::to_value(state).unwrap(),
        json!({"halted": false, "administrative_issue": true, "warning": null})
    );
}

#[test]
fn core_symbol_4_the_enums_serialize_by_their_snake_case_name() {
    let text = |value: serde_json::Value| value.as_str().unwrap().to_owned();
    let listings = [Listing::Kospi, Listing::Kosdaq, Listing::Konex];
    assert_eq!(
        listings.map(|listing| text(serde_json::to_value(listing).unwrap())),
        ["kospi", "kosdaq", "konex"]
    );
    let kinds = [
        SecurityKind::Stock,
        SecurityKind::Etf,
        SecurityKind::Etn,
        SecurityKind::Reit,
        SecurityKind::InfrastructureFund,
        SecurityKind::MutualFund,
        SecurityKind::BeneficiaryCertificate,
        SecurityKind::Warrant,
        SecurityKind::DepositaryReceipt,
        SecurityKind::ForeignStock,
        SecurityKind::Other,
    ];
    assert_eq!(
        kinds.map(|kind| text(serde_json::to_value(kind).unwrap())),
        [
            "stock",
            "etf",
            "etn",
            "reit",
            "infrastructure_fund",
            "mutual_fund",
            "beneficiary_certificate",
            "warrant",
            "depositary_receipt",
            "foreign_stock",
            "other"
        ]
    );
    let warnings = [
        TradingWarning::EtfCaution,
        TradingWarning::Liquidation,
        TradingWarning::Overheated,
        TradingWarning::InvestmentRisk,
        TradingWarning::InvestmentWarning,
        TradingWarning::Other,
    ];
    assert_eq!(
        warnings.map(|warning| text(serde_json::to_value(warning).unwrap())),
        [
            "etf_caution",
            "liquidation",
            "overheated",
            "investment_risk",
            "investment_warning",
            "other"
        ]
    );
}

#[test]
fn core_symbol_5_the_types_can_be_compared_cloned_and_sent() {
    fn plain<T: Clone + std::fmt::Debug + PartialEq + Eq + Send + Sync + serde::Serialize>() {}
    fn key<T: Copy + std::hash::Hash>() {}

    plain::<ListedSymbol>();
    plain::<SymbolState>();
    plain::<Listing>();
    plain::<SecurityKind>();
    plain::<TradingWarning>();
    key::<SymbolState>();
    key::<Listing>();
    key::<SecurityKind>();
    key::<TradingWarning>();
    assert_eq!(listed().with_state(state()), listed().with_state(state()));
    assert_ne!(listed().with_state(state()), listed());
}
