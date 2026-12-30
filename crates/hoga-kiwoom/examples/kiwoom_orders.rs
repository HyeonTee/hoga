//! Lists the orders placed today from the paper account of the key. Nothing is ordered.
//!
//! Set the `HOGA_KIWOOM_PAPER_APP_KEY` and `HOGA_KIWOOM_PAPER_APP_SECRET` environment variables
//! before running. The first argument is the directory that stores the token (default
//! `.hoga`).
//!
//! ```text
//! cargo run -p hoga-kiwoom --example kiwoom_orders
//! ```

use hoga_kiwoom::Kiwoom;

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kiwoom::Result<()> {
    let cache_dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| ".hoga".to_owned());

    let kiwoom = Kiwoom::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    let orders = kiwoom.orders().await?;
    println!("{} orders today", orders.len());
    for record in &orders {
        println!(
            "{} {:?} {:?} {} {} x{} at {:?}: filled {} at {:?}, {} left (original {:?})",
            record.ordered_at,
            record.kind,
            record.side,
            record.symbol,
            record.name.as_deref().unwrap_or(""),
            record.quantity,
            record.price,
            record.filled_quantity,
            record.average_fill_price,
            record.remaining_quantity,
            record.original,
        );
    }
    Ok(())
}
