# hoga-kiwoom

An async Rust client for the REST and realtime APIs of Kiwoom Securities (키움증권). Part of [hoga](https://github.com/HyeonTee/hoga), which puts the Open APIs of Korean brokers behind one interface.

> **Unofficial.** Not affiliated with or endorsed by Kiwoom Securities. You alone are responsible for any loss that results from using it. Verify on the paper server before using live keys.

## What it covers

Domestic stocks:

- Quote, order book, daily to yearly candles, minute candles (KRX, NXT or consolidated)
- Balance and positions, buying power
- The list of listed symbols, with each symbol's name and state (halted, administrative issue, trading warning)
- Place, amend and cancel orders; today's orders; finding an order whose outcome is unknown
- Realtime trades, order books and order updates over WebSocket, with reconnection

Everything above is checked against the paper server, orders included. On the live server the queries and realtime trades and order books are checked; live orders and live order updates are not, since hoga's own checks never send a live order.

## Quick start

```toml
[dependencies]
hoga-kiwoom = "0.3"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Set `HOGA_KIWOOM_PAPER_APP_KEY` and `HOGA_KIWOOM_PAPER_APP_SECRET` to the keys Kiwoom issued for your paper account. hoga does not read `.env` files. Kiwoom answers only requests from the IP addresses registered for the key.

```rust,no_run
use hoga_kiwoom::{Kiwoom, Order, Price, Quantity, Symbol};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kiwoom::Result<()> {
    // Paper trading is the default: this is a `Kiwoom<Paper>`.
    let kiwoom = Kiwoom::builder()
        .credentials_from_env()?
        // Where the access token is kept must be chosen. `token_in_memory()` is the other way.
        .token_cache_dir(".hoga")?
        .build()
        .await?;

    let samsung = Symbol::kr("005930")?;
    let quote = kiwoom.quote(samsung).await?;
    println!("{samsung} {}", quote.price);
    // A value a broker does not give is `None`.
    if let Some(rate) = quote.change_rate {
        println!("{rate}% from the previous close");
    }

    // A key of Kiwoom Securities belongs to one account, so no call names an account.
    let order = Order::buy(samsung, Quantity::from(1_u32)).limit(Price::from(70_000_u32))?;
    let placed = kiwoom.place(&order).await?;
    kiwoom.cancel(&placed).await?;
    Ok(())
}
```

Realtime data arrives as a stream per subscription. A gap in the data is an item, not something to find out later.

```rust,no_run
use hoga_kiwoom::{Kiwoom, Symbol, Update};

# async fn example(kiwoom: Kiwoom<hoga_kiwoom::Paper>) -> hoga_kiwoom::Result<()> {
let realtime = kiwoom.realtime().connect().await?;
let mut trades = realtime.trades(&[Symbol::kr("005930")?]).await?;
while let Some(update) = trades.next().await {
    match update? {
        Update::Data(trade) => println!("{} x {}", trade.price, trade.quantity),
        Update::Gap(gap) => println!("trades may be missing: {gap:?}"),
        _ => {}
    }
}
# Ok(())
# }
```

There is a runnable [example](https://github.com/HyeonTee/hoga/tree/main/crates/hoga-kiwoom/examples) for every feature.

## The live server

Live access is asked for explicitly, and so is the permission to send live orders. The permission is part of the type: order code does not compile on a client without it.

```rust,no_run
use hoga_kiwoom::{Kiwoom, LiveReadOnly, LiveTrading};

# async fn example() -> hoga_kiwoom::Result<()> {
// Reads HOGA_KIWOOM_LIVE_APP_KEY and HOGA_KIWOOM_LIVE_APP_SECRET.
let viewer: Kiwoom<LiveReadOnly> = Kiwoom::builder()
    .live()
    .credentials_from_env()?
    .token_cache_dir(".hoga")?
    .build()
    .await?;

let trader: Kiwoom<LiveTrading> = Kiwoom::builder()
    .live()
    .allow_live_orders()
    .credentials_from_env()?
    .token_cache_dir(".hoga")?
    .build()
    .await?;
# Ok(())
# }
```

## APIs hoga has no method for

Kiwoom has many more APIs than hoga wraps. `raw_query` and `raw_mutation` call any of them with hoga's token, rate limiter, retries and error classification; the path, the API ID and the body come from Kiwoom's API guide, and you read the response into your own type.

```rust,no_run
# use hoga_kiwoom::{Kiwoom, RawQuery};
# use serde::Serialize;
#[derive(Serialize)]
struct Body<'a> {
    stk_cd: &'a str,
}

# async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
let query = RawQuery::new("/api/dostk/stkinfo", "ka10002", &Body { stk_cd: "005930" })?;
let response = kiwoom.raw_query(query).await?;
println!("{}", response.text()?); // or response.decode::<YourType>()?
# Ok(())
# }
```

A query may be retried, so anything that changes the account must go through `raw_mutation`, which is sent exactly once and exists only on clients that may order. Every Kiwoom API is a `POST`, so hoga cannot tell the two apart for you: it refuses the order APIs it knows in `raw_query`, and the rest is your choice.

## One interface

`Kiwoom` implements the common traits of hoga (`MarketData`, `Account`, `Trading`, and through its realtime connection `RealtimeMarketData` and `RealtimeOrders`), so code written against them runs on this client and on the client of any other broker. The crate [`hoga`](https://crates.io/crates/hoga) offers the brokers together, and [`hoga-test`](https://crates.io/crates/hoga-test) a fake broker for testing such code without an account.

## Safeguards

- **Orders are sent once.** An order, amend or cancel is never resent. If the response is lost, the error says the outcome is unknown, and `find_orders` looks for the order in today's orders.
- **Rate limits are built in.** Requests that share an app key share one limiter per API within the process.
- **Tokens are cached** and refreshed before they expire; on Unix-like systems a token file is readable only by its owner (on Windows it gets the permissions of its directory).
- **Secrets stay out of logs.** App keys, app secrets, tokens and account numbers do not appear in `Debug` output, errors or `tracing`.
- **Money is decimal.** Prices, quantities and amounts are never floating point.

## Requirements

- tokio is the only supported async runtime.
- Rust 1.89 or later.

## License

MIT OR Apache-2.0.
