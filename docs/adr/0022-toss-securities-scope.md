# ADR-0022: Support Toss Securities for Korean stocks, and let the common types say what a broker does not give

- Status: Accepted
- Date: 2026-12-30

## Context

Toss Securities is the third broker (v0.3). Its Open API differs from KIS and Kiwoom in ways that touch the common interface (facts and sources in [`docs/brokers/toss.md`](../brokers/toss.md)):

- There is no paper trading server and no call that validates an order without placing it. Orders can only be checked against the live server.
- One API serves Korean and US stocks. The common types of `hoga-core` describe Korean stocks: whole-share quantities, prices and amounts in won.
- It gives less per call. The price query returns the last price and its time only, and the FAQ states that the base price and the change of a symbol are not offered per symbol. There is no call for the deposit or the total assets of an account, and the buying power query returns one cash amount. Candles carry no turnover, and a realtime trade is a price, a quantity and a time.
- Korean market data is the consolidated feed of KRX and NXT only, and orders go through consolidated routing only.
- An order may carry a `clientOrderId`. Sending the same request again within 10 minutes returns the first result instead of placing a second order, and the order list does not show that ID.
- Accounts are listed by a call, and each call on an account names it by a number (`accountSeq`) in a header.
- It also has conditional orders (`SINGLE`, `OCO`, `OTO`).

ADR-0003 says a broker implements the traits for what it can do and reports the rest through the supported scope. ADR-0007 says an order is never sent twice. The rule agreed for v0.2 was one common type per concept, with a value only some brokers give as an `Option`.

## Decision

1. **Korean stocks only in v0.3.** `hoga-toss` takes Korean symbols. US stocks need currencies, fractional quantities and orders by amount in `hoga-core`, which is designed separately. Until then they are reachable through raw calls (ADR-0021).
2. **No conditional orders in v0.3.** They are outside the common interface and reachable through raw calls.
3. **Modes are `LiveReadOnly` and `LiveTrading`.** There is no `Paper` mode because there is no paper server. The builder starts without a mode and has no `build()` until `.live()` is called, which gives `LiveReadOnly`; `.allow_live_orders()` then gives `LiveTrading`, as at the other brokers (ADR-0006).
4. **Orders are verified by the user on the live server before the release.** The implementation is written from the official spec and tested against a fake server. An example runs one share through place, amend and cancel; the user runs it once, and the result is recorded in `docs/brokers/toss.md` as `Measured`. Nobody else sends orders to the live server.
5. **An order whose outcome is unknown is looked up, not resent.** `find_orders` reads the order list and matches the terms and the time, as for KIS and Kiwoom. hoga does not send `clientOrderId` in v0.3. Asking again with the same ID may be added later as a separate call, after its behaviour has been measured; ADR-0007 is unchanged.
6. **The common types say what a broker does not give.** In `hoga-core` 0.3.0 these fields become `Option`, `None` from Toss Securities:
   - `Quote`: `change`, `change_rate`, `open`, `high`, `low`, `base_price`, `upper_limit`, `lower_limit` and `volume`. `symbol`, `source` and `price` stay required.
   - `OrderBook`: `total_ask_quantity` and `total_bid_quantity`.
   - `Candle::turnover`.
   - `Trade`: `change`, `change_rate`, `volume` and `turnover`.
   - `Balance`: `deposit` and `total_assets`.
   - `Position::orderable_quantity`.
   - `BuyingPower`: `cash`, `quantity`, `unit_price`, `margin_amount` and `margin_quantity`.
   - `OrderRecord::name`.
   - `OrderUpdate::time`.
   This breaks code that reads those fields from KIS and Kiwoom, which now unwraps a `Some`. The list is settled when the specs of the features are written; a field found later follows the same rule.
7. **A query is not padded with other calls to fill its fields.** `quote` calls the price query once and does not add the price limits or today's candle to it. Price limits get a method of their own on `Toss`. The symbol list is different: it is a listing that spans several calls at every broker, and at Toss Securities it reads the details of the listed symbols too, so that `ListedSymbol::nxt` stays a plain `bool`.
8. **Accounts**: `Toss::accounts()` lists the accounts of the key, and `Toss::account(seq)` returns a `TossAccount` without a network call, so a program that stored the number does not list accounts on every start.
9. **A call that names no quote source uses the broker's default source.** `quote`, `order_book`, `candles` and `minute_candles` of the common traits meant KRX (ADR-0004). They now mean the default of the broker: KRX at KIS and Kiwoom, as before, and the consolidated feed at Toss Securities, which has no other. The `source` of the result says which it was, and `quote_on` and its siblings still name a source. ADR-0004 is amended in the commit that implements this.
10. **An order that names no routing goes by the broker's default routing.** `Order::routing()` returns an `Option`; `None`, the default, means the default of the broker: KRX at KIS and Kiwoom, as before, and consolidated routing at Toss Securities, which has no other. The `OrderRef` returned says which it was. An order that names a routing with `.on(venue)` or `.smart()` is held to it, and is `Unsupported` where the broker does not offer it.
11. **hoga does not confirm high-value orders in v0.3.** Toss Securities refuses an order of 100 million won or more unless the request confirms it. hoga does not send the confirmation, so such an order is refused with the broker's code; it can be sent with a raw call.
12. **A fill is worked out from two snapshots.** A realtime order event of Toss Securities is the whole order as it stands, with the filled quantity and amount so far; KIS and Kiwoom send each fill. `hoga-toss` keeps the last totals of each order while the connection lasts and reports `OrderEvent::Filled` with the difference: the quantity filled since the previous event of that order, at the amount of the difference divided by that quantity. An order first seen partly filled is reported as one fill of everything so far. `OrderUpdate` also gains `filled_quantity`, the total so far, as an `Option` that only Toss Securities fills, and `OrderUpdate::time` becomes an `Option`, because these events carry no time of their own.

## Consequences

- A program written against the traits must handle `None` where it used to get a value; the supported scope does not cover fields, so the documentation of each field says which brokers give it.
- `Routing::Krx`, `Routing::Nxt`, `QuoteSource::Krx` and `QuoteSource::Nxt` are outside the supported scope of Toss Securities.
- Two programs that share a key must share the token store: issuing a token invalidates the previous one.
- The daily server check (ADR-0020) cannot cover orders for Toss Securities, and can cover its queries only with a live key in read-only mode.
- Open, to be settled in the specs: how `amend` supplies the quantity Toss requires for a Korean order, how order events map to `OrderUpdate`, and how the rate limiter uses the limit headers.
