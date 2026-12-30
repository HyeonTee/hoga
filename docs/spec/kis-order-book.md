# KIS order book

- Status: Draft
- Related ADRs: ADR-0002, ADR-0004, ADR-0005, ADR-0010
- Related specs: [core-types](core-types.md), [kis-http](kis-http.md), [kis-quote](kis-quote.md)
- Broker facts: "Order book" in [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-BOOK-1~4, 10~19 |
| Not implemented | Order book time, expected trade price, quantity changes, after-hours quantity |

## Scope

Covers:

- The order book query for one domestic stock symbol at Korea Investment & Securities (KIS): price and quantity for 10 levels each of asks and bids, and the total quantities
- Choosing between a venue (KRX, NXT) and the consolidated order book

Does not cover:

- Order book time. The response has only a time of day (`aspr_acpt_hour`) and no date. Which day this value belongs to when the market is closed cannot be known from the response once the venues have closed, and after the KRX close the value advances while the levels do not change, so it cannot be made into an instant (`Timestamp`) (ADR-0015).
- Expected trade price and expected trade volume, quantity changes, after-hours quantity, market session code.
- Realtime order book. The realtime spec covers it.
- Overseas stocks.

Following ADR-0002, `OrderBook` and `Level` live in `hoga-kis` for now. Once a second broker is implemented, the overlapping parts move up to `hoga-core`.

## Public API

```rust
impl<M: Mode> Kis<M> {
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

- **KIS-BOOK-1**: `order_book` and `order_book_on` are available in every mode. The future is `Send`, and dropping it partway does not corrupt the client's state.
- **KIS-BOOK-2**: `order_book(symbol)` is the same as `order_book_on(symbol, Venue::Krx)` (ADR-0004).
- **KIS-BOOK-3**: The request is `GET /uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn` with `tr_id` `FHKST01010200`, and it is sent as a query. The query parameters are `FID_INPUT_ISCD` (the symbol code) and `FID_COND_MRKT_DIV_CODE` (same values as KIS-QUOTE-4). Retry, rate limit and token handling follow [kis-http](kis-http.md).
- **KIS-BOOK-4**: A symbol that is not on the Korean market, or a venue or quote source this version does not know, returns an `Unsupported` error without sending a request.

### Response

- **KIS-BOOK-10**: The following fields are read from the response's `output1`. `N` runs from 1 to 10.

  | `OrderBook` | Response field |
  |---|---|
  | Price of the Nth entry of `asks` | `askpN` |
  | Quantity of the Nth entry of `asks` | `askp_rsqnN` |
  | Price of the Nth entry of `bids` | `bidpN` |
  | Quantity of the Nth entry of `bids` | `bidp_rsqnN` |
  | `total_ask_quantity` | `total_askp_rsqn` |
  | `total_bid_quantity` | `total_bidp_rsqn` |

- **KIS-BOOK-11**: `asks` and `bids` are filled in order starting from level 1. The levels are not reordered.
- **KIS-BOOK-12**: A level with a price of 0 is treated as having no order and is left out. The length of `asks` and of `bids` is therefore between 0 and 10 inclusive.
- **KIS-BOOK-13**: `symbol` and `source` in `OrderBook` are the requested values.
- **KIS-BOOK-14**: If `stck_shrn_iscd` (the symbol code) is missing from `output2` or empty, the result is a `NotFound` error. This is checked before the shape of the other fields. An empty order book is not returned.
- **KIS-BOOK-15**: If `stck_shrn_iscd` in `output2` differs from the requested symbol code, the result is a `Decode` error.
- **KIS-BOOK-16**: If a field in KIS-BOOK-10 is missing, is not a string, is not in decimal notation, or is out of the type's range, the result is a `Decode` error. This also applies to the quantity of a level that will be left out because its price is 0. The error message contains only the field's name, not its value. Values are converted from the string straight to a decimal type (ADR-0005).
- **KIS-BOOK-17**: If `output1` or `output2` is missing or is not an object, the result is a `Decode` error.
- **KIS-BOOK-18**: `OrderBook` is `Clone`, `Debug`, `PartialEq` and `Eq`, and `Level` adds `Copy` to those. Both are `#[non_exhaustive]`.
- **KIS-BOOK-19**: Fields not in KIS-BOOK-10 are not read, and a missing or differently shaped one has no effect. A field whose name starts the same way (`askp_rsqn_icdc1` and the like) is not read as a price or a quantity.

## Errors

| Situation | Classification |
|---|---|
| Nonexistent symbol, or a symbol not traded on the chosen venue | `NotFound` |
| Symbol not on the Korean market, unknown venue | `Unsupported` |
| Response field missing or differently shaped, response for another symbol | `Decode` |
| Anything else | Classification from [kis-http](kis-http.md) |

## Edge cases

- **Crossed book**: hoga does not check that the best bid price is lower than the best ask price. During a call auction they can cross. In the measured closing call auction they did not, but the consolidated order book returned after every venue had closed had a best bid equal to its best ask (Measured 2026-12-21).
- **Call auction**: During the KRX closing call auction the response fills only levels 1 to 3 on each side, and levels 4 to 10 arrive with price 0 and quantity 0 (Measured 2026-12-21). By KIS-BOOK-12 `asks` and `bids` then have 3 entries each. The same shape was seen for NXT and the consolidated book for a few minutes after 15:30.
- **After the close**: The KRX response keeps 10 levels frozen at the close until 16:00, then returns a changing book again (Measured 2026-12-21). After every venue has closed, the response still holds the last book with non-zero levels (Measured at 20:17 on 2026-12-21), and `order_book` returns it like any other. hoga does not tell these apart; it passes on what the broker sends.
- **A side with no orders**: At the upper price limit there may be no asks, and at the lower price limit no bids. Whether such levels arrive with a price of 0 has not been measured. Levels that are not disclosed during a call auction do arrive with a price of 0 and a quantity of 0, always after the last filled level (Measured 2026-12-21). A level with a price of 0 cannot be a real order, so it is left out (KIS-BOOK-12).
- **Total quantity and the sum of the levels**: In a KRX response during market hours, the total ask quantity equalled the sum of the 10 levels (Measured 2026-12-21). hoga does not check that they are equal and passes on the broker's values as is.
- **Consolidated order book**: It holds the values KIS computed by combining the two venues, as is.
- **Time of the order book**: `OrderBook` has none. A caller that needs the time of receipt measures it itself. `aspr_acpt_hour` is not the time the levels last changed: after the KRX close it kept advancing while the levels stayed identical. After every venue had closed it stayed at `200000`, a time of day in the past with no date (Measured 2026-12-21). Read the next morning or on a market holiday, nothing in the response says which day that time belongs to, so hoga has no sound way to turn it into a `Timestamp`.

## Verification

A fake server tests the shape of the request and the decoding of the response. The fixtures are measured responses reduced to their values. Against the real paper server, the `order_book` example is used.

## Open questions

- The response on a market holiday and before the open on the next day. At night on a trading day the last book is returned (see edge cases).
- Whether to expose the order book time at all. The measurements give no way to know its date, so it could only be exposed as a time of day, not as a `Timestamp`.
- The response at a price limit, where one side has no orders.
- The response during the opening call auction. Only the closing call auction was measured.
- Whether the response has the same shape on the live server.
