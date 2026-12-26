//! Downloads the list of listed symbols and searches it by name or code.
//!
//! Set the `HOGA_KIS_PAPER_APP_KEY` and `HOGA_KIS_PAPER_APP_SECRET` environment variables
//! before running. The first argument is the text to look for (default `삼성전자`), and the
//! second the directory that stores the token (default `.hoga`).
//!
//! ```text
//! cargo run -p hoga-kis --example symbols -- KODEX
//! ```

use hoga_kis::{Kis, Listing, SecurityKind};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kis::Result<()> {
    let mut args = std::env::args().skip(1);
    let wanted = args.next().unwrap_or_else(|| "삼성전자".to_owned());
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());

    let kis = Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    // The list changes about once a day: fetch it once and keep it.
    let symbols = kis.symbols().await?;
    let count = |listing: Listing| symbols.iter().filter(|s| s.listing == listing).count();
    println!(
        "{} symbols: KOSPI {}, KOSDAQ {}, KONEX {}; {} stocks, {} ETFs, {} on NXT",
        symbols.len(),
        count(Listing::Kospi),
        count(Listing::Kosdaq),
        count(Listing::Konex),
        symbols
            .iter()
            .filter(|s| s.kind == SecurityKind::Stock)
            .count(),
        symbols
            .iter()
            .filter(|s| s.kind == SecurityKind::Etf)
            .count(),
        symbols.iter().filter(|s| s.nxt).count(),
    );

    let found = symbols
        .iter()
        .filter(|s| s.name.contains(&wanted) || s.symbol.code() == wanted);
    for listed in found.take(10) {
        println!(
            "  {} {} {} {:?} {:?}{}",
            listed.symbol,
            listed.name,
            listed.isin.as_deref().unwrap_or("-"),
            listed.listing,
            listed.kind,
            if listed.nxt { " NXT" } else { "" },
        );
    }
    Ok(())
}
