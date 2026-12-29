//! Calls an API hoga has no method for: the brokers trading a symbol (`ka10002`).
//!
//! Set the `HOGA_KIWOOM_PAPER_APP_KEY` and `HOGA_KIWOOM_PAPER_APP_SECRET` environment variables
//! before running. The first argument is the symbol code (default `005930`) and the second
//! the directory that stores the token (default `.hoga`).
//!
//! hoga supplies the token, the rate limiter, retries and error classification; the path, the
//! API ID, the body and the shape of the response come from Kiwoom's API guide.
//!
//! ```text
//! cargo run -p hoga-kiwoom --example kiwoom_raw -- 005930
//! ```

use hoga_kiwoom::{Kiwoom, RawQuery};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct Body<'a> {
    stk_cd: &'a str,
}

/// The part of the response this example reads. Strings borrow from the response.
#[derive(Deserialize)]
struct Brokers<'a> {
    /// The broker selling the most.
    sel_trde_ori_nm_1: &'a str,
    /// The broker buying the most.
    buy_trde_ori_nm_1: &'a str,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kiwoom::Result<()> {
    let mut args = std::env::args().skip(1);
    let code = args.next().unwrap_or_else(|| "005930".to_owned());
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());

    let kiwoom = Kiwoom::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    let query = RawQuery::new("/api/dostk/stkinfo", "ka10002", &Body { stk_cd: &code })?;
    let response = kiwoom.raw_query(query).await?;

    let brokers: Brokers<'_> = response.decode()?;
    println!("{code} top seller: {}", brokers.sel_trde_ori_nm_1);
    println!("{code} top buyer:  {}", brokers.buy_trde_ori_nm_1);
    Ok(())
}
