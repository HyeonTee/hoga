# hoga-test

A fake broker that runs in memory, for testing code written against the common traits of [hoga](https://github.com/HyeonTee/hoga) without an account, a key or a network.

```toml
[dev-dependencies]
hoga-test = "0.2"
```

`FakeBroker` implements `MarketData`, `Account`, `Trading`, `RealtimeMarketData` and `RealtimeOrders`. A test gives it cash and prices, runs the code under test, and reads what the account then holds:

```rust,ignore
use hoga::{Account, Amount, Broker, Order, Price, Quantity, Symbol};
use hoga_test::FakeBroker;

/// The code under test: written against the traits, so it runs on any broker.
async fn buy_one(broker: &impl Broker, symbol: Symbol) -> hoga::Result<()> {
    let quote = broker.quote(symbol).await?;
    let order = Order::buy(symbol, Quantity::from(1_u32)).limit(quote.price)?;
    broker.place(&order).await?;
    Ok(())
}

#[tokio::test]
async fn buys_one_share() -> hoga::Result<()> {
    let samsung = Symbol::kr("005930")?;
    let broker = FakeBroker::new();
    broker.set_cash(Amount::from(1_000_000_u32));
    broker.set_price(samsung, Price::from(70_000_u32));

    buy_one(&broker, samsung).await?;

    let portfolio = broker.portfolio().await?;
    assert_eq!(portfolio.balance.deposit, Some(Amount::from(930_000_u32)));
    assert_eq!(portfolio.positions.len(), 1);
    Ok(())
}
```

What it does:

- **Fills.** A market order fills at the last price; a limit order fills when the price allows it. `set_automatic_fills(false)` and `fill(&order, quantity, price)` make partial fills by hand.
- **The account follows.** Cash, positions, the order history and the realtime order updates change with every fill, amend and cancel.
- **Market data.** `set_price` and `trade` drive the quote and the `trades` subscriptions; order books, candles and the symbol list are what the test gives.
- **Failures.** `fail_next(Call::Quote, error)` makes one call fail. `lose_next_reply(Call::Place)` places the order and loses the answer, which is the `OrderOutcomeUnknown` case your code has to handle with `find_orders`.

It is not a market simulator: one price per symbol, and no fees, taxes, margin, trading hours or tick sizes. The rules are listed on `FakeBroker` and, one by one, in the [spec](https://github.com/HyeonTee/hoga/blob/main/docs/spec/test-fake.md).
