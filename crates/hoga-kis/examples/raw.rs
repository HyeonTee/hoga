//! Calls an API hoga has no method for: the members (brokers) trading a symbol.
//!
//! Set the `HOGA_KIS_PAPER_APP_KEY` and `HOGA_KIS_PAPER_APP_SECRET` environment variables before
//! running. The first argument is the symbol code (default `005930`) and the second the
//! directory that stores the token (default `.hoga`).
//!
//! hoga supplies the token, the rate limiter, retries and error classification; the path, the
//! `tr_id`, the parameters and the shape of the response come from KIS's documentation.
//!
//! ```text
//! cargo run -p hoga-kis --example raw -- 005930
//! ```

use hoga_kis::{Kis, RawQuery};
use serde::Deserialize;

/// The part of the response this example reads. Strings borrow from the response.
#[derive(Deserialize)]
struct Members<'a> {
    #[serde(borrow)]
    output: Vec<Names<'a>>,
}

#[derive(Deserialize)]
struct Names<'a> {
    /// The member selling the most.
    seln_mbcr_name1: &'a str,
    /// The member buying the most.
    shnu_mbcr_name1: &'a str,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kis::Result<()> {
    let mut args = std::env::args().skip(1);
    let code = args.next().unwrap_or_else(|| "005930".to_owned());
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());

    let kis = Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    let response = kis
        .raw_query(
            RawQuery::get(
                "/uapi/domestic-stock/v1/quotations/inquire-member",
                "FHKST01010600",
            )
            .param("FID_COND_MRKT_DIV_CODE", "J")
            .param("FID_INPUT_ISCD", code.as_str()),
        )
        .await?;

    let members: Members<'_> = response.decode()?;
    for names in &members.output {
        println!("{code} top seller: {}", names.seln_mbcr_name1);
        println!("{code} top buyer:  {}", names.shnu_mbcr_name1);
    }
    Ok(())
}
