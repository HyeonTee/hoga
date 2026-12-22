//! Lists the symbols of KOSPI, KOSDAQ and KONEX and counts them by kind and state.
//!
//! Set the `HOGA_KIWOOM_PAPER_APP_KEY` and `HOGA_KIWOOM_PAPER_APP_SECRET` environment variables
//! before running. The first argument is text to look for in the names (none if left out), and
//! the second the directory that stores the token (default `.hoga`).
//!
//! ```text
//! cargo run -p hoga-kiwoom --example kiwoom_symbols -- 삼성
//! ```

use std::collections::BTreeMap;

use hoga_kiwoom::Kiwoom;

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kiwoom::Result<()> {
    let mut args = std::env::args().skip(1);
    let wanted = args.next().filter(|text| !text.is_empty());
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());

    let kiwoom = Kiwoom::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    let symbols = kiwoom.symbols().await?;
    println!("{} symbols", symbols.len());

    let mut counts = BTreeMap::new();
    for listed in &symbols {
        *counts
            .entry(format!("{:?} {:?}", listed.listing, listed.kind))
            .or_insert(0_usize) += 1;
    }
    for (group, count) in counts {
        println!("  {group}: {count}");
    }
    println!(
        "  halted {}, administrative issues {}, with a warning {}, on NXT {}",
        symbols.iter().filter(|listed| listed.halted).count(),
        symbols
            .iter()
            .filter(|listed| listed.administrative_issue)
            .count(),
        symbols
            .iter()
            .filter(|listed| listed.warning.is_some())
            .count(),
        symbols.iter().filter(|listed| listed.nxt).count(),
    );

    if let Some(wanted) = wanted {
        for listed in symbols
            .iter()
            .filter(|listed| listed.name.contains(&wanted))
            .take(20)
        {
            let price = listed
                .base_price
                .map_or_else(|| "-".to_owned(), |price| price.to_string());
            println!(
                "{} {} ({:?} {:?}) base price {price}, {} shares, listed {}",
                listed.symbol,
                listed.name,
                listed.listing,
                listed.kind,
                listed.shares,
                listed.listed_on
            );
        }
    }
    Ok(())
}
