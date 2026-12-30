# hoga-toss

An async Rust client for the Open API of Toss Securities (토스증권). Part of [hoga](https://github.com/HyeonTee/hoga), which puts the Open APIs of Korean brokers behind one interface.

> **Unofficial.** Not affiliated with or endorsed by Toss Securities. You alone are responsible for any loss that results from using it.

> **Every client is live.** Toss Securities has no paper trading server. The builder has no mode until you write `.live()`, and placing orders needs `.allow_live_orders()` as well.

## What it covers

This crate is being built. What exists now is the foundation the features stand on:

- Credentials, read from the environment or given in code, never shown in logs or errors
- The access token: issued, stored, refreshed and shared between clients of one client ID
- The client and its builder, with the mode in the type: a read-only client cannot place an order because the code does not compile
- Accounts: the list of accounts a client can use, and a handle for one of them
- Market data for Korean stocks on the consolidated feed of KRX and NXT: the last price of one symbol or of up to 200 at once, price limits, the order book, daily and 1-minute candles, and the list of listed symbols
- An account's Korean positions with their totals, the quantity of a symbol it can sell, and the won it can buy with
- Orders for Korean stocks: placing limit and market orders for the day, amending the price, cancelling, today's orders, and the search for an order whose outcome is unknown. An order request is sent once and never again
- Realtime data over one WebSocket connection: trades and order books of Korean stocks on the consolidated feed, and the order events of an account, with fills worked out from the difference between two events. The connection sends its own keepalive, reconnects and subscribes again, and tells every subscription when it did
- The HTTP layer: a rate limiter for each group of APIs, retries for queries, and orders that are never sent twice

The traits of `hoga-core` come next. The order requests and the realtime connection have been checked against a fake server only: Toss Securities has no paper trading, and the check against the live server comes before the release. None of it has been checked against the server yet.

## Building a client

Set `HOGA_TOSS_LIVE_CLIENT_ID` and `HOGA_TOSS_LIVE_CLIENT_SECRET` to the client ID and client secret Toss Securities issued. hoga does not read `.env` files. Toss Securities answers only requests from the IP addresses registered for the client in its WTS.

```rust,no_run
use hoga_toss::Toss;

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_toss::Result<()> {
    // This is a `Toss<LiveReadOnly>`: it can look, and cannot place orders.
    let toss = Toss::builder()
        .live()
        .credentials_from_env()?
        // Where the access token is kept must be chosen. `token_in_memory()` is the other way.
        .token_cache_dir(".hoga")?
        .build()
        .await?;
    // A client can reach several accounts. List them once and keep the sequence.
    for entry in toss.accounts().await? {
        println!("{} {:?}", entry.number, entry.kind);
        let account = toss.account(entry.seq);
    }
    Ok(())
}
```

## Market data

Toss Securities gives one feed, KRX and NXT merged, and no way to ask for one venue. Its price query returns the last price alone, so the other fields of a `Quote` are `None`.

```rust,no_run
use hoga_toss::jiff::civil::date;
use hoga_toss::{CandlePeriod, Symbol, Toss};

# async fn example(toss: Toss) -> hoga_toss::Result<()> {
let samsung = Symbol::kr("005930")?;

let quote = toss.quote(samsung).await?;
let limits = toss.price_limits(samsung).await?;
println!("{} (today {} to {})", quote.price, limits.lower, limits.upper);

let book = toss.order_book(samsung).await?;
if let Some(best) = book.asks.first() {
    println!("best ask {} x {}", best.price, best.quantity);
}

let december = date(2026, 12, 1)..=date(2026, 12, 30);
for candle in toss.candles(samsung, CandlePeriod::Day, december).await? {
    println!("{} {}", candle.date, candle.close);
}
# Ok(())
# }
```

## One token for each client ID

Toss Securities keeps one access token valid for each client ID. Issuing a new one invalidates the one before it at once. Programs that use the same client ID must be given the same `token_cache_dir`, so that they share one token; a program with a store of its own cuts the others off each time it issues.

## Requirements

- tokio is the only supported async runtime.
- Rust 1.89 or later.

## License

MIT OR Apache-2.0.
