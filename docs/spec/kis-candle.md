# KIS candles

- Status: Draft
- Related ADRs: ADR-0002, ADR-0004, ADR-0005, ADR-0010, ADR-0015
- Related specs: [core-types](core-types.md), [kis-http](kis-http.md), [kis-quote](kis-quote.md)
- Broker facts: "Candles" in [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-CANDLE-1~6, 10~12, 20~28, 30~38 |
| Not implemented | Unadjusted-price candles, minute candles longer than 1 minute, minute candles for several days at once |

## Scope

Covers:

- Daily, weekly, monthly and yearly candles for one domestic stock symbol at Korea Investment & Securities (KIS), queried by a date range
- One day of 1-minute candles for one domestic stock symbol
- Choosing between a venue (KRX, NXT) and consolidated data
- Continuing to fetch a range that does not fit in one response

Does not cover:

- Unadjusted prices. Only adjusted prices are returned.
- Longer minute candles such as 3 or 5 minutes. KIS provides only 1-minute candles. Aggregating them is the caller's job, and an aggregation function will later live in `hoga-core`.
- Turnover of minute candles. For minute candles KIS provides only the day's cumulative turnover.
- Tick-level trade history, realtime candles.
- Overseas stocks.

Following ADR-0002, `Candle`, `MinuteCandle` and `CandlePeriod` live in `hoga-kis` for now. Once a second broker is implemented, the overlapping parts move up to `hoga-core`.

## Public API

```rust
impl<M: Mode> Kis<M> {
    /// KRX daily, weekly, monthly or yearly candles whose date falls in `dates`, oldest first.
    pub async fn candles(
        &self,
        symbol: Symbol,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>>;

    /// Daily, weekly, monthly or yearly candles from the chosen quote source.
    pub async fn candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
        period: CandlePeriod,
        dates: RangeInclusive<Date>,
    ) -> Result<Vec<Candle>>;

    /// All KRX 1-minute candles of that day, oldest first.
    pub async fn minute_candles(&self, symbol: Symbol, date: Date) -> Result<Vec<MinuteCandle>>;

    /// All 1-minute candles of that day from the chosen quote source.
    pub async fn minute_candles_on(
        &self,
        symbol: Symbol,
        source: impl Into<QuoteSource>,
        date: Date,
    ) -> Result<Vec<MinuteCandle>>;
}

// Defined in hoga-core (core-market) and re-exported.
#[non_exhaustive]
pub enum CandlePeriod { Day, Week, Month, Year }

#[non_exhaustive]
pub struct Candle {
    pub date: Date,          // the candle's date (see Edge cases)
    pub open: Price,         // open
    pub high: Price,         // high
    pub low: Price,          // low
    pub close: Price,        // close
    pub volume: Quantity,    // volume
    pub turnover: Option<Amount>, // turnover
}

#[non_exhaustive]
pub struct MinuteCandle {
    pub start: Timestamp,    // the time the candle starts
    pub open: Price,
    pub high: Price,
    pub low: Price,
    pub close: Price,
    pub volume: Quantity,
}
```

`Date` is `jiff::civil::Date` and `Timestamp` is `jiff::Timestamp` (ADR-0015). A daily candle is keyed by a date and a minute candle by an instant, so the types are separate.

A field that is an `Option` in the common type only because another broker does not give it is always `Some` here, unless a requirement below says otherwise.

## Requirements

### Common

- **KIS-CANDLE-1**: The four methods are available in every mode. The future is `Send`, and dropping it partway does not corrupt the client's state.
- **KIS-CANDLE-2**: `candles(symbol, period, dates)` is the same as `candles_on(symbol, Venue::Krx, period, dates)`, and `minute_candles(symbol, date)` is the same as `minute_candles_on(symbol, Venue::Krx, date)` (ADR-0004).
- **KIS-CANDLE-4**: A symbol that is not on the Korean market, or a venue, quote source or candle period this version does not know, returns an `Unsupported` error without sending a request. The values of the market code `FID_COND_MRKT_DIV_CODE` are the same as in KIS-QUOTE-4.
- **KIS-CANDLE-5**: If the year of a date is not between 1 and 9999 inclusive, an `InvalidRequest` error is returned without sending a request. This applies to both ends of the range and to the date of minute candles.

### Request for daily, weekly, monthly and yearly candles

- **KIS-CANDLE-3**: The request is `GET /uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice` with `tr_id` `FHKST03010100`, and it is sent as a query. The query parameters are `FID_INPUT_ISCD` (the symbol code), `FID_COND_MRKT_DIV_CODE`, `FID_INPUT_DATE_1` (start of the range, `YYYYMMDD`), `FID_INPUT_DATE_2` (end), `FID_PERIOD_DIV_CODE` (`D` for `Day`, `W` for `Week`, `M` for `Month`, `Y` for `Year`) and `FID_ORG_ADJ_PRC` (`0`, adjusted price). Retry, rate limit and token handling follow [kis-http](kis-http.md).
- **KIS-CANDLE-6**: If the start of the range is later than its end, an empty list is returned without sending a request.
- **KIS-CANDLE-10**: The end of the first request is the end of `dates`. If the response has at least one candle inside the range, the next request uses the day before the earliest of them as its end. The start is not changed. The continuation header (`tr_cont`) is not used.
- **KIS-CANDLE-11**: The query finishes when the response has no candle inside the range, or when the end of the next request would be earlier than the start. It does not finish merely because the response holds few candles.
- **KIS-CANDLE-12**: If one query has sent 200 requests and still has not finished, the result is a `Decode` error. This also applies to minute candles.

### Response for daily, weekly, monthly and yearly candles

- **KIS-CANDLE-20**: For each row of the response's `output2` array, the following fields are read to build a `Candle`. No other field is read, and a missing or differently shaped one has no effect.

  | `Candle` | Response field |
  |---|---|
  | `date` | `stck_bsop_date` (`YYYYMMDD`) |
  | `open` | `stck_oprc` |
  | `high` | `stck_hgpr` |
  | `low` | `stck_lwpr` |
  | `close` | `stck_clpr` |
  | `volume` | `acml_vol` |
  | `turnover` | `acml_tr_pbmn` |

- **KIS-CANDLE-21**: The result holds the candles in order, earliest date first. No two candles have the same date.
- **KIS-CANDLE-22**: A candle whose date is outside `dates` is discarded.
- **KIS-CANDLE-23**: If the candles inside the range do not arrive in order from the most recent (taken across the responses of earlier requests as well: if a candle's date is not earlier than that of the candle before it), the result is a `Decode` error.
- **KIS-CANDLE-24**: If `stck_shrn_iscd` (the symbol code) is missing from `output1` or empty, the result is a `NotFound` error. This is checked before the shape of the other fields. An empty list is not returned.
- **KIS-CANDLE-25**: If `stck_shrn_iscd` in `output1` differs from the requested symbol code, the result is a `Decode` error.
- **KIS-CANDLE-26**: If a field in KIS-CANDLE-20 is missing, is not a string, is not in date or decimal notation, or is out of the type's range, the result is a `Decode` error. This also applies to a candle that will be discarded for being outside the range. The error message contains only the field's name, not its value. Values are converted from the string straight to a decimal type (ADR-0005).
- **KIS-CANDLE-27**: If `output1` is missing or is not an object, if `output2` is missing or is not an array, or if a row of `output2` is not an object, the result is a `Decode` error. This also applies to minute candles.
- **KIS-CANDLE-28**: `Candle` and `MinuteCandle` are `Clone`, `Debug`, `PartialEq` and `Eq`, and `CandlePeriod` adds `Copy` and `Hash` to those. All are `#[non_exhaustive]`.

### Minute candles

- **KIS-CANDLE-30**: The request is `GET /uapi/domestic-stock/v1/quotations/inquire-time-dailychartprice` with `tr_id` `FHKST03010230`, and it is sent as a query. The query parameters are `FID_INPUT_ISCD`, `FID_COND_MRKT_DIV_CODE`, `FID_INPUT_DATE_1` (the date, `YYYYMMDD`), `FID_INPUT_HOUR_1` (candles are returned from this time backwards, `HHMMSS`), `FID_PW_DATA_INCU_YN` (`N`) and `FID_FAKE_TICK_INCU_YN` (empty). `FID_INPUT_HOUR_1` of the first request is `235959`.
- **KIS-CANDLE-31**: If the response's `output2` has 120 rows and all are candles of the requested day, the next request uses one minute before the earliest of them as `FID_INPUT_HOUR_1`. The query finishes if there are fewer than 120 rows, if candles of another day are mixed in, or if the earliest candle starts at `00:00` of that day.
- **KIS-CANDLE-32**: For each row of `output2`, the following fields are read to build a `MinuteCandle`. `start` is the instant obtained by reading the date in `stck_bsop_date` and the time in `stck_cntg_hour` as Korean time (KST) (ADR-0015).

  | `MinuteCandle` | Response field |
  |---|---|
  | `start` | `stck_bsop_date` (`YYYYMMDD`), `stck_cntg_hour` (`HHMMSS`) |
  | `open` | `stck_oprc` |
  | `high` | `stck_hgpr` |
  | `low` | `stck_lwpr` |
  | `close` | `stck_prpr` |
  | `volume` | `cntg_vol` |

- **KIS-CANDLE-33**: A candle whose `stck_bsop_date` is not the requested day is discarded. The result for a day without trading is an empty list.
- **KIS-CANDLE-34**: The result holds the candles in order, earliest start time first. No two candles have the same start time.
- **KIS-CANDLE-35**: If the candles of that day do not arrive in order from the most recent (taken across the responses of earlier requests as well: if a candle's start time is not earlier than that of the candle before it), the result is a `Decode` error.
- **KIS-CANDLE-36**: If `hts_kor_isnm` (the symbol name) is missing from `output1` or empty, the result is a `NotFound` error. This is checked before the shape of the other fields. This response has no symbol code.
- **KIS-CANDLE-37**: If a field in KIS-CANDLE-32 is missing, is not a string, is not in date, time or decimal notation, or is out of the type's range, the result is a `Decode` error. This also applies to a row that will be discarded for being a candle of another day. The error message contains only the field's name.
- **KIS-CANDLE-38**: If one of the several requests fails, that error is returned and the candles received so far are not. This also applies to daily, weekly, monthly and yearly candles.

## Errors

| Situation | Classification |
|---|---|
| Nonexistent symbol, or a symbol not traded on the chosen venue | `NotFound` |
| Symbol not on the Korean market, unknown venue | `Unsupported` |
| Date whose year is outside 1~9999 | `InvalidRequest` |
| Response field missing or differently shaped, response for another symbol, candles out of order, response that never ends | `Decode` |
| Anything else | Classification from [kis-http](kis-http.md) |

## Edge cases

- **The candle's date**: For a daily candle it is that day. For a weekly candle it is the first trading day of the week (Tuesday if Monday is a market holiday). For monthly and yearly candles it is the last trading day of the period, or the most recent trading day if the period has not ended. These are the values KIS returns, as is (Measured 2026-12-21).
- **Weekly and monthly candles straddling the range**: Whether a candle falls in the range is decided by the candle's date. Asking for monthly candles from March 10 to March 20 returns an empty list, because the March candle (dated March 31) is outside the range. To get a month's candle, include the last day of that month in the range.
- **Unfinished candle**: Today's daily candle and the candle of the current week, month or year hold the values up to the time of the query. During market hours the close is the last price.
- **Candle that goes missing**: When the end of the range is today, the oldest candle is missing from the response for monthly and yearly candles (Measured 2026-12-21). So the query does not stop when a response holds fewer than the 100 candles one response can carry; it keeps asking until a response with no candle inside the range arrives (KIS-CANDLE-11). The cost is about one extra request per query.
- **Number of requests and time taken**: Daily candles arrive 100 per request. Ten years of daily candles take about 26 requests, and on the paper server, where requests are 1 second apart, that is how long it takes. A range that needs more than 200 requests (about 80 years of daily candles) has to be split by the caller.
- **Range without trading**: A range containing only market holidays, a range that has not arrived yet, and a range before listing all return an empty list. This is not an error.
- **Hours that have minute candles**: On KRX (`J`), the day 2026-12-18 had 621 candles: 09:00 to 15:19, 15:30, and 16:00 to 19:59. NXT (`NX`) had 690, from 08:00 to 19:59. hoga does not filter by time of day and returns what it receives. Whether a candle arrives for a minute without trades has not been measured.
- **Unfinished minute candle**: When today's minute candles are queried during market hours, the last candle is the one still forming.
- **How far back minute candles go**: Minute candles from three months earlier (2026-09-21) could be queried. How far back this works has not been measured. The official documentation says one year.
- **`low <= open, close <= high`**: hoga does not check it. It passes on the broker's values as is.
- **Query that fails partway**: The candles received so far are not returned (KIS-CANDLE-38). This prevents partial candles from being mistaken for the whole.

## Verification

A fake server tests the shape of the request, the order of continued fetching, and the decoding of the response. The fixtures are measured responses reduced to their values. Against the real paper server, the `candles` example is used.

## Open questions

- Whether the response shape and the number of candles per response (100, 120) are the same on the live server.
- How consolidated (`UN`) daily, weekly, monthly and yearly candles arrive. Minute candles have been verified.
- Candles for a minute without trades, for a symbol under a trading halt, and on the first day of listing.
- Whether the oldest candle also goes missing after the market has closed.
- Whether the minute-candle response for a symbol not traded on NXT has the same shape as for a nonexistent symbol.
