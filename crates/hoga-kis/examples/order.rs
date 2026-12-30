//! Places a limit buy order on a paper account, amends its price, and cancels it.
//!
//! Set the `HOGA_KIS_PAPER_APP_KEY`, `HOGA_KIS_PAPER_APP_SECRET` and `HOGA_KIS_PAPER_ACCOUNT`
//! (10 digits) environment variables before running. The arguments are the symbol code, the order
//! price and the amended price. Pick a price low enough that the order does not fill. Once it
//! fills, the amend and the cancel are rejected. The fourth argument is the directory that stores
//! the token (default `.hoga`).
//!
//! The client in this example is a `Kis<Paper>`, so no live order is sent.
//!
//! ```text
//! cargo run -p hoga-kis --example order -- 005930 50000 50100
//! ```

use hoga_kis::{
    AccountId, Error, ErrorKind, Kis, KisAccount, Order, OrderRef, Paper, Price, Quantity, Symbol,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kis::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut next = |name: &str| {
        args.next().ok_or_else(|| {
            Error::new(
                ErrorKind::Configuration,
                format!("missing argument: {name}"),
            )
        })
    };
    let symbol = Symbol::kr(&next("symbol code")?)?;
    let price: Price = next("order price")?.parse()?;
    let amended_price: Price = next("amended price")?.parse()?;
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());
    let account: AccountId = std::env::var("HOGA_KIS_PAPER_ACCOUNT")
        .map_err(|_| {
            Error::new(
                ErrorKind::Configuration,
                "the HOGA_KIS_PAPER_ACCOUNT environment variable is not set",
            )
        })?
        .parse()?;

    let kis = Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;
    let account = kis.account(account)?;

    let order = Order::buy(symbol, Quantity::from(1_u32)).limit(price)?;
    let placed = match account.place(&order).await {
        Ok(placed) => placed,
        Err(error) if error.order_definitely_not_placed() => {
            println!("The order was not accepted: {error}");
            return Err(error);
        }
        Err(error) => {
            // The order may have been accepted. Do not place it again. Look for an order with
            // the same terms in the order history instead.
            println!("The outcome of the order is unknown: {error}");
            let since = error
                .order_sent_at()
                .unwrap_or_else(hoga_kis::jiff::Timestamp::now);
            let candidates = account.find_orders(&order, since).await?;
            println!("Accepted orders with the same terms: {}", candidates.len());
            for candidate in &candidates {
                println!("  order number {}", candidate.order.number());
            }
            return Err(error);
        }
    };
    println!("Accepted: order number {}", placed.number());

    // Amending changes the order number. Use the new one from here on.
    let live: OrderRef = match account.amend(&placed, amended_price).await {
        Ok(amended) => {
            println!("Amended: order number {}", amended.number());
            amended
        }
        Err(error) if error.order_definitely_not_placed() => {
            println!("The amend was not accepted: {error}");
            placed
        }
        Err(error) => return Err(error),
    };
    show(&account).await?;

    account.cancel(&live).await?;
    println!("Cancelled: order number {}", live.number());
    show(&account).await
}

/// Prints the five most recent of today's orders.
async fn show(account: &KisAccount<Paper>) -> hoga_kis::Result<()> {
    for record in account.orders().await?.iter().take(5) {
        println!(
            "  {} {:?} {:?} {} {} shares, filled {}, remaining {}",
            record.order.number(),
            record.kind,
            record.side,
            record.name.as_deref().unwrap_or(""),
            record.quantity,
            record.filled_quantity,
            record.remaining_quantity
        );
    }
    Ok(())
}
