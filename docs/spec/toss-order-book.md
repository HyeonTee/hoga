# Toss order book

- Status: Draft
- Related ADRs: ADR-0003, ADR-0004, ADR-0010, ADR-0022
- Related specs: [core-market](core-market.md), [toss-http](toss-http.md), [toss-quote](toss-quote.md)
- Broker facts: [docs/brokers/toss.md](../brokers/toss.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | TOSS-BOOK-1~12 |

The numbering is this spec's own.

## Scope

Covers the order book of one Korean symbol on the consolidated feed. It does not cover the realtime order book ([toss-realtime](toss-realtime.md)) or US symbols.

## Public API

```rust
impl<M: LiveMode> Toss<M> {
    /// The consolidated order book of KRX and NXT.
    pub async fn order_book(&self, symbol: Symbol) -> Result<OrderBook>;
    /// The same, naming the source. Only `QuoteSource::Consolidated` is supported.
    pub async fn order_book_on(&self, symbol: Symbol, source: impl Into<QuoteSource>) -> Result<OrderBook>;
}
```

## Requirements

- **TOSS-BOOK-1**: Both methods are available in both modes. Their futures are `Send`.
- **TOSS-BOOK-2**: `order_book(symbol)` is the same as `order_book_on(symbol, QuoteSource::Consolidated)`.
- **TOSS-BOOK-3**: A symbol that is not on the Korean market, or a source other than `Consolidated`, returns an `Unsupported` error without sending a request.
- **TOSS-BOOK-4**: The request is `GET /api/v1/orderbook?symbol=<code>`, sent as a query in the group `MARKET_DATA`.
- **TOSS-BOOK-5**: `asks` and `bids` of `result` are read in the order of the response: asks from the lowest price, bids from the highest. Each element's `price` and `volume` become a `Level`. The levels are not reordered and their number is not fixed.
- **TOSS-BOOK-6**: `price` must be a whole number of won greater than zero and `volume` a whole number of shares that is not negative, both as strings in decimal notation. Anything else is a `Decode` error.
- **TOSS-BOOK-7**: `symbol` and `source` of `OrderBook` are the requested values. `total_ask_quantity` and `total_bid_quantity` are `None`: the response has no totals, and the sum of the levels shown is not the total of the book.
- **TOSS-BOOK-8**: Empty `asks` and `bids` are an order book without levels, not an error.
- **TOSS-BOOK-9**: Neighbouring levels are not checked against each other. The best ask can be at or below the best bid, because the feed merges two venues whose orders do not match each other.
- **TOSS-BOOK-10**: A `currency` other than `KRW`, or `asks` or `bids` that is not an array, is a `Decode` error.
- **TOSS-BOOK-11**: `timestamp` and fields that are not read are ignored.
- **TOSS-BOOK-12**: When the broker responds with an error, the classification from [toss-http](toss-http.md) is returned as is.

## Errors

| Situation | Classification |
|---|---|
| A source other than `Consolidated`; a symbol that is not Korean | `Unsupported`, nothing sent |
| `stock-not-found` | `NotFound` |
| A level that cannot be read | `Decode` |
| Anything else | Classification from [toss-http](toss-http.md) |

## Edge cases

- **Crossed book**: See TOSS-BOOK-9. A program that takes the difference of the best prices must expect zero or a negative number.
- **Number of levels**: Not documented. To be measured.

## Verification

A fake server tests the shape of the request and the decoding of the response.

## Open questions

- What a response holds when no venue is open. (Measured on 2026-12-30: 10 levels a side during the after-market of NXT.)
