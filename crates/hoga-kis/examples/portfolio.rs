//! Queries the balance and positions of a paper account.
//!
//! Set the `HOGA_KIS_PAPER_APP_KEY`, `HOGA_KIS_PAPER_APP_SECRET` and `HOGA_KIS_PAPER_ACCOUNT`
//! environment variables before running. The account number is 10 digits: the 8-digit account
//! number (`CANO`) followed by the 2-digit product code (for example `12345678-01`). It is this
//! example that reads the account number from an environment variable; hoga does not read it from
//! anywhere. The first argument is the directory that stores the token (default `.hoga`).
//!
//! ```text
//! cargo run -p hoga-kis --example portfolio
//! ```

use hoga_kis::{AccountId, Error, ErrorKind, Kis};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kis::Result<()> {
    let cache_dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| ".hoga".to_owned());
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
    let account = kis.account(account)?;
    let portfolio = account.portfolio().await?;
    let balance = &portfolio.balance;
    println!("Account {}", account.id());
    // A field a broker does not give is `None`.
    if let Some(deposit) = balance.deposit {
        println!("  deposit {deposit}");
    }
    if let Some(total_assets) = balance.total_assets {
        println!("  total assets {total_assets}");
    }
    if let Some(net_assets) = balance.net_assets {
        println!("  net assets {net_assets}");
    }
    println!(
        "  {} positions: purchase amount {}, valuation {}, profit and loss {}",
        portfolio.positions.len(),
        balance.purchase_amount,
        balance.valuation,
        balance.profit_loss
    );
    for position in &portfolio.positions {
        println!(
            "  {} {}: {} shares, average {} -> last {}, profit and loss {} ({}%)",
            position.symbol,
            position.name,
            position.quantity,
            position.average_price,
            position.price,
            position.profit_loss,
            position.profit_loss_rate
        );
        if let Some(orderable) = position.orderable_quantity {
            println!("    {orderable} shares can be ordered now");
        }
    }
    Ok(())
}
