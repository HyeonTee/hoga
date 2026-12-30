//! Queries the order book from the paper server.
//!
//! Set the `HOGA_KIWOOM_PAPER_APP_KEY` and `HOGA_KIWOOM_PAPER_APP_SECRET` environment variables before
//! running. The first argument is the symbol code (default `005930`). The second is the directory
//! that stores the token (default `.hoga`).
//!
//! ```text
//! cargo run -p hoga-kiwoom --example kiwoom_order_book -- 005930
//! ```

use hoga_kiwoom::{ErrorKind, Kiwoom, QuoteSource, Symbol, Venue};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kiwoom::Result<()> {
    let mut args = std::env::args().skip(1);
    let code = args.next().unwrap_or_else(|| "005930".to_owned());
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());
    let symbol = Symbol::kr(&code)?;

    let kiwoom = Kiwoom::builder()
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
        let book = match kiwoom.order_book_on(symbol, source).await {
            Ok(book) => book,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                println!("{symbol} {name}: {error}");
                continue;
            }
            Err(error) => return Err(error),
        };
        // The totals are `None` at a broker whose order book does not carry them.
        if let (Some(ask), Some(bid)) = (book.total_ask_quantity, book.total_bid_quantity) {
            println!("{symbol} {name}: total ask quantity {ask} / total bid quantity {bid}");
        }
        // Print asks from the highest price down, then bids below them from the highest price
        // down.
        for level in book.asks.iter().take(3).rev() {
            println!(
                "  ask {:>9} {:>9}",
                level.price.to_string(),
                level.quantity.to_string()
            );
        }
        for level in book.bids.iter().take(3) {
            println!(
                "  bid {:>9} {:>9}",
                level.price.to_string(),
                level.quantity.to_string()
            );
        }
    }
    Ok(())
}
