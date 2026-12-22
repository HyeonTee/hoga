//! The account a key belongs to (`docs/spec/kiwoom-account.md`).

use hoga_core::{AccountId, Error, ErrorKind, Mode, Result};
use serde::Deserialize;

use crate::client::Kiwoom;
use crate::http::Request;
use crate::wire::Text;

const PATH: &str = "/api/dostk/acnt";
const API_ID: &str = "ka00001";

/// The request has no parameters. It is sent as an empty JSON object.
#[derive(serde::Serialize)]
struct Body {}

/// The field read from the response. Deserializing does not fail when the shape is wrong, so
/// that the error never carries the body, which holds the account number (ADR-0011).
#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(borrow, rename = "acctNo")]
    acct_no: Option<Text<'a>>,
}

impl<M: Mode> Kiwoom<M> {
    /// Queries which account this client's key belongs to.
    ///
    /// An app key of Kiwoom Securities is issued for one account, and every account query and
    /// order of this client acts on that account. That is why those methods take no account
    /// argument. Call this to check that the key is the one you meant to use.
    ///
    /// The value is redacted in debug output. Use [`AccountId::expose`] to read it.
    ///
    /// ```no_run
    /// use hoga_kiwoom::Kiwoom;
    ///
    /// # async fn example(kiwoom: Kiwoom, expected: &str) -> hoga_kiwoom::Result<()> {
    /// let account = kiwoom.account().await?;
    /// assert!(account.expose().starts_with(expected));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape.
    /// - Any other reason the request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn account(&self) -> Result<AccountId> {
        let raw = self.query(Request::query(PATH, API_ID, &Body {})?).await?;
        let wire: Wire<'_> = raw.decode()?;
        wire.acct_no
            .as_ref()
            .and_then(Text::as_str)
            .and_then(|text| AccountId::new(text).ok())
            // The value is left out of the error: it is an account number.
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Decode,
                    "account response: field `acctNo` is missing or is not an account number",
                )
            })
    }
}

#[cfg(test)]
mod tests;
