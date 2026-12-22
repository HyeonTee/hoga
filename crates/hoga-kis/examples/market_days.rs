//! Queries the market calendar for the next two weeks from the live server.
//!
//! The paper server does not have this query, so this example needs live keys: set the
//! `HOGA_KIS_LIVE_APP_KEY` and `HOGA_KIS_LIVE_APP_SECRET` environment variables before running.
//! The client is a `Kis<LiveReadOnly>`, which cannot place orders. The first argument is the
//! directory that stores the token (default `.hoga`).
//!
//! Korea Investment & Securities (KIS) asks that the calendar be queried about once a day.
//!
//! ```text
//! cargo run -p hoga-kis --example market_days
//! ```

use hoga_kis::Kis;
use hoga_kis::jiff::{Timestamp, ToSpan, tz};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cache_dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| ".hoga".to_owned());

    let kis = Kis::builder()
        .live()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    // Today in Korean time (KST).
    let today = tz::offset(9).to_datetime(Timestamp::now()).date();
    let days = kis
        .market_days(today..=today.checked_add(2.weeks())?)
        .await?;
    for day in &days {
        let note = match (day.open, day.business_day) {
            (true, _) => "open",
            (false, true) => "closed (a business day)",
            (false, false) => "closed",
        };
        println!("{} {:?}: {note}", day.date, day.date.weekday());
    }
    Ok(())
}
