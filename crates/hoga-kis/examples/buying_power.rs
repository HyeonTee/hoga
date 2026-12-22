//! Queries how much of a symbol a paper account can buy.
//!
//! Set the `HOGA_KIS_PAPER_APP_KEY`, `HOGA_KIS_PAPER_APP_SECRET` and `HOGA_KIS_PAPER_ACCOUNT`
//! (10 digits) environment variables before running. The first argument is the symbol code
//! (default `005930`), the second a limit price (a market order if left out), and the third the
//! directory that stores the token (default `.hoga`).
//!
//! ```text
//! cargo run -p hoga-kis --example buying_power -- 005930 180000
//! ```

use hoga_kis::{AccountId, Error, ErrorKind, Kis, OrderType, Symbol};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kis::Result<()> {
    let mut args = std::env::args().skip(1);
    let code = args.next().unwrap_or_else(|| "005930".to_owned());
    let order_type = match args.next().filter(|price| !price.is_empty()) {
        Some(price) => OrderType::Limit(price.parse()?),
        None => OrderType::Market,
    };
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());
    let symbol = Symbol::kr(&code)?;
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

    // Only the last four digits of the account number are printed.
    let power = kis.buying_power(&account, symbol, order_type).await?;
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
