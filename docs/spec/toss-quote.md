# Toss quote

- Status: Draft
- Related ADRs: ADR-0003, ADR-0004, ADR-0010, ADR-0022
- Related specs: [core-market](core-market.md), [core-support](core-support.md), [toss-http](toss-http.md)
- Broker facts: [docs/brokers/toss.md](../brokers/toss.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | TOSS-QUOTE-1~16 |

The numbering is this spec's own.

## Scope

Covers:

- The last price of one symbol (`quote`, `quote_on`) and of up to 200 symbols in one call (`quotes`)
- The price limits of a symbol (`price_limits`)

Does not cover:

- The open, high, low and volume of the day, which are on the daily candle ([toss-candle](toss-candle.md)).
- The base price and the change of a symbol. Toss Securities does not offer them per symbol.
- US symbols (ADR-0022).

The price query of Toss Securities returns the last price and its time and nothing else, so most fields of the common `Quote` are `None` here (ADR-0022). Korean prices are the consolidated feed of KRX and NXT; there is no way to ask for one venue.

## Public API

```rust
impl<M: LiveMode> Toss<M> {
    /// The last price on the consolidated feed.
    pub async fn quote(&self, symbol: Symbol) -> Result<Quote>;
    /// The same, naming the source. Only `QuoteSource::Consolidated` is supported.
    pub async fn quote_on(&self, symbol: Symbol, source: impl Into<QuoteSource>) -> Result<Quote>;
    /// The last prices of up to 200 symbols in one request, in the order asked.
    pub async fn quotes(&self, symbols: &[Symbol]) -> Result<Vec<Quote>>;
    /// Today's upper and lower price limits.
    pub async fn price_limits(&self, symbol: Symbol) -> Result<PriceLimits>;
}

#[non_exhaustive]
pub struct PriceLimits {
    pub symbol: Symbol,
    pub upper: Price,
    pub lower: Price,
}
```

## Requirements

### Requests

- **TOSS-QUOTE-1**: The four methods are available in both modes. Their futures are `Send`, and dropping one partway does not corrupt the client's state.
- **TOSS-QUOTE-2**: `quote(symbol)` is the same as `quote_on(symbol, QuoteSource::Consolidated)` (ADR-0022).
- **TOSS-QUOTE-3**: A symbol that is not on the Korean market, or a source other than `Consolidated`, returns an `Unsupported` error without sending a request. `market_data_support` reports the same scope ([core-support](core-support.md)).
- **TOSS-QUOTE-4**: `quote_on` sends `GET /api/v1/prices?symbols=<code>` as a query in the group `MARKET_DATA`.
- **TOSS-QUOTE-5**: `quotes` sends one such request with the codes joined by commas. An empty slice returns an empty list without a request. More than 200 symbols, or the same symbol twice, is an `InvalidRequest` error without a request; hoga does not split the list into several calls.
- **TOSS-QUOTE-6**: `price_limits` sends `GET /api/v1/price-limits?symbol=<code>` as a query in the group `MARKET_DATA`.

### Reading the response

- **TOSS-QUOTE-7**: `result` of the price query is an array. For each symbol asked, the element whose `symbol` equals its code is read: `lastPrice` becomes `Quote::price`. `Quote::symbol` and `source` are the requested values, and every other field is `None`.
- **TOSS-QUOTE-8**: `quotes` returns the quotes in the order the symbols were asked, whatever the order of the response.
- **TOSS-QUOTE-9**: When a symbol asked for has no element in the response, the result is a `NotFound` error. For `quotes` the whole call fails; the error names the first missing symbol.
- **TOSS-QUOTE-10**: `lastPrice` must be a string in decimal notation that is a whole number of won greater than zero. Anything else, an element with `currency` other than `KRW`, or a `result` that is not an array, is a `Decode` error that names the field and holds no value of the response.
- **TOSS-QUOTE-11**: Elements for symbols that were not asked and fields that are not read are ignored.
- **TOSS-QUOTE-12**: `timestamp` is not read. The common `Quote` has no time field.
- **TOSS-QUOTE-13**: `upperLimitPrice` and `lowerLimitPrice` of the price limit query become `PriceLimits::upper` and `lower`, with the rules of TOSS-QUOTE-10. If either is `null`, the result is a `Decode` error: a Korean symbol always has limits.
- **TOSS-QUOTE-14**: When the broker responds with an error, the classification from [toss-http](toss-http.md) is returned as is. `stock-not-found` is `NotFound`.

### Types

- **TOSS-QUOTE-15**: `PriceLimits` is `Clone`, `Debug`, `PartialEq`, `Eq` and `#[non_exhaustive]`, and implements `serde::Serialize`.
- **TOSS-QUOTE-16**: The implementation of `MarketData` calls these methods; the trait's `quote` uses the consolidated source (ADR-0022).

## Errors

| Situation | Classification |
|---|---|
| A source other than `Consolidated`; a symbol that is not Korean | `Unsupported`, nothing sent |
| More than 200 symbols, or a repeated symbol | `InvalidRequest`, nothing sent |
| The symbol is not in the response; `stock-not-found` | `NotFound` |
| A price that cannot be read | `Decode` |
| Anything else | Classification from [toss-http](toss-http.md) |

## Edge cases

- **Before the first trade of the day**: What `lastPrice` holds then is not documented. `timestamp` can be `null` when there was no trade.
- **A halted symbol**: The price query is expected to answer with the last price; whether it does is not measured.
- **Limits and the base price**: The price limits are today's, and the base price they were worked out from is not offered. The FAQ notes that yesterday's close of the consolidated daily candle can differ from the base price.

## Verification

A fake server tests the shape of the requests and the decoding of the responses.

## Open questions

- (Answered on 2026-12-30: the price query answers a symbol that does not exist with a success that leaves it out, which hoga reports as `NotFound`.)
- Whether `Quote` should gain a time field, `None` at KIS and Kiwoom.
- Whether `quotes` and `price_limits` are the right names.
