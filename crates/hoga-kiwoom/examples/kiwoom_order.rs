//! Places a limit buy on the paper server that is too low to fill, amends it and cancels it.
//!
//! This sends real requests to the paper account of the key. Set the
//! `HOGA_KIWOOM_PAPER_APP_KEY` and `HOGA_KIWOOM_PAPER_APP_SECRET` environment variables before
//! running. The arguments are the symbol code, the price of the order and the price to amend
//! it to; pick prices well below the market and on the tick size. Run it during market hours.
//!
//! ```text
//! cargo run -p hoga-kiwoom --example kiwoom_order -- 005930 160000 160100
//! ```

use hoga_kiwoom::{Error, ErrorKind, Kiwoom, Order, Price, Quantity, Symbol};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kiwoom::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut next = |name: &str| {
        args.next().ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidRequest,
                format!("missing argument: {name}"),
            )
        })
    };
    let symbol = Symbol::kr(&next("symbol code")?)?;
    let price: Price = next("price")?.parse()?;
    let amended_price: Price = next("price to amend to")?.parse()?;

    let kiwoom = Kiwoom::builder()
        .credentials_from_env()?
        .token_cache_dir(".hoga")?
        .build()
        .await?;

    // Each request is sent once. If one fails, the example stops; it never tries again.
    let order = Order::buy(symbol, Quantity::from(1_u32)).limit(price)?;
    let placed = kiwoom.place(&order).await?;
    println!("placed    {}", placed.number());

    let amended = kiwoom.amend(&placed, amended_price).await?;
    println!("amended   {} -> {}", placed.number(), amended.number());

    kiwoom.cancel(&amended).await?;
    println!("cancelled {}", amended.number());

    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    for record in kiwoom.orders().await? {
        println!(
            "{} {:?} {:?} x{} at {:?}, {} left (original {:?})",
            record.order.number(),
            record.kind,
            record.side,
            record.quantity,
            record.price,
            record.remaining_quantity,
            record.original,
        );
    }
    Ok(())
}
