# Kiwoom symbol list

- Status: Draft
- Related ADRs: ADR-0002, ADR-0005, ADR-0010, ADR-0015
- Related specs: [core-types](core-types.md), [kiwoom-http](kiwoom-http.md), [kiwoom-quote](kiwoom-quote.md)
- Broker facts: "Symbol list" in [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-SYMBOL-1, 2, 4, 7~17 |
| Not implemented | The standard code (ISIN), which Kiwoom does not send. Investment caution (투자주의) and the KOSDAQ attention designation (투자주의환기종목). The sector, the size class and the company class. The margin rate. ELWs, warrants, K-OTC and the other lists |

The numbering follows [kis-symbols](kis-symbols.md): a requirement with the same number covers the same subject at both brokers. KIWOOM-SYMBOL-3, 5 and 6 are not used: they are about files that Korea Investment & Securities (KIS) publishes outside its API, and Kiwoom Securities answers through its API. KIWOOM-SYMBOL-12 to 17 have no counterpart there.

## Scope

Covers:

- Listing the symbols of KOSPI, KOSDAQ and KONEX at Kiwoom Securities, with each symbol's name, listing, kind and listing date, its number of listed shares and base price, whether it trades on NXT, and whether trading in it is halted or restricted

Does not cover:

- Looking a symbol up by name. The caller searches the list.
- Keeping the list. Each call asks again; the caller keeps the result.
- Refusing an order for a halted symbol. hoga passes the order on and the broker refuses it.

Following ADR-0002, `ListedSymbol`, `Listing` and `SecurityKind` live in `hoga-kiwoom` for now. They differ from those of `hoga-kis` where the brokers differ: Kiwoom sends no standard code and cannot tell as many kinds apart, and it sends the state of each symbol, which the files of KIS read so far do not.

## Public API

```rust
impl<M: Mode> Kiwoom<M> {
    pub async fn symbols(&self) -> Result<Vec<ListedSymbol>>;
}

#[non_exhaustive]
pub struct ListedSymbol {
    pub symbol: Symbol,
    pub name: String,
    pub listing: Listing,
    pub kind: SecurityKind,
    pub nxt: bool,
    pub listed_on: Date,
    pub shares: Quantity,
    pub base_price: Option<Price>,
    pub halted: bool,
    pub administrative_issue: bool,
    pub warning: Option<TradingWarning>,
}

#[non_exhaustive]
pub enum Listing { Kospi, Kosdaq, Konex }

#[non_exhaustive]
pub enum SecurityKind { Stock, Etf, Etn, Reit, InfrastructureFund, MutualFund, Other }

#[non_exhaustive]
pub enum TradingWarning {
    EtfCaution, Liquidation, Overheated, InvestmentRisk, InvestmentWarning, Other,
}
```

## Requirements

### Requests

- **KIWOOM-SYMBOL-1**: `symbols()` exists on clients of every mode. It is a query: it never places an order. The future is `Send`, and dropping it midway leaves the client usable.
- **KIWOOM-SYMBOL-2**: A call sends `POST /api/dostk/stkinfo` with the API ID `ka10099` three times, one after another, with the body `{"mrkt_tp": "0"}` (KOSPI), then `"10"` (KOSDAQ), then `"50"` (KONEX).
- **KIWOOM-SYMBOL-4**: Each request is a query in the sense of [kiwoom-http](kiwoom-http.md): it is retried by the configured policy and passes through the rate limiter. If any of them fails, the call fails with that error and returns no partial list.
- **KIWOOM-SYMBOL-12**: While a response offers a next page (KIWOOM-HTTP-36), the next page of that market is requested (KIWOOM-HTTP-39). A market that is not finished after 20 requests is a `Decode` error. Every measured answer was a single page.

### Reading

- **KIWOOM-SYMBOL-7**: The rows are the objects of the list `list`. A `list` that is missing or `null` contributes nothing. For each row the following fields are read. A row that is not an object, or a field that is missing or cannot be read as described, makes the call fail (KIWOOM-SYMBOL-10).

  | `ListedSymbol` | Field | How it is read |
  |---|---|---|
  | `symbol` | `code` | A symbol code on the Korean market (CORE-TYPE-1) |
  | `name` | `name` | Stripped of surrounding spaces. Must not be empty |
  | `kind` | `marketCode` | KIWOOM-SYMBOL-8 |
  | `nxt` | `nxtEnable` | `Y` is true and `N` is false. Nothing else is accepted |
  | `listed_on` | `regDay` | `YYYYMMDD`, a day on the calendar (ADR-0015) |
  | `shares` | `listCount` | Digits, with zeros on the left |
  | `base_price` | `lastPrice` | Digits, with zeros on the left (KIWOOM-SYMBOL-13) |
  | `halted`, `administrative_issue` | `auditInfo`, `state` | KIWOOM-SYMBOL-14 |
  | `warning` | `orderWarning` | KIWOOM-SYMBOL-15 |

- **KIWOOM-SYMBOL-8**: `kind` follows `marketCode`: `0`, `10` and `50` are `Stock`, `8` is `Etf`, `60`, `70` and `90` are `Etn`, `6` is `Reit`, `2` is `InfrastructureFund` and `4` is `MutualFund`. Any other code is `Other`.
- **KIWOOM-SYMBOL-9**: The result holds the rows of KOSPI, then KOSDAQ, then KONEX, each in the order Kiwoom sent them, with `listing` set to the request they came from. The KOSPI request also returns the ETFs, ETNs, REITs and funds listed there, so they have the listing `Kospi`.
- **KIWOOM-SYMBOL-10**: A row that cannot be read makes the call fail with a `Decode` error. The error names the market and the field at fault and contains nothing from the row.
- **KIWOOM-SYMBOL-11**: `ListedSymbol` implements `serde::Serialize` as a map whose keys are its field names, in declaration order. `Listing`, `SecurityKind` and `TradingWarning` serialize as the snake_case name of the variant (`kospi`, `infrastructure_fund`, `investment_warning`). Symbols, dates and decimal values take the forms of [core-types](core-types.md).
- **KIWOOM-SYMBOL-13**: `base_price` is the value of `lastPrice`, which Kiwoom documents as the previous close and which equalled the base price of the quote (`Quote::base_price`) when measured. A value of zero is `None`: Kiwoom sends zero for a symbol it has no price for.
- **KIWOOM-SYMBOL-14**: `state` is a list of labels separated by `|`, and `auditInfo` is one label. `halted` is true when `auditInfo` is `거래정지` or `state` has the label `거래정지`. `administrative_issue` is true when `auditInfo` is `관리종목` or `state` has the label `관리종목`. Each of the two fields shows only one of these states for a symbol that is in both, and they do not show the same one, so both are read. Labels hoga does not know are ignored.
- **KIWOOM-SYMBOL-15**: `warning` follows `orderWarning`: `0` is `None`, `1` is `EtfCaution`, `2` is `Liquidation`, `3` is `Overheated`, `4` is `InvestmentRisk` and `5` is `InvestmentWarning`. Any other value is `Other`.
- **KIWOOM-SYMBOL-16**: A field that is not read (`upName`, `upSizeName`, `companyClassName`, `marketName`, `kind` and any field added later) may be missing or have any shape.
- **KIWOOM-SYMBOL-17**: Nothing of the response is written to the log beyond what [kiwoom-http](kiwoom-http.md) writes for every request.

## Errors

| Kind | When |
|---|---|
| `Decode` | A response does not have the expected shape, a row cannot be read, or a market is not finished after 20 requests |
| Others | Whatever the request failed with, as [kiwoom-http](kiwoom-http.md) reports it |

## Edge cases

- **One bad row**: The call returns either the whole list or an error. A list that silently lacked symbols would be worse than a failure.
- **An empty market**: A market with no rows is accepted and contributes nothing. Kiwoom answers a market code it does not know with a `null` list and no error, so an empty answer cannot be told apart from a refusal.
- **New market codes and warnings**: They become `Other`, so a new kind of security does not make the call fail.
- **Symbols on two lists**: No code was seen in two of the three lists. If one were, it would be returned twice, once per listing.
- **Foreign companies and SPACs**: Kiwoom gives them the same market code as other shares, so they are `Stock`.
- **A halted symbol that is also an administrative issue**: Both flags are true.
- **Warnings hidden by a halt**: `warning` comes from its own field and is reported for a halted symbol too.
- **Calling often**: The answer is about 1.5 MB in all. Fetch the list once a day and keep it.

## Open questions

- At what time of day the list changes to the new trading day. At 01:35 KST on 2026-12-23 `lastPrice` was still the base price of the session of 2026-12-22.
- Whether a symbol that is halted and an administrative issue always shows `거래정지` in `auditInfo`. Every such row measured did.
- Whether the live server answers the same. Only the paper server was measured.
- What the undocumented field `kind` (`A`, `Q`) means.
