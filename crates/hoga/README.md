# hoga

An async Rust SDK that puts the Open APIs of Korean brokers behind one interface. This crate is the entry point: it re-exports the common types and traits of `hoga-core`, and each broker crate as a module behind a feature.

```toml
[dependencies]
hoga = { version = "0.3", features = ["kis", "kiwoom", "toss"] }
```

| Feature | Module | Broker |
|---|---|---|
| `kis` | `hoga::kis` | Korea Investment & Securities (한국투자증권) |
| `kiwoom` | `hoga::kiwoom` | Kiwoom Securities (키움증권) |
| `toss` | `hoga::toss` | Toss Securities (토스증권) |

No broker is on by default. KIS and Kiwoom start on their paper servers; Toss Securities has none, so its client is built only after `.live()`. Code written against the traits runs on any of them:

```rust,ignore
use hoga::{Broker, Order, Quantity, Symbol};

async fn buy_one(broker: &impl Broker, symbol: Symbol) -> hoga::Result<()> {
    let quote = broker.quote(symbol).await?;
    let order = Order::buy(symbol, Quantity::from(1_u32)).limit(quote.price)?;
    let placed = broker.place(&order).await?;
    println!("placed {}", placed.number());
    Ok(())
}
```

A program that uses one broker and wants fewer dependencies can depend on that broker's crate directly; it re-exports the same types.

The project's README, specs and decision records are in the [repository](https://github.com/HyeonTee/hoga).
