# hoga

English | [한국어](README.ko.md)

An async Rust SDK that puts the Open APIs of Korean brokers behind one interface.

> **Status: early development.** hoga covers Korean stocks at three brokers: Korea Investment & Securities (KIS), Kiwoom Securities and Toss Securities. At each it has authentication, quotes, order books, candles, the balance and positions, buying power, the list of listed symbols, orders (place, amend, cancel, today's orders), and realtime trades, order books and order updates. All three implement the common traits, the crate `hoga` offers them together, and `hoga-test` has a fake broker for tests. How much of it has been checked against real servers differs by broker: see [the table below](#planned-support). Before 1.0 the public API may change. Apart from "Using it today", this document describes where the project intends to end up.

> **Version 0.3 is not released yet.** This document describes the code in this repository. crates.io has 0.2, which has no Toss Securities; its documentation is at the tag [`v0.2.1`](https://github.com/HyeonTee/hoga/tree/v0.2.1).

> **This is an unofficial project.** hoga is not affiliated with or endorsed by any broker.

---

## Why

Every Korean broker offers an Open API, and every one differs in authentication, request parameters, response shapes, realtime protocol and rate limits. As a result an automated trading program is usually tied to one broker. Switching brokers, or using several together, means rewriting the integration from scratch.

Rust has even fewer options. There are crates that cover a single broker, but no library that handles several brokers with the same types and the same streams. A library that also unifies realtime data is rare in any language.

hoga aims to be that library. Strategy code only needs to know hoga's common types, and hoga absorbs the differences between brokers.

## Goals

These are the things that must be true when hoga reaches 1.0.

### 1. Change brokers without changing strategy code

- The common interface is split into traits by capability.
  - `MarketData`: quotes, candles, symbol information
  - `Account`: balance, positions, order history and fills
  - `Trading`: place, amend and cancel orders
  - `RealtimeMarketData`: realtime trades and order book
  - `RealtimeOrders`: realtime updates on your own orders
- Each broker client implements only the traits it supports. Strategy code asks only for the traits it needs.
- Symbols, venues, prices, quantities, order types and order statuses are common types that do not depend on the broker.
- Symbol and venue are separate. A `Symbol` identifies the symbol only. The venue an order goes to (KRX, NXT (Nextrade), or the broker's smart order routing) is given separately on the order. Quote and trade events carry the venue they came from.
- An account is an `AccountId`. One client can work with several accounts tied to the same key, and the account's product code is part of this type.
- Changing brokers comes down to changing the few lines that build the client.

### 2. Realtime is a first-class feature

- Trades, order book updates and updates on your own orders arrive as a broker-independent `Stream<Item = Result<MarketEvent>>`.
- When the connection drops, hoga reconnects and resubscribes to the symbols that were subscribed.
- An event reports that data may have been missed across a reconnect, so a strategy can bring its state back in line.
- The user decides what happens when the consumer is slow: the buffer size, and whether to drop or wait.
- Connections are managed so that each broker's per-session subscription limit is not exceeded.

### 3. Types prevent mistakes

- Prices and amounts are decimal types, not floating point.
- Side, order type and market are enums, not string codes.
- Each broker's error codes are classified into a common error type (authentication failure, rate limit, order rejected, outside market hours and so on). The original code and message are kept alongside.
- A feature the broker does not support shows up at compile time. A broker with no realtime data has nothing that implements `RealtimeMarketData`, so subscription code does not compile.
- When only part of a trait is missing (a particular order type, a particular venue and so on), the request is refused with an `Unsupported` error before it is sent.

### 4. Safeguards that fit code handling real money

- **Paper trading is the default.** Toss Securities has no paper trading, so its client cannot be built until the code says `.live()`. Live order permission is expressed in the type, and code that places an order through a client without that permission does not compile.
- A rate limiter tuned to each broker's rate limits is built in. Within one process, requests that use the same key share one limiter. hoga does not coordinate several processes that share a key; in that case the user must lower the limit configured for each process.
- Access tokens are refreshed and cached automatically. The user must choose whether the token stays in memory only or is stored in a file, and the code does not compile without that choice. Kept in memory only, the token is issued again every time the process restarts and may hit the issuance limit. Stored in a file, a secret is left on disk. So neither is the default. On Unix-like systems the token file is created with permissions that let only its owner read it (on Windows it gets the permissions of its directory), and the app key and app secret are never stored.
- **Order requests are never retried automatically.** This prevents an order whose response was lost from going out twice. Only queries are retried, according to configuration. When an order fails, the error says whether the order was definitely not accepted, and the user decides whether to place it again.
- **An order with an unknown outcome is distinguished from a rejected order.** An order whose response never arrived because of a timeout or a dropped connection is returned as an `OrderOutcomeUnknown` error, which means "the order may have gone out". hoga also provides a way to check through an order query whether that order was actually accepted.
- App keys, app secrets, tokens and account numbers do not appear in logs or `Debug` output.

### 5. The abstraction does not get in the way

- Broker-specific features that are not in the common interface can be called directly through the per-broker module.
- hoga still handles authentication, rate limiting and error classification for those calls.
- A broker API hoga has no method for can be called too: `raw_query` and `raw_mutation` on each broker's client or account handle take the path and parameters from the broker's documentation and return the response for the caller to read (ADR-0021). A mutation is sent once, like any order.

### 6. Testable without an account

- hoga's own tests run against recorded responses and a mock server. CI needs no broker account.
- To let users test their strategy code, hoga provides a fake broker that implements every common trait and runs in memory.

### 7. Observable in operation

- Requests, reconnects and rate limit waits can be traced with `tracing`.
- Metrics such as call counts, latency and reconnect counts can be read out.

### 8. Documentation is part of the product

- Every public API has a description and an example.
- There is a guide for each broker, from preparing an account to the first call.
- Documentation, comments and messages are in English. The glossary maps the Korean terms that brokers use to hoga's names.

## Non-goals

- **No strategies, backtesting or investment advice.** hoga is the layer that talks to brokers.
- **No unofficial channels.** hoga uses only the Open APIs that brokers publish officially. It does not reverse-engineer the private APIs of apps or websites, and it does not scrape screens.
- **No ultra-low-latency guarantee.** hoga runs on top of retail Open APIs, so latency is bounded by the broker's API.
- **Not a gateway server or a GUI.** hoga is a library to embed in a Rust program.

## Planned support

| Broker | Target scope | Target version |
|---|---|---|
| Korea Investment & Securities (KIS) | REST, realtime, paper trading | v0.1 |
| Kiwoom Securities | REST, realtime, paper trading | v0.2 |
| Toss Securities | REST, realtime | v0.3 |
| LS Securities | REST, realtime | v0.4 |

What has been checked against real servers:

| Broker | Paper server | Live server |
|---|---|---|
| Korea Investment & Securities | Queries, orders, realtime | Queries, orders, realtime |
| Kiwoom Securities | Queries, orders, realtime | Queries, realtime trades and order books. **Orders and order updates are not checked**: hoga's own checks never send a live order |
| Toss Securities | It has none | Queries, realtime trades and order books. **Orders and order events are not checked yet** |

hoga focuses on Korean stocks first. Overseas stocks and derivatives come after Korean stock support is stable.

## Technical requirements

- tokio is the only supported async runtime.
- TLS uses rustls by default.
- The minimum supported Rust version (MSRV) is 1.89. Raising it is a minor version bump.

## Using it today

Depend on `hoga` and turn on the brokers you use. Each broker is a module, and the common types and traits are at the root.

```toml
[dependencies]
hoga = { version = "0.3", features = ["kis", "kiwoom", "toss"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

This code compiles against the current crates. The README of each broker crate ([KIS](crates/hoga-kis/README.md), [Kiwoom](crates/hoga-kiwoom/README.md), [Toss](crates/hoga-toss/README.md)) has more, and each has runnable examples ([KIS](crates/hoga-kis/examples), [Kiwoom](crates/hoga-kiwoom/examples), [Toss](crates/hoga-toss/examples)).

```rust,no_run
use hoga::kis::Kis;
use hoga::{Symbol, Update};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga::Result<()> {
    // Paper trading is the default. The type is Kis<Paper>
    let kis = Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(".hoga")? // Token storage must be chosen. For memory only, use token_in_memory()
        .build()
        .await?;

    // A Symbol identifies the symbol only and carries no venue
    let samsung = Symbol::kr("005930")?;
    let quote = kis.quote(samsung).await?;
    println!("{samsung} last price {}", quote.price);

    // Realtime trades. A gap in the data arrives as an item of the stream
    let realtime = kis.realtime().allow_plaintext().connect().await?;
    let mut trades = realtime.trades(&[samsung]).await?;
    while let Some(update) = trades.next().await {
        match update? {
            Update::Data(trade) => println!("{} x {}", trade.price, trade.quantity),
            Update::Gap(gap) => println!("trades may be missing: {gap:?}"),
            _ => {}
        }
    }
    Ok(())
}
```

Live orders must be allowed explicitly.

```rust,no_run
# use hoga::kis::Kis;
# async fn example() -> hoga::Result<()> {
// The type is Kis<LiveTrading>
let kis = Kis::builder()
    .live()
    .allow_live_orders() // Without this line the type is Kis<LiveReadOnly> and order code does not compile
    .credentials_from_env()?
    .token_in_memory()
    .build()
    .await?;

// Hand code that needs no order permission a read-only client. The type is Kis<LiveReadOnly>
let viewer = kis.read_only();
# Ok(())
# }
```

Toss Securities has no paper trading, so its builder asks for `.live()` first. The client is read-only unless `.allow_live_orders()` follows.

```rust,no_run
use hoga::Symbol;
use hoga::toss::Toss;

# async fn example() -> hoga::Result<()> {
// Reads HOGA_TOSS_LIVE_CLIENT_ID and HOGA_TOSS_LIVE_CLIENT_SECRET. The type is Toss<LiveReadOnly>
let toss = Toss::builder()
    .live()
    .credentials_from_env()?
    .token_cache_dir(".hoga")? // Programs with the same client ID must share this directory
    .build()
    .await?;

// The last price on the consolidated feed of KRX and NXT. A value the broker does not give is None
let quote = toss.quote(Symbol::kr("005930")?).await?;
println!("{} change {:?}", quote.price, quote.change);

// One client can reach several accounts, each through a handle
for entry in toss.accounts().await? {
    let portfolio = toss.account(entry.seq).portfolio().await?;
    println!("{:?}: {} positions", entry.kind, portfolio.positions.len());
}
# Ok(())
# }
```

AI coding agents can read [`llms.txt`](llms.txt) for the rules that matter when writing code with hoga.

A getting-started guide in Korean is at [`docs/ko/guide.md`](docs/ko/guide.md).

## One interface

The same strategy code runs against any broker through the common traits: pass it a `hoga::kis::KisAccount`, a `hoga::kiwoom::Kiwoom`, a `hoga::toss::TossAccount`, or a `Box<dyn hoga::DynBroker>` chosen at run time.

```rust,ignore
use hoga::{MarketData, RealtimeMarketData, Symbol};

async fn watch(
    broker: &impl MarketData,
    realtime: &impl RealtimeMarketData,
    symbol: Symbol,
) -> hoga::Result<()> {
    let quote = broker.quote(symbol).await?;
    println!("{symbol} last price {}", quote.price);

    let mut trades = realtime.trades(&[symbol]).await?;
    while let Some(update) = trades.next().await {
        println!("{:?}", update?);
    }
    Ok(())
}
```

Code written this way is tested without an account against `FakeBroker` of `hoga-test`, a broker that exists only in memory. A test gives it cash and prices, runs the code, and reads what the account then holds.

```rust,ignore
use hoga::{Account, Amount, Price, Symbol};
use hoga_test::FakeBroker;

#[tokio::test]
async fn buys_one_share() -> hoga::Result<()> {
    let samsung = Symbol::kr("005930")?;
    let broker = FakeBroker::new();
    broker.set_cash(Amount::from(1_000_000_u32));
    broker.set_price(samsung, Price::from(70_000_u32));

    my_strategy(&broker, samsung).await?;

    assert_eq!(broker.portfolio().await?.positions.len(), 1);
    Ok(())
}
```

## Layout

hoga is a Cargo workspace. The table shows the final shape; crates appear in roadmap order.

| Crate | Role | Appears in |
|---|---|---|
| `hoga-core` | Foundation types (errors, secrets, price and quantity, symbol and venue, token store, rate limiter). From v0.2, the capability traits and response types | v0.1 |
| `hoga-transport` | What broker implementations share below the public API (HTTP transport, token refresh, realtime plumbing). Not for use by programs; no stability promise | v0.2 |
| `hoga-kis` | Korea Investment & Securities implementation | v0.1 |
| `hoga-kiwoom` | Kiwoom Securities implementation | v0.2 |
| `hoga` | Entry point that selects broker crates by feature and re-exports them | v0.2 |
| `hoga-test` | Fake broker for testing | v0.2 |
| `hoga-toss` | Toss Securities implementation | v0.3 |
| `hoga-ls` | LS Securities implementation | v0.4 |

Foundation types that are already settled independently of any broker live in `hoga-core` from v0.1. The common traits and response types are not there from the start. Once Kiwoom Securities is implemented, the parts the two implementations share move up into `hoga-core`. A program that uses one broker can depend on that broker's crate directly; it re-exports the `hoga-core` types.

## Design principles

1. **Abstractions are extracted from implementations.** The common traits and response types are not drawn up first. Two brokers are implemented separately, and only what actually overlaps moves up into the common interface.
2. **Not confined to the lowest common denominator.** The common interface holds only what most strategies need. The rest stays open through per-broker modules.
3. **The safe side is the default.** Paper trading, no order retries and secret masking are off only if you turn them off.
4. **No silent failures.** Missed data, reconnects and rate limit waits are surfaced, not hidden.
5. **Follow the official specification.** When a broker publishes a machine-readable specification, types are generated from it.

## Roadmap

**v0.1: Korea Investment & Securities (`hoga-core`, `hoga-kis`)**

1. REST: authentication, quote, candles, balance, orders (done)
2. Realtime: trades, order book, order updates, reconnection (done)
3. Documentation and examples, release on crates.io (done)

**v0.2: Kiwoom Securities and the common interface**

1. Kiwoom Securities REST and realtime (done)
2. Common traits and response types extracted from the two implementations (`hoga-core`), entry-point crate (`hoga`) (done)
3. Fake broker for testing (`hoga-test`) (done)

**Keeping up with the brokers** (between releases)

1. Watch the brokers' official repositories for changes to what hoga relies on (done)
2. Daily checks against the paper trading servers, queries and realtime data (done)

**v0.3: Toss Securities**

1. REST, realtime and the common traits, against the official specification and a fake server (done)
2. Check the queries and realtime market data against the live server (done)
3. Check orders and order events against the live server, release on crates.io

**v0.4: LS Securities**

**Later**: overseas stocks, derivatives

**Conditions for 1.0**

- The common interface works with three or more brokers.
- The public API is stable enough to promise SemVer compatibility.
- Integration tests against the paper trading environment run on a regular schedule.
- Problems found by real users running it in operation over a period of time have been addressed.

## Design documents

hoga is built spec first: the spec is written, then the implementation. Decisions and their reasons, feature specs, and verified facts about broker APIs are in [`docs/`](docs/README.md). Terminology is collected in [`CONTEXT.md`](CONTEXT.md).

## Related projects

Projects that overlap with hoga's purpose or that hoga drew on.

- [krsec](https://github.com/smallfish06/krsec): a unified REST API gateway for Korean brokers, written in Go
- [korea-investment-api](https://github.com/Xanthorrhizol/korea-investment-api): a Rust client for Korea Investment & Securities
- [kis-sdk](https://github.com/Bogyie/kis-sdk): a Rust SDK for Korea Investment & Securities

## Disclaimer

- You alone are responsible for investment losses and any other damages that result from using hoga.
- Verify thoroughly in the paper trading environment before using the live environment.
- You must read and comply with each broker's Open API terms of use yourself.
- Do not commit app keys or app secrets to a repository.

## Contributing

The project is at an early stage, so the most helpful contribution is feedback. Open an issue to tell us which broker you use, which features you need, and what was awkward in existing tools.

## License

`MIT OR Apache-2.0`. You may choose either one.
