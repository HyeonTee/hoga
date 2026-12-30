# Toss candles

- Status: Draft
- Related ADRs: ADR-0003, ADR-0004, ADR-0010, ADR-0015, ADR-0022
- Related specs: [core-market](core-market.md), [core-support](core-support.md), [toss-http](toss-http.md)
- Broker facts: [docs/brokers/toss.md](../brokers/toss.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | TOSS-CANDLE-1~8, 10~20 |
| Not offered | Weekly, monthly and yearly candles, unadjusted prices, minute candles longer than 1 minute |

The numbering is this spec's own.

## Scope

Covers the daily candles of a range of dates and the 1-minute candles of one day, for one Korean symbol on the consolidated feed. It does not cover US symbols.

Toss Securities has one candle query with two intervals, `1d` and `1m`. It returns at most 200 candles, newest first, and names the next page by a time in the body.

## Public API

```rust
impl<M: LiveMode> Toss<M> {
    /// Consolidated daily candles whose date falls in `dates`, oldest first.
    pub async fn candles(&self, symbol: Symbol, period: CandlePeriod, dates: RangeInclusive<Date>) -> Result<Vec<Candle>>;
    pub async fn candles_on(&self, symbol: Symbol, source: impl Into<QuoteSource>, period: CandlePeriod, dates: RangeInclusive<Date>) -> Result<Vec<Candle>>;
    /// All consolidated 1-minute candles of that day, oldest first.
    pub async fn minute_candles(&self, symbol: Symbol, date: Date) -> Result<Vec<MinuteCandle>>;
    pub async fn minute_candles_on(&self, symbol: Symbol, source: impl Into<QuoteSource>, date: Date) -> Result<Vec<MinuteCandle>>;
}
```

## Requirements

### Common

- **TOSS-CANDLE-1**: The methods are available in both modes. Their futures are `Send`.
- **TOSS-CANDLE-2**: The methods without a source use `QuoteSource::Consolidated`. A source other than `Consolidated`, a symbol that is not on the Korean market, or a period other than `CandlePeriod::Day` returns an `Unsupported` error without sending a request. `market_data_support` reports the same scope.
- **TOSS-CANDLE-3**: Each request is `GET /api/v1/candles` with `symbol`, `interval` (`1d` or `1m`), `count=200`, `adjusted=true` and, except where stated, `before`. It is sent as a query in the group `MARKET_DATA_CHART`.
- **TOSS-CANDLE-4**: `before` is written in ISO 8601 with the offset `+09:00`, and its `+` is percent-encoded (TOSS-HTTP-5). A `nextBefore` of a response is sent back as it was received.
- **TOSS-CANDLE-5**: Paging continues while the response has a `nextBefore` that is not `null` and the oldest candle read so far is not older than the range. A `nextBefore` that is not earlier than the `before` just sent, or more than 100 requests in one call, is a `Decode` error: the server is not moving back in time.
- **TOSS-CANDLE-6**: Prices must be whole numbers of won greater than zero and `volume` a whole number of shares that is not negative, as strings in decimal notation. A candle whose high is below its low, or whose open or close is outside them, is a `Decode` error. So is a `currency` other than `KRW`.
- **TOSS-CANDLE-7**: The result is in ascending order of time with no two candles of the same time. Candles of two pages that share a time (the page boundary is inclusive) are returned once.
- **TOSS-CANDLE-8**: When the broker responds with an error, the classification from [toss-http](toss-http.md) is returned as is. If any request of a call fails, the call fails and returns no partial list.

### Daily candles

- **TOSS-CANDLE-10**: A range whose start is after its end is an `InvalidRequest` error without a request.
- **TOSS-CANDLE-11**: The first request sends `before` as midnight Korean time at the start of the day after the range's end, so that the candle of the end date is included whatever time of day the server stamps it with.
- **TOSS-CANDLE-12**: The date of a candle is the date of its `timestamp` in Korean time. The documented time of day is local midnight; another time of day is accepted.
- **TOSS-CANDLE-13**: Candles dated outside the range are dropped. Reading stops at the first page whose oldest candle is dated before the range's start.
- **TOSS-CANDLE-14**: `Candle::turnover` is `None`; the response has no turnover (ADR-0022).

### Minute candles

- **TOSS-CANDLE-15**: The first request sends `before` as midnight Korean time at the start of the day after `date`.
- **TOSS-CANDLE-16**: The `timestamp` of a 1-minute candle is the end of its minute. `MinuteCandle::start` is that time minus 60 seconds, as at the other brokers.
- **TOSS-CANDLE-17**: Candles whose `start` is not on `date` in Korean time are dropped. Reading stops at the first page whose oldest candle starts before `date`.
- **TOSS-CANDLE-18**: Candles with a volume of zero are returned as the server sent them. The server fills minutes without trades with the previous price.
- **TOSS-CANDLE-19**: A day without trading returns an empty list, not an error.
- **TOSS-CANDLE-20**: A `timestamp` that cannot be read as an ISO 8601 time with an offset is a `Decode` error.

## Errors

| Situation | Classification |
|---|---|
| A source, period or symbol outside the scope | `Unsupported`, nothing sent |
| A reversed range | `InvalidRequest`, nothing sent |
| `stock-not-found` | `NotFound` |
| A candle that cannot be read; paging that does not move back | `Decode` |
| Anything else | Classification from [toss-http](toss-http.md) |

## Edge cases

- **Number of requests**: A day of 1-minute candles of a symbol traded on NXT is 720 candles (08:01 to 20:00), four requests. A year of daily candles is two.
- **Daily and minute volumes differ**: The daily candle counts every kind of trade; the 1-minute candles count some. The FAQ lists which.
- **The closing auction**: The trade of the opening auction is in the candle that ends at 09:01 and that of the closing auction in the one that ends at 15:31. For a symbol not traded on NXT the candle ending at 15:30 can change until 16:00.
- **Today's candle**: It changes until the session ends.
- **Corrections**: The broker says Korean candles are not corrected afterwards; adjusted prices change with corporate actions.

## Verification

A fake server tests the shape of the requests, the order of paging and the decoding of the responses.

## Open questions

- Whether `before` for a daily candle compares against local midnight exactly, which TOSS-CANDLE-11 avoids depending on.
- How far back each interval goes.
