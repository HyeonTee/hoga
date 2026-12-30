//! One account of a client (`docs/spec/kis-account.md`).

use std::fmt;

use hoga_core::{AccountId, Error, ErrorKind, Mode, Result};

use crate::client::Kis;

#[cfg(test)]
mod tests;

/// One account of a [`Kis`] client: what the account holds, what it can buy, and its orders.
///
/// A key of Korea Investment & Securities (KIS) can act on several accounts, so the account
/// queries and the orders are here and not on [`Kis`]. Get one with [`Kis::account`]. It shares
/// the connections, the token and the rate limiter of the client it came from, and it is cheap
/// to clone.
///
/// ```no_run
/// use hoga_kis::{AccountId, Kis};
///
/// # async fn example() -> hoga_kis::Result<()> {
/// let kis = Kis::builder()
///     .credentials_from_env()?
///     .token_cache_dir(".hoga")?
///     .build()
///     .await?;
///
/// let account = kis.account(AccountId::new("12345678-01")?)?;
/// let portfolio = account.portfolio().await?;
/// println!("positions worth {}", portfolio.balance.valuation);
/// # Ok(())
/// # }
/// ```
///
/// The handle is the value that is a whole [`Broker`](hoga_core::Broker): it serves market
/// data through its client as well. The client stands for no account, so it is not one
/// (KIS-TRAIT-7):
///
/// ```compile_fail
/// fn broker<T: hoga_kis::Broker>() {}
///
/// broker::<hoga_kis::Kis<hoga_kis::Paper>>();
/// ```
///
/// A handle of a client that may not place orders does not implement
/// [`Trading`](hoga_core::Trading) (KIS-TRAIT-7):
///
/// ```compile_fail
/// fn trading<T: hoga_kis::Trading>() {}
///
/// trading::<hoga_kis::KisAccount<hoga_kis::LiveReadOnly>>();
/// ```
pub struct KisAccount<M: Mode = hoga_core::Paper> {
    kis: Kis<M>,
    id: AccountId,
}

impl<M: Mode> Kis<M> {
    /// Binds this client to one account.
    ///
    /// The account number is 10 digits: the 8-digit account number (`CANO`) followed by the
    /// 2-digit product code. The product code of a general account is `01`. hoga does not fill
    /// in the product code on the caller's behalf. Nothing is sent: whether the account belongs
    /// to the key shows at the first request.
    ///
    /// ```
    /// use hoga_kis::{AccountId, ErrorKind, Kis};
    ///
    /// # fn example(kis: &Kis) -> hoga_kis::Result<()> {
    /// let account = kis.account(AccountId::new("12345678-01")?)?;
    /// assert_eq!(account.id().expose(), "1234567801");
    ///
    /// let error = kis.account(AccountId::new("12345678")?).unwrap_err();
    /// assert_eq!(error.kind(), ErrorKind::InvalidRequest);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`ErrorKind::InvalidRequest`] if the account number is not 10 digits. The message does
    /// not include the number.
    pub fn account(&self, id: AccountId) -> Result<KisAccount<M>> {
        if id.expose().len() != 10 || id.expose().split_at_checked(8).is_none() {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "a KIS account number must be 10 digits: an 8-digit account number followed by \
                 a 2-digit product code (the product code of a general account is 01)",
            ));
        }
        Ok(KisAccount {
            kis: self.clone(),
            id,
        })
    }
}

impl<M: Mode> KisAccount<M> {
    /// The account. Only its last four digits show when printed.
    #[must_use]
    pub const fn id(&self) -> &AccountId {
        &self.id
    }

    /// The client this account came from, for what does not depend on an account: quotes,
    /// order books, candles and the realtime connection.
    #[must_use]
    pub const fn client(&self) -> &Kis<M> {
        &self.kis
    }

    /// The 8-digit account number (`CANO`) and the 2-digit product code.
    pub(crate) fn parts(&self) -> (&str, &str) {
        let digits = self.id.expose();
        // The length was checked in `Kis::account`, so the fallback is never taken.
        digits.split_at_checked(8).unwrap_or((digits, ""))
    }
}

impl<M: Mode> Clone for KisAccount<M> {
    fn clone(&self) -> Self {
        Self {
            kis: self.kis.clone(),
            id: self.id.clone(),
        }
    }
}

impl<M: Mode> fmt::Debug for KisAccount<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KisAccount")
            .field("id", &self.id)
            .field("mode", &M::NAME)
            .finish_non_exhaustive()
    }
}
