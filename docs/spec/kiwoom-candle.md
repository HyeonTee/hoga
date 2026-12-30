# Kiwoom candles

- Status: Draft
- Related ADRs: ADR-0002, ADR-0004, ADR-0005, ADR-0010, ADR-0015
- Related specs: [core-types](core-types.md), [kiwoom-http](kiwoom-http.md), [kiwoom-quote](kiwoom-quote.md)
- Broker facts: "Candles" in [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-CANDLE-1~6, 10~12, 20~35, 37~39 |
| Not implemented | Unadjusted-price candles, minute candles longer than 1 minute, tick candles |

The numbering follows [kis-candle](kis-candle.md): a requirement with the same number covers the same subject at both brokers. KIWOOM-CANDLE-36 is not used; KIWOOM-CANDLE-24 covers a missing symbol for minute candles too.

## Scope

Covers:

- Daily, weekly, monthly and yearly candles for one domestic stock symbol at Kiwoom Securities, queried by a date range
- One day of 1-minute candles for one domestic stock symbol
- Choosing between a venue (KRX, NXT) and consolidated data
- Continuing to fetch a range that does not fit in one response

Does not cover:

- Unadjusted prices. Only adjusted prices are returned.
- Minute candles of 3, 5, 10, 15, 30, 45 and 60 minutes, and tick candles. Kiwoom provides them; they are left for a later version.
- Turnover of minute candles. The minute response has none.
- Realtime candles.

Following ADR-0002, `Candle`, `MinuteCandle` and `CandlePeriod` live in `hoga-kiwoom` for now, with the same shape as those of `hoga-kis`. They move up to `hoga-core` when the common interface is extracted.

## Public API

```rust
impl<M: Mode> Kiwoom<M> {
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

- **KIWOOM-CANDLE-1**: The four methods are available in every mode. The future is `Send`, and dropping it partway does not corrupt the client's state.
- **KIWOOM-CANDLE-2**: `candles(symbol, period, dates)` is the same as `candles_on(symbol, Venue::Krx, period, dates)`, and `minute_candles(symbol, date)` is the same as `minute_candles_on(symbol, Venue::Krx, date)` (ADR-0004).
- **KIWOOM-CANDLE-4**: A symbol that is not on the Korean market, or a venue, quote source or candle period this version does not know, returns an `Unsupported` error without sending a request. The value of `stk_cd` is the same as in KIWOOM-QUOTE-4.
- **KIWOOM-CANDLE-5**: If the year of a date is not between 1 and 9999 inclusive, an `InvalidRequest` error is returned without sending a request. This applies to both ends of the range and to the date of minute candles.

### Request for daily, weekly, monthly and yearly candles

- **KIWOOM-CANDLE-3**: The request is `POST /api/dostk/chart`, and it is sent as a query. The API ID is `ka10081` for `Day`, `ka10082` for `Week`, `ka10083` for `Month` and `ka10094` for `Year`. The body is a JSON object with `stk_cd`, `base_dt` (the end of the range, `YYYYMMDD`; candles are returned from this day backwards) and `upd_stkpc_tp` (`1`, adjusted price). Retry, rate limit and token handling follow [kiwoom-http](kiwoom-http.md).
- **KIWOOM-CANDLE-6**: If the start of the range is later than its end, an empty list is returned without sending a request.
- **KIWOOM-CANDLE-10**: While a response offers a next page (KIWOOM-HTTP-36) and holds no candle older than the start of the range, the next page is requested (KIWOOM-HTTP-39). This also applies to minute candles, where "older than the start of the range" means a candle of a day before the requested one.
- **KIWOOM-CANDLE-11**: The query finishes when a response offers no next page, or holds a candle older than the start of the range.
- **KIWOOM-CANDLE-12**: If one query has sent 200 requests and still has not finished, the result is a `Decode` error. This also applies to minute candles.

### Response for daily, weekly, monthly and yearly candles

- **KIWOOM-CANDLE-20**: The rows are in a list named after the period: `stk_dt_pole_chart_qry` for `Day`, `stk_stk_pole_chart_qry` for `Week`, `stk_mth_pole_chart_qry` for `Month` and `stk_yr_pole_chart_qry` for `Year`. For each row, the following fields are read to build a `Candle`. No other field is read, and a missing or differently shaped one has no effect.

  | `Candle` | Response field |
  |---|---|
  | `date` | `dt` (`YYYYMMDD`) |
  | `open` | `open_pric` |
  | `high` | `high_pric` |
  | `low` | `low_pric` |
  | `close` | `cur_prc` |
  | `volume` | `trde_qty` |
  | `turnover` | `trde_prica` (KIWOOM-CANDLE-39) |

- **KIWOOM-CANDLE-39**: `trde_prica` of a daily candle is in millions of won, and that of a weekly, monthly or yearly candle is in won. `turnover` is in won for every period: the daily value is the reported number followed by six zeros.
- **KIWOOM-CANDLE-21**: The result holds the candles in order, earliest date first. No two candles have the same date.
- **KIWOOM-CANDLE-22**: A candle whose date is outside `dates` is discarded.
- **KIWOOM-CANDLE-23**: If the rows do not arrive in order from the most recent (taken across the pages: if a row's date is not earlier than that of the row before it), the result is a `Decode` error. This applies to rows outside the range as well.
- **KIWOOM-CANDLE-24**: When the result would be an empty list, hoga first asks for the quote of the symbol from the same quote source (KIWOOM-QUOTE-3, 4). If that says the symbol does not exist (KIWOOM-QUOTE-14), the result is a `NotFound` error; otherwise it is the empty list. Kiwoom answers a symbol that does not exist the same way as a range without trading, so the candle response alone cannot tell them apart. A result with at least one candle sends no such request. This also applies to minute candles.
- **KIWOOM-CANDLE-25**: If the response's `stk_cd` differs from the value that was sent, venue suffix included, or is missing, the result is a `Decode` error. This also applies to minute candles.
- **KIWOOM-CANDLE-26**: If a field in KIWOOM-CANDLE-20 is missing, is not a string, is not in date or decimal notation, or is out of the type's range, the result is a `Decode` error. A price may carry one direction prefix (KIWOOM-QUOTE-12), which is dropped; `trde_qty` and `trde_prica` may carry no sign. This also applies to a candle that will be discarded for being outside the range. The error message contains only the field's name, not its value. Values are converted from the string straight to a decimal type (ADR-0005).
- **KIWOOM-CANDLE-27**: If the list of KIWOOM-CANDLE-20 for the requested period is missing or is not an array, or if a row is not an object, the result is a `Decode` error. This also applies to minute candles and their list.
- **KIWOOM-CANDLE-28**: `Candle` and `MinuteCandle` are `Clone`, `Debug`, `PartialEq` and `Eq`, and `CandlePeriod` adds `Copy` and `Hash` to those. All are `#[non_exhaustive]`.
- **KIWOOM-CANDLE-29**: A row in which every field that is read is an empty string is skipped. Kiwoom sends one such row when it has nothing to send. A row in which only some of those fields are empty falls under KIWOOM-CANDLE-26. This also applies to minute candles.

### Minute candles

- **KIWOOM-CANDLE-30**: The request is `POST /api/dostk/chart` with the API ID `ka10080`, and it is sent as a query. The body is a JSON object with `stk_cd`, `tic_scope` (`1`, one minute), `upd_stkpc_tp` (`1`) and `base_dt` (the date, `YYYYMMDD`; candles are returned from the end of this day backwards).
- **KIWOOM-CANDLE-31**: Paging follows KIWOOM-CANDLE-10 and 11: it goes on until a response offers no next page or holds a candle of a day before the requested one.
- **KIWOOM-CANDLE-32**: For each row of `stk_min_pole_chart_qry`, the following fields are read to build a `MinuteCandle`. `start` is the instant obtained by reading `cntr_tm` as Korean time (KST) (ADR-0015). Prices carry a direction prefix, which is dropped.

  | `MinuteCandle` | Response field |
  |---|---|
  | `start` | `cntr_tm` (`YYYYMMDDHHmmss`) |
  | `open` | `open_pric` |
  | `high` | `high_pric` |
  | `low` | `low_pric` |
  | `close` | `cur_prc` |
  | `volume` | `trde_qty` |

- **KIWOOM-CANDLE-33**: A candle whose day, in Korean time, is not the requested day is discarded. The result for a day without trading is an empty list (subject to KIWOOM-CANDLE-24).
- **KIWOOM-CANDLE-34**: The result holds the candles in order, earliest start time first. No two candles have the same start time.
- **KIWOOM-CANDLE-35**: If the rows do not arrive in order from the most recent (taken across the pages: if a row's start time is not earlier than that of the row before it), the result is a `Decode` error.
- **KIWOOM-CANDLE-37**: If a field in KIWOOM-CANDLE-32 is missing, is not a string, is not in time or decimal notation, or is out of the type's range, the result is a `Decode` error. This also applies to a row that will be discarded for being a candle of another day. The error message contains only the field's name.
- **KIWOOM-CANDLE-38**: If one of the several requests fails, the request of KIWOOM-CANDLE-24 included, that error is returned and the candles received so far are not. This also applies to daily, weekly, monthly and yearly candles.

## Errors

| Situation | Classification |
|---|---|
| Nonexistent symbol, or a symbol not traded on the chosen venue | `NotFound` |
| Symbol not on the Korean market, unknown venue | `Unsupported` |
| Date whose year is outside 1~9999 | `InvalidRequest` |
| Response field missing or differently shaped, response for another symbol, candles out of order, response that never ends | `Decode` |
| Anything else | Classification from [kiwoom-http](kiwoom-http.md) |

## Edge cases

- **The candle's date**: For a daily candle it is that day. For a weekly, monthly or yearly candle it is the first trading day of the period (`20261214` for a week, `20261201` for a month, `20260102` for a year). These are the values Kiwoom returns, as is (Measured 2026-12-22). `hoga-kis` returns the last trading day for monthly and yearly candles; the common interface has to settle this.
- **A weekly candle cut off by the range**: The candle of the week that contains the end of the range holds only the trading up to that end. Asking for the week of 2026-12-14 with a range ending on Tuesday the 15th gave a volume of 36 million, and with a range ending on Friday the 18th, 89 million (Measured 2026-12-22). Monthly and yearly candles were not cut off: a range ending on 2026-11-05 gave the whole of November. hoga passes on what it receives. To get whole weeks, end the range on the last day of a week.
- **Weekly and monthly candles straddling the range**: Whether a candle falls in the range is decided by the candle's date, the first trading day of its period. A range from March 10 to March 20 holds no monthly candle.
- **Unfinished candle**: Today's daily candle and the candle of the current week, month or year hold the values up to the time of the query. During market hours the close is the last price.
- **A range that ends in the future**: A `base_dt` a few days ahead, up to the end of the year, was answered as if it were today. One in the next year got the empty row (Measured 2026-12-22). Either way a range that lies wholly in the future holds no candle, and KIWOOM-CANDLE-24 returns an empty list for a symbol that exists.
- **Number of requests and time taken**: One response carries 600 daily, 300 weekly, 240 monthly or 30 yearly candles. Ten years of daily candles take 5 requests, one second apart by default. A query always starts at the end of the range, so an old range costs no more than a recent one of the same length.
- **Range without trading**: A range containing only market holidays, a range that has not arrived yet, and a range before listing all return an empty list, after one extra request for the quote (KIWOOM-CANDLE-24).
- **Daily turnover**: Because Kiwoom reports it in millions of won, the last six digits of a daily candle's `turnover` are always zero. Whether the reported number is rounded or cut is not known.
- **Close of a past day**: Kiwoom's daily close can differ from that of KIS for the same day and venue (`177800` against `178100` for KRX on 2026-12-18); the reason is not known. hoga passes on each broker's value.
- **Hours that have minute candles**: On KRX, 2026-12-18 had 622 candles ending at 19:59, and 2026-12-22 had 382 by 15:40, from 09:00 to 15:19, then 15:30 and 15:35. hoga does not filter by time of day and returns what it receives.
- **A day without trading**: Asking for a Saturday returns the candles of the Friday before, which are discarded (KIWOOM-CANDLE-33), so the result is an empty list.
- **Unfinished minute candle**: When today's minute candles are queried during market hours, the last candle is the one still forming.
- **How far back minute candles go**: Minute candles from one year earlier (2025-12-22) could be queried. How far back this works has not been measured.
- **`low <= open, close <= high`**: hoga does not check it. It passes on the broker's values as is.
- **Query that fails partway**: The candles received so far are not returned (KIWOOM-CANDLE-38). This prevents partial candles from being mistaken for the whole.

## Verification

A fake server tests the shape of the request, the paging, and the decoding of the response. The fixtures follow measured responses. Against the real paper server, the `candles` example is used.

## Open questions

- Whether the response shape and the number of candles per response are the same on the live server.
- Why a weekly candle is cut off at `base_dt` while monthly and yearly candles are not, and whether that is intended.
- Candles for a minute without trades, for a symbol under a trading halt, and on the first day of listing.
- How far back each query reaches.
- Whether a row can arrive with a date later than `base_dt`.
