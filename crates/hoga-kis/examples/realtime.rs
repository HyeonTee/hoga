//! Prints trades, order books and order updates from the paper server as they happen.
//!
//! Set the `HOGA_KIS_PAPER_APP_KEY` and `HOGA_KIS_PAPER_APP_SECRET` environment variables before
//! running. The first argument is the symbol code (default `005930`), the second how many
//! seconds to listen (default 20), and the third the directory that stores the token (default
//! `.hoga`). If `HOGA_KIS_PAPER_HTS_ID` is set to the ID used to log in to KIS, the updates of the
//! orders placed under it are printed as well.
//!
//! The realtime connection of Korea Investment & Securities (KIS) is not encrypted, which is
//! why `allow_plaintext()` is needed. KIS allows one realtime connection per app key: close
//! other programs that use the same key first.
//!
//! ```text
//! cargo run -p hoga-kis --example realtime -- 005930 20
//! ```

use std::time::Duration;

use hoga_kis::{Kis, OrderEvent, Symbol, Update};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kis::Result<()> {
    let mut args = std::env::args().skip(1);
    let code = args.next().unwrap_or_else(|| "005930".to_owned());
    let seconds = args.next().and_then(|text| text.parse().ok()).unwrap_or(20);
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());
    let symbol = Symbol::kr(&code)?;

    let kis = Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;
    let realtime = kis.realtime().allow_plaintext().connect().await?;
    let mut trades = realtime.trades(&[symbol]).await?;
    let mut books = realtime.order_books(&[symbol]).await?;
    // Order updates are subscribed by HTS ID, not by symbol. Without one, this never yields.
    let mut updates = match std::env::var("HOGA_KIS_PAPER_HTS_ID") {
        Ok(hts_id) => Some(realtime.orders(&hts_id)?.order_updates().await?),
        Err(_) => None,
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
                        "trade {} {:>9} x {:<6} ({}%)",
                        trade.time, trade.price.to_string(), trade.quantity.to_string(), trade.change_rate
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
            Some(update) = async { updates.as_mut()?.next().await } => match update? {
                // Only the last four digits of the account number are printed.
                Update::Data(update) => match update.event {
                    OrderEvent::Accepted { quantity, price } => println!(
                        "order {} {:?} {:?} accepted: {quantity} at {price:?} (account {:?})",
                        update.order_number, update.kind, update.side, update.account
                    ),
                    OrderEvent::Filled { quantity, price } => println!(
                        "order {} {:?} filled: {quantity} at {price}",
                        update.order_number, update.side
                    ),
                    other => println!("order {} {other:?}", update.order_number),
                },
                Update::Gap(gap) => println!("order updates may be missing: {gap:?}"),
                _ => {}
            },
        }
    }
    println!("{trade_count} trades and {book_count} order books");
    // Dropping the subscriptions and the connection unsubscribes and closes.
    Ok(())
}
