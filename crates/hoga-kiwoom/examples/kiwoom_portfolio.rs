//! Queries the balance and positions of the paper account of the key.
//!
//! Set the `HOGA_KIWOOM_PAPER_APP_KEY` and `HOGA_KIWOOM_PAPER_APP_SECRET` environment variables
//! before running. The first argument is the directory that stores the token (default
//! `.hoga`).
//!
//! ```text
//! cargo run -p hoga-kiwoom --example kiwoom_portfolio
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

    let portfolio = kiwoom.portfolio().await?;
    let balance = &portfolio.balance;
    // A field a broker does not give is `None`.
    if let Some(deposit) = balance.deposit {
        println!("deposit            {deposit}");
    }
    if let Some(settled) = balance.settled_deposit {
        println!("after settlement   {settled}");
    }
    println!("purchase amount    {}", balance.purchase_amount);
    println!("valuation          {}", balance.valuation);
    println!("profit and loss    {}", balance.profit_loss);
    if let Some(total_assets) = balance.total_assets {
        println!("total assets       {total_assets}");
    }
    for position in &portfolio.positions {
        println!(
            "{} {} x{} bought at {} now {} profit {} ({}%)",
            position.symbol,
            position.name,
            position.quantity,
            position.average_price,
            position.price,
            position.profit_loss,
            position.profit_loss_rate,
        );
        if let Some(orderable) = position.orderable_quantity {
            println!("  {orderable} can be ordered now");
        }
    }
    Ok(())
}
