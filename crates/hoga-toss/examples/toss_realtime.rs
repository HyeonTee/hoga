//! Prints trades and order books of a symbol, and the order events of the first account, as
//! they happen. It places no order: order events appear when the app or another program
//! does.
//!
//! Toss Securities has no paper trading, so this connects to the live server, with a client
//! that cannot place orders. Set the `HOGA_TOSS_LIVE_CLIENT_ID` and
//! `HOGA_TOSS_LIVE_CLIENT_SECRET` environment variables before running, from an IP address
//! registered for the client. The first argument is the symbol code (default `005930`), the
//! second how many seconds to listen (default 20), and the third the directory that stores
//! the token (default `.hoga`).
//!
//! The server sends nothing when a subscription starts; the first line appears with the
//! next trade or change of the book, so run it during market hours.
//!
//! ```text
//! cargo run -p hoga-toss --example toss_realtime -- 005930 20
//! ```

use std::time::Duration;

use hoga_toss::{Symbol, Toss, Update};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_toss::Result<()> {
    let mut args = std::env::args().skip(1);
    let code = args.next().unwrap_or_else(|| "005930".to_owned());
    let seconds = args.next().and_then(|text| text.parse().ok()).unwrap_or(20);
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());
    let symbol = Symbol::kr(&code)?;

    // A `Toss<LiveReadOnly>`: it can look and listen, and cannot place orders.
    let toss = Toss::builder()
        .live()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;
    let realtime = toss.realtime().connect().await?;
    let mut trades = realtime.trades(&[symbol]).await?;
    let mut books = realtime.order_books(&[symbol]).await?;
    // The order events of the first account, if the client has one.
    let mut updates = match toss.accounts().await?.first() {
        Some(entry) => Some(realtime.orders(entry.seq).order_updates().await?),
        None => None,
    };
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
                    println!(
                        "trade {} {:>9} x {}",
                        trade.time,
                        trade.price.to_string(),
                        trade.quantity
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
                            "book  bid {} x {} | ask {} x {} ({} + {} levels)",
                            bid.price,
                            bid.quantity,
                            ask.price,
                            ask.quantity,
                            book.bids.len(),
                            book.asks.len()
                        );
                    }
                }
                Update::Gap(gap) => println!("order books may be missing: {gap:?}"),
                _ => {}
            },
            Some(update) = async {
                match updates.as_mut() {
                    Some(updates) => updates.next().await,
                    None => std::future::pending().await,
                }
            } => match update? {
                Update::Data(update) => println!(
                    "order {} {:?} {:?}, open {:?}: {:?}",
                    update.symbol,
                    update.kind,
                    update.side,
                    update.open_quantity,
                    update.event
                ),
                Update::Gap(gap) => println!("order events may be missing: {gap:?}"),
                _ => {}
            },
        }
    }
    println!("{trade_count} trades and {book_count} order books in {seconds} seconds");
    Ok(())
}
