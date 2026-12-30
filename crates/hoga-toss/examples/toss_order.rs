//! Places a limit buy of one share that is too low to fill, amends its price and cancels it,
//! printing the order events of the account as they arrive.
//!
//! **This sends real orders to a real account.** Toss Securities has no paper trading. Pick
//! prices well below the market, inside the day's price limits and on the tick size, so that
//! the order rests without filling, and run it during market hours. The last argument must
//! be `--live`, so that the example cannot be run by accident.
//!
//! Set the `HOGA_TOSS_LIVE_CLIENT_ID` and `HOGA_TOSS_LIVE_CLIENT_SECRET` environment
//! variables before running, from an IP address registered for the client. The arguments
//! are the symbol code, the price of the order and the price to amend it to. The first
//! account of the client is used.
//!
//! ```text
//! cargo run -p hoga-toss --example toss_order -- 005930 160000 160100 --live
//! ```

use std::time::Duration;

use hoga_toss::{
    Error, ErrorKind, Order, OrderUpdate, Price, Quantity, Subscription, Symbol, Toss, Update,
};

/// Prints the order events that arrive within the given time.
async fn listen(updates: &mut Subscription<OrderUpdate>, time: Duration) -> hoga_toss::Result<()> {
    let deadline = tokio::time::sleep(time);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            () = &mut deadline => return Ok(()),
            Some(update) = updates.next() => match update? {
                Update::Data(update) => println!(
                    "  event     {:?} {:?} x{}, open {:?}, filled {:?}: {:?}",
                    update.kind,
                    update.side,
                    update.order_quantity,
                    update.open_quantity,
                    update.filled_quantity,
                    update.event
                ),
                Update::Gap(gap) => println!("  events may be missing: {gap:?}"),
                _ => {}
            },
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_toss::Result<()> {
    let invalid = |message: &str| Error::new(ErrorKind::InvalidRequest, message.to_owned());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [code, price, amended_price, confirmation] = args.as_slice() else {
        return Err(invalid(
            "the arguments are: symbol code, price, price to amend to, --live",
        ));
    };
    if confirmation != "--live" {
        return Err(invalid(
            "this places a real order; pass --live as the last argument to confirm",
        ));
    }
    let symbol = Symbol::kr(code)?;
    let price: Price = price.parse()?;
    let amended_price: Price = amended_price.parse()?;

    let toss = Toss::builder()
        .live()
        .allow_live_orders()
        .credentials_from_env()?
        .token_cache_dir(".hoga")?
        .build()
        .await?;
    let entry = toss
        .accounts()
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| Error::new(ErrorKind::NotFound, "the client has no account"))?;
    let account = toss.account(entry.seq);

    let realtime = toss.realtime().connect().await?;
    let mut updates = realtime.orders(entry.seq).order_updates().await?;
    let pause = Duration::from_secs(3);

    // Each request is sent once. If one fails, the example stops; it never tries again.
    let order = Order::buy(symbol, Quantity::from(1_u32)).limit(price)?;
    let placed = account.place(&order).await?;
    println!("placed    {}", placed.number());
    listen(&mut updates, pause).await?;

    let amended = account.amend(&placed, amended_price).await?;
    println!("amended   {} -> {}", placed.number(), amended.number());
    listen(&mut updates, pause).await?;

    account.cancel(&amended).await?;
    println!("cancelled {}", amended.number());
    listen(&mut updates, pause).await?;

    for record in account.orders().await? {
        println!(
            "{} {:?} {:?} x{} at {:?}, {} left, {} filled",
            record.order.number(),
            record.kind,
            record.side,
            record.quantity,
            record.price,
            record.remaining_quantity,
            record.filled_quantity,
        );
    }
    Ok(())
}
