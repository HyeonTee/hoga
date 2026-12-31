# Changelog

Notable changes to the crates of this repository. The crates share one version number and follow [Semantic Versioning](https://semver.org/); before 1.0, a minor version may change the public API.

## Unreleased

The common types now say what a broker does not give (ADR-0022). Toss Securities answers some queries with less than KIS and Kiwoom do, so a value not every broker gives became an `Option`. KIS and Kiwoom still give every one of them: where a field below became an `Option`, they return `Some`.

- **Breaking** for every crate: `Quote` keeps `symbol`, `source` and `price` as plain fields; `change`, `change_rate`, `open`, `high`, `low`, `base_price`, `upper_limit`, `lower_limit` and `volume` are an `Option`. `Quote::new` takes the three plain fields, and each of the others has a `with_*` method
- **Breaking**: `OrderBook::total_ask_quantity` and `total_bid_quantity` are an `Option`, set with `with_totals`. `Candle::turnover` is an `Option`, set with `with_turnover`. `Trade::change`, `change_rate`, `volume` and `turnover` are an `Option`
- **Breaking**: `Balance::deposit` and `total_assets` are an `Option`. `Position::orderable_quantity` is an `Option`. `BuyingPower::cash`, `quantity`, `unit_price`, `margin_amount` and `margin_quantity` are an `Option`; `BuyingPower::new` takes the symbol and the amount
- **Breaking**: `OrderRecord::name` is an `Option<String>`. `OrderUpdate::time` is an `Option`, and `OrderUpdate` gains `filled_quantity`, the quantity filled so far, `None` from KIS and Kiwoom
- **Breaking**: `Order::routing()` returns an `Option<Routing>`. An order that names no routing holds none and goes by the broker's default routing, which is KRX at KIS and Kiwoom, as before. `TradingSupport::default_routing` says which it is, and `TradingSupport::order` judges such an order by it
- `OrderRef::new` takes an order number of 1 to 256 visible ASCII characters, where it took 1 to 20 digits: the order IDs of Toss Securities are opaque tokens. Every number it took before it still takes. `hoga-kis` and `hoga-kiwoom` now check for themselves that a reference holds the digits they issue, and refuse an amend or a cancel of any other reference with `InvalidRequest` before sending
- The short forms of the common interface (`quote`, `order_book`, `candles`, `minute_candles`, `trades`, `order_books`) use the broker's default source instead of always KRX. It is KRX at KIS and Kiwoom, so nothing changes for them. `MarketDataSupport::default_source` and `RealtimeMarketData::default_source` say which it is
- `hoga-test`: the fake broker fills `OrderUpdate::filled_quantity`
- `hoga-transport`: a `Mutation` carries its method, its full address and its own headers, as a `Query` does, and its body is optional, so a broker can put an order ID in the path, name the account in a header, and cancel with a `DELETE`
- `hoga-core`: `LiveMode`, implemented by the modes of the live environment (`LiveReadOnly`, `LiveTrading`). A broker without a paper server bounds its client's mode with it
- The feature `toss` of `hoga`, which offers `hoga-toss` as `hoga::toss`
- `hoga-toss`, a new crate for Toss Securities (ADR-0022). Its queries and realtime trades and order books are checked against the live server; orders and order events against a fake server only. It holds the credentials, the access token, the client and its builder (`Toss`, `TossBuilder`, `Credentials`), accounts (`Toss::accounts`, `Toss::account`, `TossAccount`, `AccountSeq`), market data for Korean symbols on the consolidated feed (`quote`, `quotes`, `price_limits`, `order_book`, `candles`, `minute_candles`, `symbols`), an account's `portfolio`, `sellable_quantity` and `buying_power`, orders (`place`, `amend`, `cancel`, `orders`, `find_orders`), and a realtime connection (`Toss::realtime`, `Realtime`, `TossOrders`) for trades, order books and the order events of an account. A `TossAccount` implements the common traits, so one with order permission is a `Broker`; `market_data_support` and `trading_support` say what Toss Securities takes. Raw calls (ADR-0021) reach the rest of its API, US stocks and conditional orders among it: `raw_query` on `Toss` and `TossAccount`, and `raw_mutation` on a `TossAccount` with order permission, a `POST` or a `DELETE` sent exactly once. The caller names the rate limit group with `ApiGroup` and fills an ID in the path with `path_value`; `RawResponse::decode` reads the `result` member. The examples `toss_raw`, `toss_realtime` and `toss_order` run against the live server. Toss Securities has no paper server, so the builder has no mode until `.live()` is called

To migrate: where the compiler reports an `Option`, a program that uses KIS or Kiwoom alone can take the value with `?` or `if let Some(..)`; a program written against the common interface should decide what to do when a broker does not give it.

## 0.2.1 (2026-12-29)

- Raw calls (ADR-0021): `raw_query` and `raw_mutation` on `Kis` and `Kiwoom` call a broker API hoga has no method for, with hoga's token, rate limiter, retries and error classification. New types `RawQuery`, `RawMutation` and `RawResponse` in both broker crates, and `RawPage` in `hoga-kiwoom`. Request bodies are `impl Serialize` and responses are read with `decode::<T: Deserialize>()` or `text()`. A mutation is sent exactly once and exists only in the modes that may order
- `hoga-transport`: `Raw::body`, `Raw::sent_at` and `Transport::mutate_undecoded`
- `hoga-transport`: `realtime::run` and `realtime::Session`, the loop that keeps a realtime connection alive. `hoga-kis` and `hoga-kiwoom` now share it; their behaviour is unchanged
- `hoga-kis` and `hoga-kiwoom` require the exact version of `hoga-transport`, which makes no compatibility promise between releases

## 0.2.0 (2026-12-28)

- `hoga-transport`, a new crate for what the broker crates share below their public API. It holds obtaining and refreshing access tokens and the HTTP transport (connections, timeouts, sending an order once, retries), which `hoga-kis` and `hoga-kiwoom` now take from it; nothing changes for users of those crates. It is not meant for use by programs and may break compatibility in any release
- The market data types are now defined once, in `hoga-core`, and every broker crate returns the same ones: `Quote`, `OrderBook`, `Level`, `Candle`, `MinuteCandle`, `CandlePeriod`, `Trade` and `Side`. `hoga-kis` re-exports them under the same names. Each has a `new` constructor, and a value only some brokers give is an `Option` set with a `with_*` method
- The account types are defined once, in `hoga-core`, too: `Portfolio`, `Balance`, `Position` and `BuyingPower`. `Portfolio` can now be serialized
- The order types are defined once, in `hoga-core`, too: `Order`, `OrderBuilder`, `OrderType`, `OrderRef`, `OrderKind`, `OrderRecord`, `OrderUpdate` and `OrderEvent`. `OrderType` can now be serialized, and `OrderEvent` gains `Confirmed`, which KIS does not send
- The common interface (ADR-0003): the traits `MarketData`, `Account`, `Trading`, `RealtimeMarketData` and `RealtimeOrders`, and `Broker` for the first three together, are in `hoga-core` and are implemented by `hoga-kis` and `hoga-kiwoom`, so code written against them runs on either broker. Each has a `dyn` companion (`DynBroker` and so on) for choosing a broker at run time; a `Box<dyn DynBroker>` is itself a `Broker`. The methods of the clients stay as they are and need no trait in scope
- `hoga`, the entry crate (ADR-0016): the common types and traits at its root, and each broker crate as a module behind a feature of the same name (`hoga::kis`, `hoga::kiwoom`). No broker is on by default
- The supported scope (ADR-0003): `MarketData::market_data_support` and `Trading::trading_support` return a `MarketDataSupport` and a `TradingSupport`, which answer whether a quote source, a candle period, a routing or an order type is taken (`support.routing(Routing::Smart)`, `support.order(&order)`), so a program can ask before it calls. The clients have the same methods without a trait in scope
- **Breaking** for `hoga-kis`: an order for NXT on paper trading is not sent. `place` returns an `Unsupported` error that reports the order as not placed; it used to be sent and refused by KIS as `OrderRejected`
- `hoga-test`, a new crate with `FakeBroker`: a broker in memory that implements every common trait, for testing code written against them without an account. A test gives it cash and prices; orders fill by the price or by hand, the balance, the order history and the realtime updates follow, and a call can be made to fail or to lose its reply (the `OrderOutcomeUnknown` case).
- **Breaking** for `hoga-kis`: order updates are subscribed to with `realtime.orders(hts_id)?.order_updates()`. `Realtime::order_updates(hts_id)` is gone; the HTS ID is checked by `orders`, which returns a `KisOrders`
- The symbol list types are defined once, in `hoga-core`, too: `ListedSymbol`, `SymbolState`, `Listing`, `SecurityKind` and `TradingWarning`. `hoga-kis` re-exports them with or without the `symbols` feature
- **Breaking** for `hoga-kis`: `ListedSymbol::isin` is an `Option<String>` (KIS always gives it). `ListedSymbol` gains `listed_on`, `shares`, `base_price` and `state`, all `None` from KIS, and they appear as `null` in its JSON, where `isin` now comes after `nxt`
- **Breaking** for `hoga-kis`: `OrderRef::new` takes the symbol, the number and the routing, and the branch number is set with `with_branch`; `branch()` returns an `Option`. Amending or cancelling with a reference that has no branch number is an `InvalidRequest` error. `OrderRecord::filled_amount`, `canceled_quantity` and `rejected_quantity` are an `Option` (KIS always gives them). `OrderUpdate::account` and `branch` are an `Option` (KIS always gives them), and `OrderUpdate` gains `open_quantity`, `None` from KIS
- **Breaking** for `hoga-kis`: what acts on an account moved from `Kis` to `KisAccount`, which `Kis::account(id)` returns: `portfolio`, `buying_power`, `place`, `amend`, `cancel`, `orders` and `find_orders`. None of them takes an account argument now, and the format of the account number is checked once, by `Kis::account`. To migrate, replace `kis.portfolio(&id)` with `kis.account(id)?.portfolio()`, and keep the `KisAccount` if you make several calls
- **Breaking** for `hoga-kis`: `OrderRef` holds the symbol instead of the account (`OrderRef::new(symbol, branch, number, routing)`, `symbol()` in place of `account()`). `OrderRef` and `OrderRecord` can now be serialized, and so can `Routing` (`"krx"`, `"nxt"`, `"smart"`)
- **Breaking** for `hoga-kis`: `Portfolio` no longer has the field `account`; the caller already holds the account it asked about. `Balance::total_valuation` is now `total_assets`, `Balance::net_assets` is `Option<Amount>` (KIS always gives it), and `Balance` gains `settled_deposit`, `None` from KIS and `null` in its JSON
- **Breaking** for `hoga-kis`: `Quote::turnover` is `Option<Amount>` (KIS always gives it). `Trade` gains `venue` and `side`, both `None` from KIS, and they appear as `null` in its JSON
- `hoga_core::realtime`: `Subscription`, `Update`, `Gap` and `WhenFull` are now defined in `hoga-core`, so every broker crate returns the same subscription type. `hoga-kis` re-exports them under the same names as before. New there are `channel` and `Publisher`, the writing end of a subscription, for a crate that implements a broker and for fakes in tests
- The `Debug` output of a `Subscription` shows its buffer size and full-buffer setting instead of an internal number
- `hoga-kis` log events: the warnings about a retried query and about a rejected token name the API in the field `api` and the broker's code in `code` (they were `tr_id` and `msg_cd`). The fields of the `kis_http` span are unchanged
- `hoga-kiwoom`, a new crate: a client for the REST and realtime APIs of Kiwoom Securities, checked against its paper server and, for queries and realtime trades and order books, its live server. It has the builder and modes, access tokens, a rate limiter per API, the account of a key (`Kiwoom::account`), the quote (`Kiwoom::quote`), the order book (`Kiwoom::order_book`) and daily to yearly and one-minute candles (`Kiwoom::candles`, `Kiwoom::minute_candles`), each for KRX, NXT or the consolidated feed, buying power (`Kiwoom::buying_power`), the balance and positions (`Kiwoom::portfolio`), the list of listed symbols with each symbol's state (`Kiwoom::symbols`), and limit and market orders with amending, cancelling and today's orders (`Kiwoom::place`, `Kiwoom::amend`, `Kiwoom::cancel`, `Kiwoom::orders`, `Kiwoom::find_orders`), and realtime trades, order books and order updates over the WebSocket connection, with reconnection (`Kiwoom::realtime`)

## 0.1.1 (2026-12-22)

- `Kis::symbols` returns every symbol listed on KOSPI, KOSDAQ and KONEX with its name, standard code, kind and whether it trades on NXT. It is behind the `symbols` feature, which is on by default
- A token refresh that fails while the current token still works is not started again by every request; the next attempt comes 61 seconds later
- A token issuance request that could not connect no longer blocks the next attempt for 61 seconds, since nothing reached KIS
- The file token store does not open a path that is not a regular file, and a save removes temporary files that an interrupted process left behind

## 0.1.0 (2026-12-22)

The first release: `hoga-kis`, a client for the Open API of Korea Investment & Securities (KIS), and `hoga-core`, the foundation types it is built on.

- Paper trading by default; the live server and live orders are asked for explicitly, and the order permission is part of the client's type
- Access tokens issued, cached in memory or in a file, and refreshed before they expire
- A built-in rate limiter shared by the clients of one app key, and retries for queries only
- Quote, order book, daily to yearly candles and minute candles, for KRX, NXT or the consolidated feed
- Balance and positions, buying power, and the market calendar
- Orders: place, amend, cancel, today's orders, and finding an order whose outcome is unknown. An order is never resent
- Realtime trades, order books and order updates over WebSocket, with reconnection, resubscription and gaps reported in the stream
- `serde::Serialize` for the values the client returns, except those that hold an account number
- Minimum supported Rust version: 1.89
