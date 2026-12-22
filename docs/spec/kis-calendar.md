# KIS market calendar

- Status: Draft
- Related ADRs: ADR-0002, ADR-0006, ADR-0010, ADR-0015
- Related specs: [kis-http](kis-http.md), [kis-client](kis-client.md)
- Broker facts: "Market calendar" in [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-CAL-1~9 |
| Not implemented | Market hours, early closes and late opens, the calendars of overseas markets |

## Scope

Covers:

- Querying, for a range of dates, whether the domestic stock market of Korea Investment & Securities (KIS) opens on each day

Does not cover:

- The hours of a session, or days on which they differ (a late open, an early close). The query does not report them.
- Caching. KIS asks that the calendar be queried about once a day; keeping the result is left to the caller.
- The paper server, which does not answer this query.

Following ADR-0002, `MarketDay` lives in `hoga-kis` for now.

## Public API

```rust
impl<M: Mode<Environment = LiveEnvironment>> Kis<M> {
    pub async fn market_days(&self, dates: RangeInclusive<Date>) -> Result<Vec<MarketDay>>;
}

#[non_exhaustive]
pub struct MarketDay {
    pub date: Date,
    pub open: bool,
    pub business_day: bool,
    pub settlement_day: bool,
}
```

## Requirements

- **KIS-CAL-1**: `market_days()` exists on clients of the live modes only. The paper server rejects the query (`EGW02006`), so a paper client does not have the method and code that calls it does not compile.
- **KIS-CAL-2**: The request is `GET /uapi/domestic-stock/v1/quotations/chk-holiday` with the `tr_id` `CTCA0903R` and the query `BASS_DT` (the first date wanted, `YYYYMMDD`), `CTX_AREA_NK` and `CTX_AREA_FK` (both empty).
- **KIS-CAL-3**: A range of more than 366 days, or one with a year outside 1 to 9999, returns an `InvalidRequest` error without sending anything. A range whose start is after its end returns an empty list without sending anything.
- **KIS-CAL-4**: A response holds 24 days. For a longer range, further requests are sent, each with `BASS_DT` set to the day after the last one received, until the end of the range is reached; days past the end are dropped. The continuation position of the response is not used: KIS reports a next page on every response, without end. If the range is still not covered after 32 requests, the error is `Decode`.
- **KIS-CAL-5**: Each request is a query in the sense of [kis-http](kis-http.md): it is retried by the configured policy and passes through the rate limiter.
- **KIS-CAL-6**: The result has one `MarketDay` per calendar day of the range, oldest first, weekends and holidays included. `date` is `bass_dt`, `open` is `opnd_yn`, `business_day` is `bzdy_yn` and `settlement_day` is `sttl_day_yn`, where `Y` is true and `N` is false. `tr_day_yn` is not read: it was `Y` on every day measured, weekends included.
- **KIS-CAL-7**: A response without days, an element that is not an object, a date that is not on the calendar, or a flag that is neither `Y` nor `N` is a `Decode` error that names the field and not its value.
- **KIS-CAL-8**: The days of a response must start at the date asked for and follow one another without a gap or a repeat; otherwise the error is `Decode`. The caller can therefore index the result by date.
- **KIS-CAL-9**: `MarketDay` is `Clone`, `Copy`, `Debug`, `PartialEq`, `Eq` and `#[non_exhaustive]`. The future is `Send`, and dropping it midway leaves the client usable.

## Errors

| Situation | Classification |
|---|---|
| Range longer than 366 days; year outside 1 to 9999 | `InvalidRequest` |
| Response without the expected shape; days out of order; range not covered after 32 requests | `Decode` |

## Edge cases

- **The year-end closing day**: 2026-12-31 was a business day on which the market does not open. Read `open` to decide whether orders can be placed.
- **Today**: The query says whether the market opens on a day, not whether it is open now.
- **Far in the future**: KIS answers for any date. How far ahead holidays are filled in correctly has not been measured, so a day far ahead that reads as open may yet become a holiday.

## Verification

A fake server in the tests returns responses with the shape measured on the live server. Against the real live server, the `market_days` example is used; it sends one request.

That a paper client does not have the method (KIS-CAL-1) is shown by a `compile_fail` example on `market_days`.

## Open questions

- How far ahead the calendar is reliable.
- Whether temporary holidays announced late appear at once.
