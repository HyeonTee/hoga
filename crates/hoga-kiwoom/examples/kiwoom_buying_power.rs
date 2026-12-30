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
    println!("  can buy for {}", power.amount);
    // A field a broker does not give is `None`. This broker gives all of them.
    if let Some(cash) = power.cash {
        println!("  cash for orders {cash}");
    }
    if let (Some(quantity), Some(unit_price)) = (power.quantity, power.unit_price) {
        println!("  can buy {quantity} shares at {unit_price} a share");
    }
    if let (Some(quantity), Some(amount)) = (power.margin_quantity, power.margin_amount) {
        println!("  with margin buying: {quantity} shares ({amount})");
    }
    Ok(())
}
