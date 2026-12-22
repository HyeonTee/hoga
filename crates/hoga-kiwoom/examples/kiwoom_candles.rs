//! Queries candles from the paper server.
//!
//! Set the `HOGA_KIWOOM_PAPER_APP_KEY` and `HOGA_KIWOOM_PAPER_APP_SECRET` environment variables before
//! running. The first argument is the symbol code (default `005930`). The second is the directory
//! that stores the token (default `.hoga`).
//!
//! ```text
//! cargo run -p hoga-kiwoom --example kiwoom_candles -- 005930
//! ```

use hoga_kiwoom::jiff::{Timestamp, ToSpan, tz};
use hoga_kiwoom::{CandlePeriod, Kiwoom, Symbol};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let code = args.next().unwrap_or_else(|| "005930".to_owned());
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());
    let symbol = Symbol::kr(&code)?;

    let kiwoom = Kiwoom::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    // Today in Korean time (KST).
    let korea = tz::offset(9);
    let today = korea.to_datetime(Timestamp::now()).date();

    // Daily candles for the last three years. They arrive 600 at a time, so hoga keeps
    // fetching.
    let days = kiwoom
        .candles(
            symbol,
            CandlePeriod::Day,
            today.checked_sub(3.years())?..=today,
        )
        .await?;
    println!("{symbol}: {} daily candles", days.len());
    for candle in days.iter().rev().take(3) {
        println!(
            "  {} open {} high {} low {} close {} volume {}",
            candle.date, candle.open, candle.high, candle.low, candle.close, candle.volume
        );
    }

    let periods = [
        ("weekly", CandlePeriod::Week, 1.year()),
        ("monthly", CandlePeriod::Month, 3.years()),
        ("yearly", CandlePeriod::Year, 10.years()),
    ];
    for (name, period, span) in periods {
        let candles = kiwoom
            .candles(symbol, period, today.checked_sub(span)?..=today)
            .await?;
        match (candles.first(), candles.last()) {
            (Some(first), Some(last)) => println!(
                "{symbol}: {} {name} candles ({} to {})",
                candles.len(),
                first.date,
                last.date
            ),
            _ => println!("{symbol}: no {name} candles"),
        }
    }

    // One-minute candles for the most recent trading day.
    if let Some(last) = days.last() {
        let minutes = kiwoom.minute_candles(symbol, last.date).await?;
        println!(
            "{symbol} {}: {} one-minute candles",
            last.date,
            minutes.len()
        );
        for candle in minutes.iter().rev().take(3) {
            println!(
                "  {} open {} close {} volume {}",
                korea.to_datetime(candle.start).time(),
                candle.open,
                candle.close,
                candle.volume
            );
        }
    }
    Ok(())
}
