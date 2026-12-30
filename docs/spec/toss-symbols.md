# Toss symbol list

- Status: Draft
- Related ADRs: ADR-0003, ADR-0010, ADR-0018, ADR-0022
- Related specs: [core-symbols](core-symbols.md), [toss-http](toss-http.md)
- Broker facts: [docs/brokers/toss.md](../brokers/toss.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | TOSS-SYMBOL-1~16 |

The numbering is this spec's own.

## Scope

Covers the list of symbols listed on KOSPI and KOSDAQ that Toss Securities trades. It does not cover US markets, the market `KR_ETC`, symbols that are scheduled or delisted, or the warnings of a symbol.

Toss Securities has two queries. The list of a market gives the code, the name, the type and the ISIN. The details of up to 200 symbols give, among other things, whether a symbol trades on NXT, when it was listed and how many shares it has. `ListedSymbol::nxt` is not optional, so `symbols` reads both (ADR-0022).

## Public API

```rust
impl<M: LiveMode> Toss<M> {
    /// Every active symbol on KOSPI and KOSDAQ that Toss Securities trades.
    pub async fn symbols(&self) -> Result<Vec<ListedSymbol>>;
}
```

## Requirements

### Requests

- **TOSS-SYMBOL-1**: `symbols` is available in both modes. It is a query. Its future is `Send`.
- **TOSS-SYMBOL-2**: A call first sends `GET /api/v1/stocks/all?market=KOSPI` and then the same with `market=KOSDAQ`, in the group `STOCK_ALL`, without the other filters, so that the server's default (`ACTIVE`) applies.
- **TOSS-SYMBOL-3**: It then sends `GET /api/v1/stocks?symbols=<codes>` in the group `STOCK` for the symbols of both lists, 200 codes a request, in the order of the lists.
- **TOSS-SYMBOL-4**: Each request is retried by the configured policy and passes through the rate limiter. If any of them fails, the call fails with that error and returns no partial list.

### Reading the responses

- **TOSS-SYMBOL-5**: From an element of a market's list `symbol` is read; from the details of the same symbol `name`, `isinCode`, `securityType`, `market`, `listDate`, `sharesOutstanding` and `koreanMarketDetail.nxtSupported`.
- **TOSS-SYMBOL-6**: `listing` follows `market` of the details: `KOSPI` is `Kospi` and `KOSDAQ` is `Kosdaq`. Any other value is a `Decode` error; the symbol was listed under one of the two.
- **TOSS-SYMBOL-7**: `kind` follows `securityType`: `STOCK` is `Stock`, `ETF` and `FOREIGN_ETF` are `Etf`, `ETN` is `Etn`, `REIT` is `Reit`, `INFRASTRUCTURE_FUND` is `InfrastructureFund`, `FOREIGN_STOCK` is `ForeignStock`, `DEPOSITARY_RECEIPT` is `DepositaryReceipt` and `STOCK_WARRANTS` is `Warrant`. Any other value is `Other`; the broker says its enumerations may grow.
- **TOSS-SYMBOL-8**: `nxt` is `nxtSupported`. Details without `koreanMarketDetail` are a `Decode` error.
- **TOSS-SYMBOL-9**: `isin` is `isinCode`, `listed_on` is `listDate`, written as `YYYY-MM-DD` (`None` when `null`) and `shares` is `sharesOutstanding`. `base_price` is `None`.
- **TOSS-SYMBOL-10**: `state` is `None`. The details say whether trading is suspended on KRX and whether the symbol is in liquidation trading, but not whether it is an administrative issue or carries a warning, and a `SymbolState` claims all of them.
- **TOSS-SYMBOL-11**: The result holds the symbols of KOSPI, then KOSDAQ, each in the order of its list.
- **TOSS-SYMBOL-12**: A symbol of a list whose details are missing from the response is left out of the result, and the number left out is recorded as a `tracing` warning. A list can change between the two queries.
- **TOSS-SYMBOL-13**: A code that `Symbol::kr` does not accept, a name that is empty, or a field of TOSS-SYMBOL-5 that is missing or of the wrong shape, makes the call fail with a `Decode` error. The error names the market and the field and contains nothing from the element.
- **TOSS-SYMBOL-14**: Fields that are not read may be missing or have any shape.
- **TOSS-SYMBOL-15**: Nothing of the responses is written to the log beyond what [toss-http](toss-http.md) writes for every request.
- **TOSS-SYMBOL-16**: A symbol that appears in both lists is returned once, at its first position.

## Errors

| Situation | Classification |
|---|---|
| An element that cannot be read | `Decode` |
| Anything else | Classification from [toss-http](toss-http.md) |

## Edge cases

- **Duration**: About 2,700 symbols make 14 detail requests after the two lists. At the default intervals the call takes about four seconds: one second between the two lists and 200 ms between detail requests. The broker recommends reading the list once a day.
- **Only what Toss Securities trades**: The list can be shorter than the exchange's.
- **KONEX**: Whether `KR_ETC` holds KONEX symbols is not documented, so it is not read, and no symbol has `Listing::Konex`.
- **Suspended symbols**: They are in the list. `state` does not say so (TOSS-SYMBOL-10); the details can be read with a raw call.

## Verification

A fake server tests the requests, the batching and the decoding of the responses.

## Open questions

- (Answered on 2026-12-30: `KR_ETC` answered with an empty list.)
- Whether to offer the suspension flags through a method of `Toss`, or to make the parts of `SymbolState` optional.
