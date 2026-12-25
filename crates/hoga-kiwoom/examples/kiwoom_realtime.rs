//! Prints trades, order books and the account's order updates from the paper server as they
//! happen. It places no order: updates appear when another program or app does.
//!
//! Set the `HOGA_KIWOOM_PAPER_APP_KEY` and `HOGA_KIWOOM_PAPER_APP_SECRET` environment variables
//! before running. The first argument is the symbol code (default `005930`), the second how many
//! seconds to listen (default 20), the third the quote source (`krx`, `nxt` or `consolidated`,
//! default `consolidated`), and the fourth the directory that stores the token (default
//! `.hoga`).
//!
//! Kiwoom Securities allows one realtime connection per app key: running this closes the
//! connection of any other program that uses the same key.
//!
//! ```text
//! cargo run -p hoga-kiwoom --example kiwoom_realtime -- 005930 20 consolidated
//! ```

use std::time::Duration;

use hoga_kiwoom::{Error, ErrorKind, Kiwoom, QuoteSource, Side, Symbol, Update, Venue};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kiwoom::Result<()> {
    let mut args = std::env::args().skip(1);
    let code = args.next().unwrap_or_else(|| "005930".to_owned());
    let seconds = args.next().and_then(|text| text.parse().ok()).unwrap_or(20);
    let source = match args.next().as_deref() {
        Some("krx") => QuoteSource::Venue(Venue::Krx),
        Some("nxt") => QuoteSource::Venue(Venue::Nxt),
        Some("consolidated") | None => QuoteSource::Consolidated,
        Some(_) => {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "the quote source is krx, nxt or consolidated",
            ));
        }
    };
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());
    let symbol = Symbol::kr(&code)?;

    let kiwoom = Kiwoom::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;
    let realtime = kiwoom.realtime().connect().await?;
    let mut trades = realtime.trades_on(&[symbol], source).await?;
    let mut books = realtime.order_books_on(&[symbol], source).await?;
    let mut updates = realtime.order_updates().await?;
    println!("listening to {symbol} for {seconds} seconds");

    let deadline = tokio::time::sleep(Duration::from_secs(seconds));
    tokio::pin!(deadline);
    let (mut trade_count, mut book_count) = (0_u32, 0_u32);
    loop {
        tokio::select! {
            () = &mut deadline => break,
            Some(update) = trades.next() => match update? {
                Update::Data(trade) => {
                    trade_count += 1;
                    let side = match trade.side {
                        Some(Side::Buy) => "buy ",
                        Some(Side::Sell) => "sell",
                        None => "    ",
                    };
                    println!(
                        "trade {} {} {:>9} x {:<6} ({}%) on {:?}",
                        trade.time,
                        side,
                        trade.price.to_string(),
                        trade.quantity.to_string(),
                        trade.change_rate,
                        trade.venue
                    );
                }
                Update::Gap(gap) => println!("trades may be missing: {gap:?}"),
                _ => {}
            },
            Some(update) = books.next() => match update? {
                Update::Data(book) => {
                    book_count += 1;
                    if let (Some(ask), Some(bid)) = (book.asks.first(), book.bids.first()) {
                        println!(
                            "book  bid {} x {} | ask {} x {}",
                            bid.price, bid.quantity, ask.price, ask.quantity
                        );
                    }
                }
                Update::Gap(gap) => println!("order books may be missing: {gap:?}"),
                _ => {}
            },
            Some(update) = updates.next() => match update? {
                Update::Data(update) => println!(
                    "order {} {} {:?} {:?}, {:?} open: {:?}",
                    update.order_number,
                    update.symbol,
                    update.kind,
                    update.side,
                    update.open_quantity,
                    update.event
                ),
                Update::Gap(gap) => println!("order updates may be missing: {gap:?}"),
                _ => {}
            },
        }
    }
    println!("{trade_count} trades and {book_count} order books in {seconds} seconds");
    Ok(())
}
