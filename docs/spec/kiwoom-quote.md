# Kiwoom quote

- Status: Draft
- Related ADRs: ADR-0002, ADR-0004, ADR-0005, ADR-0010
- Related specs: [core-types](core-types.md), [kiwoom-http](kiwoom-http.md), [kiwoom-client](kiwoom-client.md)
- Broker facts: "Quote" in [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-QUOTE-1~6, 10~16, 20~23 |
| Not implemented | Kiwoom-specific detailed query (the remaining response fields) |

The numbering follows [kis-quote](kis-quote.md): a requirement with the same number covers the same subject at both brokers. KIWOOM-QUOTE-17 is not used: Kiwoom's response holds the fields at the top level, so there is no enclosing object that could be missing.

## Scope

Covers:

- The quote query for one domestic stock symbol at Kiwoom Securities
- Choosing between a venue (KRX, NXT) and the consolidated quote

Does not cover:

- Order book, candles, trade history. Each has its own spec.
- The response fields other than the 10 about price and trading (PER, 250-day high, market capitalization and so on). These are left for a separate Kiwoom-specific query.
- Overseas stocks.

`Quote` is the common type of `hoga-core` ([core-market](core-market.md)). Kiwoom's response does not carry the cumulative turnover, so `turnover` is always `None`.

## Public API

```rust
impl<M: Mode> Kiwoom<M> {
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
    pub turnover: Option<Amount>, // always None: Kiwoom does not give it
}
```

A field that is an `Option` in the common type only because another broker does not give it is always `Some` here, unless a requirement below says otherwise.

## Requirements

### Request

- **KIWOOM-QUOTE-1**: `quote` and `quote_on` are available in every mode.
- **KIWOOM-QUOTE-2**: `quote(symbol)` is the same as `quote_on(symbol, Venue::Krx)` (ADR-0004).
- **KIWOOM-QUOTE-3**: The request is `POST /api/dostk/stkinfo` with the API ID `ka10001`, and it is sent as a query. Retry, rate limit and token handling follow [kiwoom-http](kiwoom-http.md).
- **KIWOOM-QUOTE-4**: The body is a JSON object whose `stk_cd` is the symbol code for KRX, the symbol code followed by `_NX` for NXT, and the symbol code followed by `_AL` for consolidated.
- **KIWOOM-QUOTE-5**: A symbol that is not on the Korean market, or a venue or quote source this version does not know, returns an `Unsupported` error without sending a request. The request is not sent with a substituted value.
- **KIWOOM-QUOTE-6**: The future returned by `quote` is `Send`. Dropping it partway does not corrupt the client's state.

### Response

- **KIWOOM-QUOTE-10**: The following fields are read from the response, which holds them at the top level next to `return_code`. No other field is read, and a missing or differently shaped one has no effect.

  | `Quote` field | Response field | Type | Sign |
  |---|---|---|---|
  | `price` | `cur_prc` | `Price` | Direction prefix, dropped |
  | `change` | `pred_pre` | `PriceChange` | Part of the value |
  | `change_rate` | `flu_rt` | `Percent` | Part of the value |
  | `open` | `open_pric` | `Price` | Direction prefix, dropped |
  | `high` | `high_pric` | `Price` | Direction prefix, dropped |
  | `low` | `low_pric` | `Price` | Direction prefix, dropped |
  | `base_price` | `base_pric` | `Price` | Direction prefix, dropped |
  | `upper_limit` | `upl_pric` | `Price` | Direction prefix, dropped |
  | `lower_limit` | `lst_pric` | `Price` | Direction prefix, dropped |
  | `volume` | `trde_qty` | `Quantity` | None allowed |

- **KIWOOM-QUOTE-11**: Values are converted from the string straight to a decimal type. They do not pass through floating point (ADR-0005).
- **KIWOOM-QUOTE-12**: Kiwoom prefixes a price with `+` or `-` to show its direction against the previous close (`-178100` is a price of 178100 that is below the previous close). One such prefix is dropped from a price, and a price is never negative. In `change` and `change_rate` the sign is part of the value: a leading `+` is dropped and a leading `-` makes the value negative. `pre_sig` is not read.
- **KIWOOM-QUOTE-13**: `symbol` and `source` in `Quote` are the requested values.
- **KIWOOM-QUOTE-14**: If `stk_cd` is missing from the response, is not a string or is empty, the result is a `NotFound` error. Kiwoom answers a symbol that does not exist with a success in which every field is an empty string. A `Quote` with a price of 0 is not returned.
- **KIWOOM-QUOTE-15**: If `stk_cd` differs from the value that was sent (KIWOOM-QUOTE-4), venue suffix included, the result is a `Decode` error. Another symbol's or another venue's quote is not returned as the requested one.
- **KIWOOM-QUOTE-16**: If a field in KIWOOM-QUOTE-10 is missing, is not a string, is not in decimal notation after the sign handling of KIWOOM-QUOTE-12 (a second sign, a blank, a sign on `volume`), or is out of the type's range, the result is a `Decode` error. The error message contains only the field's name, not its value.

### Order of checks

- **KIWOOM-QUOTE-20**: When the broker responds with an error, the classification from [kiwoom-http](kiwoom-http.md) is returned as is.
- **KIWOOM-QUOTE-21**: KIWOOM-QUOTE-14 is checked before KIWOOM-QUOTE-16. A response without a symbol code is `NotFound` regardless of the shape of the other fields.
- **KIWOOM-QUOTE-22**: `NotFound` is not retried (`is_retryable()` is false).
- **KIWOOM-QUOTE-23**: `Quote` is `Clone`, `Debug`, `PartialEq` and `Eq`. It is `#[non_exhaustive]`, so adding a field does not break compatibility. The cost is that `Quote` cannot be constructed directly outside hoga.

## Errors

| Situation | Classification |
|---|---|
| Nonexistent symbol, or a symbol not traded on the chosen venue | `NotFound` |
| Symbol not on the Korean market, unknown venue | `Unsupported` |
| Response field missing or differently shaped, response for another symbol | `Decode` |
| Anything else | Classification from [kiwoom-http](kiwoom-http.md) |

`NotFound` (ADR-0010) is used when the request is well formed but the thing it points to does not exist.

## Edge cases

- **A nonexistent symbol and an untraded symbol cannot be told apart.** Kiwoom sends the same response in both cases. The ETF `0000J0` can be queried on KRX, but with `_NX` it comes back in the same shape as the nonexistent `999999` (Measured 2026-12-22). The `NotFound` message therefore states both possibilities.
- **A code of another market**: `AAPL` got the same empty success. hoga does not send it at all (KIWOOM-QUOTE-5).
- **Symbol with a price of 0**: If the symbol code is present, a `Quote` is returned even when the values are 0. How a symbol looks before the market opens or while trading is halted has not been measured yet.
- **Time of the quote**: The response carries no reference time, so `Quote` has none either. A caller that needs the time of receipt measures it itself.
- **Prices of the consolidated quote**: `price`, `open` and the like hold the values Kiwoom computed on a consolidated basis, as is. `volume` was measured to be close to the sum of the two venues (the three calls were made 1.3 seconds apart).
- **No turnover**: The response has no cumulative turnover, so `Quote::turnover` is `None`. hoga does not derive it from other values.
- **A price equal to the previous close**: It carries no prefix (`base_pric` and, in the measured response, `high_pric`).
- **Base price**: The price from which the change from the previous close is computed. It is usually the previous close, but on days such as an ex-rights date it is an adjusted value. This is why the field is not named `previous_close`.
- **`price - base_price` and `change`**: hoga does not check that the two are equal. It passes on the broker's values as is.

## Verification

A fake server tests the shape of the request and the decoding of the response. The fixtures are measured responses reduced to the fields that matter.

## Open questions

- How the response differs outside market hours, during a trading halt, and on the first day of listing. `exp_cntr_pric` (expected price) was empty during market hours.
- Whether `pre_sig` (`1` upper limit, `2` up, `3` unchanged, `4` lower limit, `5` down) is worth carrying in `Quote`.
