# KIS quote

- Status: Draft
- Related ADRs: ADR-0002, ADR-0004, ADR-0005, ADR-0010
- Related specs: [core-types](core-types.md), [kis-http](kis-http.md), [kis-client](kis-client.md)
- Broker facts: "Quote" in [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-QUOTE-1~6, 10~17, 20~23 |
| Not implemented | KIS-specific detailed query (the remaining response fields) |

## Scope

Covers:

- The quote query for one domestic stock symbol at Korea Investment & Securities (KIS)
- Choosing between a venue (KRX, NXT) and the consolidated quote

Does not cover:

- Order book, candles, trade history. Each has its own spec.
- The response fields other than the 11 about price and trading, out of 80 (PER, 52-week high, foreign holdings and so on). These are left for a separate KIS-specific query.
- Overseas stocks.

Following ADR-0002, `Quote` lives in `hoga-kis` for now. Once a second broker is implemented, the overlapping parts move up to `hoga-core`.

## Public API

```rust
impl<M: Mode> Kis<M> {
    /// The KRX quote.
    pub async fn quote(&self, symbol: Symbol) -> Result<Quote>;

    /// The quote from the chosen quote source.
    pub async fn quote_on(&self, symbol: Symbol, source: impl Into<QuoteSource>) -> Result<Quote>;
}

// Defined in hoga-core (core-market) and re-exported.
#[non_exhaustive]
pub struct Quote {
    pub symbol: Symbol,
    pub source: QuoteSource,
    pub price: Price,             // last price
    pub change: Option<PriceChange>, // change from the previous close
    pub change_rate: Option<Percent>, // change rate
    pub open: Option<Price>,      // open
    pub high: Option<Price>,      // high
    pub low: Option<Price>,       // low
    pub base_price: Option<Price>, // base price
    pub upper_limit: Option<Price>, // upper price limit
    pub lower_limit: Option<Price>, // lower price limit
    pub volume: Option<Quantity>, // cumulative volume
    pub turnover: Option<Amount>, // cumulative turnover; KIS always gives it
}
```

A field that is an `Option` in the common type only because another broker does not give it is always `Some` here, unless a requirement below says otherwise.

## Requirements

### Request

- **KIS-QUOTE-1**: `quote` and `quote_on` are available in every mode.
- **KIS-QUOTE-2**: `quote(symbol)` is the same as `quote_on(symbol, Venue::Krx)` (ADR-0004).
- **KIS-QUOTE-3**: The request is `GET /uapi/domestic-stock/v1/quotations/inquire-price` with `tr_id` `FHKST01010100`, and it is sent as a query. Retry, rate limit and token handling follow [kis-http](kis-http.md).
- **KIS-QUOTE-4**: The query parameter `FID_INPUT_ISCD` is the symbol code. `FID_COND_MRKT_DIV_CODE` is `J` for KRX, `NX` for NXT and `UN` for consolidated.
- **KIS-QUOTE-5**: A symbol that is not on the Korean market, or a venue or quote source this version does not know, returns an `Unsupported` error without sending a request. The request is not sent with a substituted value.
- **KIS-QUOTE-6**: The future returned by `quote` is `Send`. Dropping it partway does not corrupt the client's state.

### Response

- **KIS-QUOTE-10**: The following fields are read from the response's `output`. No other field is read, and a missing or differently shaped one has no effect.

  | `Quote` field | Response field | Type |
  |---|---|---|
  | `price` | `stck_prpr` | `Price` |
  | `change` | `prdy_vrss` | `PriceChange` |
  | `change_rate` | `prdy_ctrt` | `Percent` |
  | `open` | `stck_oprc` | `Price` |
  | `high` | `stck_hgpr` | `Price` |
  | `low` | `stck_lwpr` | `Price` |
  | `base_price` | `stck_sdpr` | `Price` |
  | `upper_limit` | `stck_mxpr` | `Price` |
  | `lower_limit` | `stck_llam` | `Price` |
  | `volume` | `acml_vol` | `Quantity` |
  | `turnover` | `acml_tr_pbmn` | `Amount`, always `Some` |

- **KIS-QUOTE-11**: Values are converted from the string straight to a decimal type. They do not pass through floating point (ADR-0005).
- **KIS-QUOTE-12**: The sign of `change` follows the sign of `prdy_vrss`. `prdy_vrss_sign` is not read.
- **KIS-QUOTE-13**: `symbol` and `source` in `Quote` are the requested values.
- **KIS-QUOTE-14**: If `stck_shrn_iscd` (the symbol code) is missing from `output` or empty, the result is a `NotFound` error. A `Quote` with a price of 0 is not returned.
- **KIS-QUOTE-15**: If `stck_shrn_iscd` differs from the requested symbol code, the result is a `Decode` error. Another symbol's quote is not returned as the requested symbol's.
- **KIS-QUOTE-16**: If a field in KIS-QUOTE-10 is missing, is not a string, is not in decimal notation, or is out of the type's range, the result is a `Decode` error. The error message contains only the field's name, not its value.
- **KIS-QUOTE-17**: If `output` is missing or is not an object, the result is a `Decode` error.

### Order of checks

- **KIS-QUOTE-20**: When the broker responds with an error, the classification from [kis-http](kis-http.md) is returned as is.
- **KIS-QUOTE-21**: KIS-QUOTE-14 is checked before KIS-QUOTE-16. A response without a symbol code is `NotFound` regardless of the shape of the other fields.
- **KIS-QUOTE-22**: `NotFound` is not retried (`is_retryable()` is false).
- **KIS-QUOTE-23**: `Quote` is `Clone`, `Debug`, `PartialEq` and `Eq`. It is `#[non_exhaustive]`, so adding a field does not break compatibility. The cost is that `Quote` cannot be constructed directly outside hoga.

## Errors

| Situation | Classification |
|---|---|
| Nonexistent symbol, or a symbol not traded on the chosen venue | `NotFound` |
| Symbol not on the Korean market, unknown venue | `Unsupported` |
| Response field missing or differently shaped, response for another symbol | `Decode` |
| Anything else | Classification from [kis-http](kis-http.md) |

`NotFound` is a classification this spec adds to `ErrorKind` (ADR-0010). It is used when the request is well formed but the thing it points to does not exist.

## Edge cases

- **A nonexistent symbol and an untraded symbol cannot be told apart.** KIS sends the same response in both cases. The ETF `0000J0` can be queried on KRX (`J`) and consolidated (`UN`), but on NXT (`NX`) it comes back in the same shape as a nonexistent symbol (Measured 2026-12-18). The `NotFound` message therefore states both possibilities.
- **Symbol with a price of 0**: If the symbol code is present, a `Quote` is returned even when the values are 0. How a symbol looks before the market opens or while trading is halted has not been measured yet.
- **Time of the quote**: The response carries no reference time, so `Quote` has none either. A caller that needs the time of receipt measures it itself.
- **Prices of the consolidated quote**: `price`, `open` and the like hold the values KIS computed on a consolidated basis, as is. `volume` and `turnover` are the sum of the two venues.
- **Base price**: The price from which the change from the previous close is computed. It is usually the previous close, but on days such as an ex-rights date it is an adjusted value. This is why the field is not named `previous_close`.
- **`price - base_price` and `change`**: hoga does not check that the two are equal. It passes on the broker's values as is.

## Verification

A fake server tests the shape of the request and the decoding of the response. The fixtures are measured responses reduced to their values. Against the real paper server, the `quote` example is used.

## Open questions

- How the response differs during market hours and outside market hours, during a trading halt, and on the first day of listing.
- The meaning of `prdy_vrss_sign` values other than `2` (up) and `5` (down). If a value signals the upper or lower price limit, it is worth carrying in `Quote`.
