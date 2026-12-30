//! Queries the quote from the paper server.
//!
//! Set the `HOGA_KIS_PAPER_APP_KEY` and `HOGA_KIS_PAPER_APP_SECRET` environment variables before
//! running. The first argument is the symbol code (default `005930`). The second is the directory
//! that stores the token (default `.hoga`).
//!
//! ```text
//! cargo run -p hoga-kis --example quote -- 005930
//! ```

use hoga_kis::{ErrorKind, Kis, QuoteSource, Symbol, Venue};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kis::Result<()> {
    let mut args = std::env::args().skip(1);
    let code = args.next().unwrap_or_else(|| "005930".to_owned());
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());
    let symbol = Symbol::kr(&code)?;

    let kis = Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    let sources = [
        ("KRX", QuoteSource::Venue(Venue::Krx)),
        ("NXT", QuoteSource::Venue(Venue::Nxt)),
        ("consolidated", QuoteSource::Consolidated),
    ];
    for (name, source) in sources {
        match kis.quote_on(symbol, source).await {
            Ok(quote) => {
                print!("{symbol} {name}: last price {}", quote.price);
                // A field a broker does not give is `None`. This broker gives all three.
                if let (Some(change), Some(rate)) = (quote.change, quote.change_rate) {
                    print!(" ({:+}, {rate}%)", change.as_decimal());
                }
                if let Some(volume) = quote.volume {
                    print!(", volume {volume}");
                }
                println!();
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                println!("{symbol} {name}: {error}");
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
