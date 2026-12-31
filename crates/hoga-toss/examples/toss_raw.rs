//! Calls an API hoga has no method for: the symbols that rose the most today.
//!
//! Toss Securities has no paper trading, so this connects to the live server, with a client
//! that cannot place orders. Set the `HOGA_TOSS_LIVE_CLIENT_ID` and
//! `HOGA_TOSS_LIVE_CLIENT_SECRET` environment variables before running, from an IP address
//! registered for the client. The first argument is the market (`KR` or `US`, default `KR`)
//! and the second the directory that stores the token (default `.hoga`).
//!
//! hoga supplies the token, the rate limiter, retries and error classification; the path, the
//! group, the parameters and the shape of `result` come from the documentation of Toss
//! Securities.
//!
//! ```text
//! cargo run -p hoga-toss --example toss_raw -- US
//! ```

use hoga_toss::{ApiGroup, RawQuery, Toss};
use serde::Deserialize;

/// The part of `result` this example reads. Strings borrow from the response.
#[derive(Deserialize)]
struct Rankings<'a> {
    #[serde(borrow)]
    rankings: Vec<Ranked<'a>>,
}

#[derive(Deserialize)]
struct Ranked<'a> {
    rank: u32,
    symbol: &'a str,
    currency: &'a str,
    #[serde(borrow)]
    price: Price<'a>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Price<'a> {
    last_price: &'a str,
    /// A fraction: `0.0125` is 1.25%.
    change_rate: Option<&'a str>,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_toss::Result<()> {
    let mut args = std::env::args().skip(1);
    let market = args.next().unwrap_or_else(|| "KR".to_owned());
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());

    // A `Toss<LiveReadOnly>`: it has no way to send a raw mutation.
    let toss = Toss::builder()
        .live()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    let query = RawQuery::get("/api/v1/rankings", ApiGroup::Ranking)
        .param("type", "TOP_GAINERS")
        .param("marketCountry", market)
        .param("duration", "1d")
        .param("count", "5");
    let response = toss.raw_query(query).await?;

    let result: Rankings<'_> = response.decode()?;
    for ranked in &result.rankings {
        println!(
            "{}. {} {} {} ({})",
            ranked.rank,
            ranked.symbol,
            ranked.price.last_price,
            ranked.currency,
            ranked.price.change_rate.unwrap_or("-"),
        );
    }
    Ok(())
}
