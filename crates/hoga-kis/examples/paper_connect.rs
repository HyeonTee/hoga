//! Connects to the paper server and obtains a token.
//!
//! Set the `HOGA_KIS_PAPER_APP_KEY` and `HOGA_KIS_PAPER_APP_SECRET` environment variables before
//! running. hoga does not read `.env` files. The token is stored in the directory given as the
//! first argument (default `.hoga`). Running again uses the stored token and sends no token
//! issuance request.
//!
//! ```text
//! cargo run -p hoga-kis --example paper_connect
//! ```

use hoga_kis::Kis;

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kis::Result<()> {
    let cache_dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| ".hoga".to_owned());

    let kis = Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    // The Debug output shows no app key, app secret or token.
    println!("{kis:#?}");
    Ok(())
}
