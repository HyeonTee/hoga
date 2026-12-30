# Kiwoom order book

- Status: Draft
- Related ADRs: ADR-0002, ADR-0004, ADR-0005, ADR-0010
- Related specs: [core-types](core-types.md), [kiwoom-http](kiwoom-http.md), [kiwoom-quote](kiwoom-quote.md)
- Broker facts: "Quote and order book" in [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-BOOK-1~4, 10~14, 16, 18~21 |
| Not implemented | Order book time, quantity changes, after-hours quantity |

The numbering follows [kis-order-book](kis-order-book.md): a requirement with the same number covers the same subject at both brokers. KIWOOM-BOOK-15 and 17 are not used: Kiwoom's response has no symbol code to compare and no enclosing object that could be missing.

## Scope

Covers:

- The order book query for one domestic stock symbol at Kiwoom Securities: price and quantity for 10 levels each of asks and bids, and the total quantities
- Choosing between a venue (KRX, NXT) and the consolidated order book

Does not cover:

- Order book time. The response has only a time of day (`bid_req_base_tm`) and no date, so it cannot be made into an instant (`Timestamp`) (ADR-0015).
- Quantity changes against the previous update, after-hours quantities.
- Realtime order book. The realtime spec covers it.

Following ADR-0002, `OrderBook` and `Level` live in `hoga-kiwoom` for now, with the same shape as those of `hoga-kis`. They move up to `hoga-core` when the common interface is extracted.

## Public API

```rust
impl<M: Mode> Kiwoom<M> {
    /// The KRX order book.
    pub async fn order_book(&self, symbol: Symbol) -> Result<OrderBook>;

    /// The order book from the chosen quote source.
    pub async fn order_book_on(&self, symbol: Symbol, source: impl Into<QuoteSource>) -> Result<OrderBook>;
}

// Defined in hoga-core (core-market) and re-exported.
#[non_exhaustive]
pub struct OrderBook {
    pub symbol: Symbol,
    pub source: QuoteSource,
    pub asks: Vec<Level>,               // asks, lowest price first
    pub bids: Vec<Level>,               // bids, highest price first
    pub total_ask_quantity: Option<Quantity>, // total ask quantity
    pub total_bid_quantity: Option<Quantity>, // total bid quantity
}

#[non_exhaustive]
pub struct Level {
    pub price: Price,
    pub quantity: Quantity,
}
```

A field that is an `Option` in the common type only because another broker does not give it is always `Some` here, unless a requirement below says otherwise.

## Requirements

### Request

- **KIWOOM-BOOK-1**: `order_book` and `order_book_on` are available in every mode. The future is `Send`, and dropping it partway does not corrupt the client's state.
- **KIWOOM-BOOK-2**: `order_book(symbol)` is the same as `order_book_on(symbol, Venue::Krx)` (ADR-0004).
- **KIWOOM-BOOK-3**: The request is `POST /api/dostk/mrkcond` with the API ID `ka10004`, and it is sent as a query. The body is a JSON object whose `stk_cd` has the same value as in KIWOOM-QUOTE-4. Retry, rate limit and token handling follow [kiwoom-http](kiwoom-http.md).
- **KIWOOM-BOOK-4**: A symbol that is not on the Korean market, or a venue or quote source this version does not know, returns an `Unsupported` error without sending a request.

### Response

- **KIWOOM-BOOK-10**: The following fields are read from the response, which holds them at the top level. The best level has its own field names; `N` runs from 2 to 10.

  | `OrderBook` | Response field |
  |---|---|
  | Price and quantity of the 1st entry of `asks` | `sel_fpr_bid`, `sel_fpr_req` |
  | Price and quantity of the Nth entry of `asks` | `sel_Nth_pre_bid`, `sel_Nth_pre_req` |
  | Price and quantity of the 1st entry of `bids` | `buy_fpr_bid`, `buy_fpr_req` |
  | Price and quantity of the Nth entry of `bids` | `buy_Nth_pre_bid`, `buy_Nth_pre_req` |
  | `total_ask_quantity` | `tot_sel_req` |
  | `total_bid_quantity` | `tot_buy_req` |

- **KIWOOM-BOOK-11**: `asks` and `bids` are filled in order starting from level 1. The levels are not reordered.
- **KIWOOM-BOOK-12**: A level with a price of 0 is treated as having no order and is left out. The length of `asks` and of `bids` is therefore between 0 and 10 inclusive.
- **KIWOOM-BOOK-13**: `symbol` and `source` in `OrderBook` are the requested values.
- **KIWOOM-BOOK-14**: If `sel_fpr_bid` and `buy_fpr_bid` are both empty strings, the result is a `NotFound` error. Kiwoom answers a symbol that does not exist with a success in which every field is an empty string, and the response has no symbol code. This is checked before the shape of the other fields. An empty order book is not returned. If only one of the two is an empty string, KIWOOM-BOOK-16 applies.
- **KIWOOM-BOOK-16**: If a field in KIWOOM-BOOK-10 is missing, is not a string, is not in decimal notation after the prefix handling of KIWOOM-BOOK-20, carries a sign where none is allowed (quantities), or is out of the type's range, the result is a `Decode` error. This also applies to the quantity of a level that will be left out because its price is 0. The error message contains only the field's name, not its value. Values are converted from the string straight to a decimal type (ADR-0005).
- **KIWOOM-BOOK-18**: `OrderBook` is `Clone`, `Debug`, `PartialEq` and `Eq`, and `Level` adds `Copy` to those. Both are `#[non_exhaustive]`.
- **KIWOOM-BOOK-19**: Fields not in KIWOOM-BOOK-10 are not read, and a missing or differently shaped one has no effect. Field names are matched whole: a field whose name starts the same way (`sel_2th_pre_req_pre`, the change of a quantity) is not read as a price or a quantity, and neither is a numbered field for level 1 or for a level above 10.
- **KIWOOM-BOOK-20**: A price carries a `+` or `-` prefix that shows its direction against the previous close, as in KIWOOM-QUOTE-12. One such prefix is dropped, and a price is never negative.
- **KIWOOM-BOOK-21**: When the broker responds with an error, the classification from [kiwoom-http](kiwoom-http.md) is returned as is.

## Errors

| Situation | Classification |
|---|---|
| Nonexistent symbol, or a symbol not traded on the chosen venue | `NotFound` |
| Symbol not on the Korean market, unknown venue | `Unsupported` |
| Response field missing or differently shaped | `Decode` |
| Anything else | Classification from [kiwoom-http](kiwoom-http.md) |

## Edge cases

- **A response for another symbol cannot be detected**: The response does not say which symbol it is for. hoga trusts that the server answered the request it was sent.
- **Crossed book**: hoga does not check that the best bid price is lower than the best ask price. During a call auction they can cross.
- **Fewer than 10 levels**: A few minutes after the KRX close, the NXT and consolidated books held 3 levels on each side and the rest arrived with price 0 and quantity 0 (Measured 2026-12-22 15:38). By KIWOOM-BOOK-12 `asks` and `bids` then have 3 entries each.
- **An empty book for a symbol that exists**: About 15 minutes after the KRX close, the KRX book of `005930` arrived with every price 0 and both totals 0 (Measured 2026-12-22 15:45). `order_book` returns it as a book with no levels. This differs from a missing symbol, whose fields are empty strings.
- **A side with no orders**: At the upper price limit there may be no asks, and at the lower price limit no bids. Whether such a side arrives with prices of 0 or as empty strings has not been measured. If the best price of exactly one side is an empty string, the result is a `Decode` error (KIWOOM-BOOK-14, 16).
- **Total quantity and the sum of the levels**: hoga does not check that they are equal and passes on the broker's values as is.
- **Consolidated order book**: It holds the values Kiwoom computed by combining the two venues, as is.
- **Time of the order book**: `OrderBook` has none. `bid_req_base_tm` was a time of day (`153856`) without a date. A caller that needs the time of receipt measures it itself.

## Verification

A fake server tests the shape of the request and the decoding of the response. The fixtures follow measured responses. Against the real paper server, the `order_book` example is used.

## Open questions

- The response at a price limit, where one side has no orders.
- The response during the opening and closing call auctions, at night, and on a market holiday.
- Whether to expose the order book time as a time of day.
- Whether the response has the same shape on the live server.
