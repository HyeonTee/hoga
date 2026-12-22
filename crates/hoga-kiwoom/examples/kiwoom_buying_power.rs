//! Queries how much of a symbol the paper account of the key can buy.
//!
//! Set the `HOGA_KIWOOM_PAPER_APP_KEY` and `HOGA_KIWOOM_PAPER_APP_SECRET` environment variables
//! before running. The first argument is the symbol code (default `005930`), the second a limit
//! price (a market order if left out), and the third the directory that stores the token
//! (default `.hoga`).
//!
//! ```text
//! cargo run -p hoga-kiwoom --example kiwoom_buying_power -- 005930 180000
//! ```

use hoga_kiwoom::{Kiwoom, OrderType, Symbol};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kiwoom::Result<()> {
    let mut args = std::env::args().skip(1);
    let code = args.next().unwrap_or_else(|| "005930".to_owned());
    let order_type = match args.next().filter(|price| !price.is_empty()) {
        Some(price) => OrderType::Limit(price.parse()?),
        None => OrderType::Market,
    };
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());
    let symbol = Symbol::kr(&code)?;

    let kiwoom = Kiwoom::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    // Only the last four digits of the account number are printed.
    let account = kiwoom.account().await?;
    let power = kiwoom.buying_power(symbol, order_type).await?;
    println!("Account {account}, {symbol}, {order_type:?}");
    println!("  cash for orders {}", power.cash);
    println!(
        "  can buy {} shares ({}) at {} a share",
        power.quantity, power.amount, power.unit_price
    );
    println!(
        "  with margin buying: {} shares ({})",
        power.margin_quantity, power.margin_amount
    );
    Ok(())
}
