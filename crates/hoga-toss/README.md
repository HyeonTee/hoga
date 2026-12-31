# hoga-toss

An async Rust client for the Open API of Toss Securities (토스증권). Part of [hoga](https://github.com/HyeonTee/hoga), which puts the Open APIs of Korean brokers behind one interface.

> **Unofficial.** Not affiliated with or endorsed by Toss Securities. You alone are responsible for any loss that results from using it.

> **Every client is live.** Toss Securities has no paper trading server. The builder has no mode until you write `.live()`, and placing orders needs `.allow_live_orders()` as well.

## What it covers

Korean stocks only. US stocks, conditional orders and everything else hoga has no method for are reached with raw calls.

- Accounts: the list of accounts a client can use, and a handle for one of them
- Market data on the consolidated feed of KRX and NXT: the last price of one symbol or of up to 200 at once, price limits, the order book, daily and 1-minute candles, and the list of listed symbols
- An account's positions with their totals, the quantity of a symbol it can sell, and the won it can buy with
- Orders: placing limit and market orders for the day, amending the price, cancelling, today's orders, and the search for an order whose outcome is unknown. An order request is sent once and never again
- Realtime data over one WebSocket connection: trades and order books of Korean stocks on the consolidated feed, and the order events of an account, with fills worked out from the difference between two events. The connection sends its own keepalive, reconnects and subscribes again, and tells every subscription when it did
- The common traits of `hoga-core`: an account handle is a `Broker`, so code written against the traits runs on Toss Securities as on the other brokers, and `market_data_support` and `trading_support` say what it takes
- Below all of these: credentials that never appear in logs or errors, an access token that is stored, refreshed and shared, a rate limiter for each group of APIs, and retries for queries only. The mode is part of the client's type, so placing an order with a read-only client does not compile

The queries and realtime trades and order books have been checked against the live server. The order requests and the order events have been checked against a fake server only: Toss Securities has no paper trading, and their check against the live server comes before the release.

## Building a client

```toml
[dependencies]
hoga-toss = "0.3"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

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

## Orders

Orders need a client built with `.allow_live_orders()`. Each request is sent once: when the outcome of an order is unknown, hoga does not send it again, and `find_orders` looks for it.

```rust,no_run
use hoga_toss::{LiveTrading, Order, Price, Quantity, Symbol, TossAccount};

# async fn example(account: TossAccount<LiveTrading>) -> hoga_toss::Result<()> {
let order = Order::buy(Symbol::kr("005930")?, Quantity::from(1_u32)).limit(Price::from(70_000_u32))?;
let placed = account.place(&order).await?;
let amended = account.amend(&placed, Price::from(70_100_u32)).await?;
account.cancel(&amended).await?;
# Ok(())
# }
```

## Realtime data

One WebSocket connection carries up to 100 items: a symbol's trades, a symbol's order book or an account's order events. The server sends nothing when a subscription starts, so ask the queries above for the state at the start. An order event of Toss Securities is the order as it stands; hoga reports a fill as the difference between two events.

```rust,no_run
use hoga_toss::{AccountSeq, Symbol, Toss, Update};

# async fn example(toss: Toss) -> hoga_toss::Result<()> {
let realtime = toss.realtime().connect().await?;
let mut trades = realtime.trades(&[Symbol::kr("005930")?]).await?;
let mut updates = realtime.orders(AccountSeq::new(1)?).order_updates().await?;

while let Some(update) = trades.next().await {
    match update? {
        Update::Data(trade) => println!("{} x {}", trade.price, trade.quantity),
        // Something was missed: the connection was reopened, or the consumer was slow.
        Update::Gap(gap) => println!("{gap:?}"),
        _ => {}
    }
}
# Ok(())
# }
```

## Examples

All connect to the live server. [`toss_raw`](examples/toss_raw.rs) calls an API hoga has no method for, and [`toss_realtime`](examples/toss_realtime.rs) listens; both use a read-only client. [`toss_order`](examples/toss_order.rs) places, amends and cancels a real order of one share, and runs only with `--live` as its last argument.

```text
cargo run -p hoga-toss --example toss_raw -- US
cargo run -p hoga-toss --example toss_realtime -- 005930 20
cargo run -p hoga-toss --example toss_order -- 005930 160000 160100 --live
```

## One token for each client ID

Toss Securities keeps one access token valid for each client ID. Issuing a new one invalidates the one before it at once. Programs that use the same client ID must be given the same `token_cache_dir`, so that they share one token; a program with a store of its own cuts the others off each time it issues.

## Requirements

- tokio is the only supported async runtime.
- Rust 1.89 or later.

## License

MIT OR Apache-2.0.
