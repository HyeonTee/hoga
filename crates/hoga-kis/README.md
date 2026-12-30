# hoga-kis

An async Rust client for the Open API of Korea Investment & Securities (KIS, 한국투자증권). Part of [hoga](https://github.com/HyeonTee/hoga), which aims to put the Open APIs of Korean brokers behind one interface.

> **Unofficial.** Not affiliated with or endorsed by Korea Investment & Securities. You alone are responsible for any loss that results from using it. Verify on the paper server before using live keys.

## What it covers

Domestic stocks, on the paper server and the live server:

- Quote, order book, daily to yearly candles, minute candles (KRX, NXT or consolidated)
- Balance and positions, buying power, the market calendar
- The list of listed symbols, with names, to turn a name into a code
- Place, amend and cancel orders; today's orders; finding an order whose outcome is unknown
- Realtime trades, order books and order updates over WebSocket, with reconnection

## Quick start

```toml
[dependencies]
hoga-kis = "0.2"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Set `HOGA_KIS_PAPER_APP_KEY` and `HOGA_KIS_PAPER_APP_SECRET` to the keys KIS issued for your paper account. hoga does not read `.env` files.

```rust,no_run
use hoga_kis::{AccountId, Kis, Order, Price, Quantity, Symbol};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kis::Result<()> {
    // Paper trading is the default: this is a `Kis<Paper>`.
    let kis = Kis::builder()
        .credentials_from_env()?
        // Where the access token is kept must be chosen. `token_in_memory()` is the other way.
        .token_cache_dir(".hoga")?
        .build()
        .await?;

    let samsung = Symbol::kr("005930")?;
    let quote = kis.quote(samsung).await?;
    println!("{samsung} {}", quote.price);
    // A value a broker does not give is `None`.
    if let Some(rate) = quote.change_rate {
        println!("{rate}% from the previous close");
    }

    // The account number is 8 digits followed by the 2-digit product code.
    let account = kis.account(AccountId::new("12345678-01")?)?;
    let order = Order::buy(samsung, Quantity::from(1_u32)).limit(Price::from(70_000_u32))?;
    let placed = account.place(&order).await?;
    account.cancel(&placed).await?;
    Ok(())
}
```

Realtime data arrives as a stream per subscription. A gap in the data is an item, not something to find out later.

```rust,no_run
use hoga_kis::{Kis, Symbol, Update};

# async fn example(kis: Kis<hoga_kis::Paper>) -> hoga_kis::Result<()> {
// KIS offers its realtime connection only unencrypted, so that must be allowed explicitly.
let realtime = kis.realtime().allow_plaintext().connect().await?;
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

## The live server

Live access is asked for explicitly, and so is the permission to send live orders. The permission is part of the type: order code does not compile on a client without it.

```rust,no_run
use hoga_kis::{Kis, LiveReadOnly, LiveTrading};

# async fn example() -> hoga_kis::Result<()> {
// Reads HOGA_KIS_LIVE_APP_KEY and HOGA_KIS_LIVE_APP_SECRET.
let viewer: Kis<LiveReadOnly> = Kis::builder()
    .live()
    .credentials_from_env()?
    .token_cache_dir(".hoga")?
    .build()
    .await?;

let trader: Kis<LiveTrading> = Kis::builder()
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

KIS has many more APIs than hoga wraps. `raw_query` and `raw_mutation` call any of them with hoga's token, rate limiter, retries and error classification; the path, the `tr_id` and the parameters come from KIS's documentation, and you read the response into your own type.

```rust,no_run
# use hoga_kis::{Kis, RawQuery};
# async fn example(kis: Kis) -> hoga_kis::Result<()> {
let response = kis
    .raw_query(
        RawQuery::get("/uapi/domestic-stock/v1/quotations/inquire-member", "FHKST01010600")
            .param("FID_COND_MRKT_DIV_CODE", "J")
            .param("FID_INPUT_ISCD", "005930"),
    )
    .await?;
println!("{}", response.text()?); // or response.decode::<YourType>()?
# Ok(())
# }
```

`raw_mutation` is for anything that changes the account, such as an order type hoga does not offer. It is sent exactly once and exists only on clients that may order.

## Safeguards

- **Orders are sent once.** An order, amend or cancel is never resent. If the response is lost, the error says the outcome is unknown, and `find_orders` looks for the order in today's orders.
- **Rate limits are built in.** Requests that share an app key share one limiter within the process.
- **Tokens are cached** and refreshed before they expire; on Unix-like systems a token file is readable only by its owner (on Windows it gets the permissions of its directory).
- **Secrets stay out of logs.** App keys, app secrets, tokens and account numbers do not appear in `Debug` output, errors or `tracing`.
- **Money is decimal.** Prices, quantities and amounts are never floating point.

The values the client returns implement `serde::Serialize`, so market data can be recorded as JSON or in any other `serde` format. A value that holds an account number (an order update) does not.

## Requirements

- tokio. No other runtime is supported.
- Rust 1.89 or newer.

## More

- [Examples](https://github.com/HyeonTee/hoga/tree/main/crates/hoga-kis/examples), one per feature
- [Specs](https://github.com/HyeonTee/hoga/tree/main/docs/spec) that define the behaviour, and the [facts measured on KIS's servers](https://github.com/HyeonTee/hoga/blob/main/docs/brokers/kis.md) behind them

## License

`MIT OR Apache-2.0`. You may choose either one.
