//! Accounts (`docs/spec/toss-account.md`).
//!
//! A client of Toss Securities can reach several accounts. Each request on an account names
//! it by the account sequence, a number the broker assigns, sent in a header (TOSS-HTTP-66).
//!
//! A test named `toss_account_N` refers to requirement `TOSS-ACCOUNT-N` of the spec.

use std::fmt;

use hoga_core::{
    AccountId, Error, ErrorKind, LiveMode, LiveReadOnly, LiveTrading, OrdersAllowed, Result,
};
use serde::Deserialize;

use crate::client::Toss;
use crate::http::{ApiGroup, Mutation, Path, Query, Raw, Request};

const ACCOUNTS_PATH: &str = "/api/v1/accounts";

/// The number Toss Securities uses to name an account in a request.
///
/// It is not the account number: it is a small positive integer that only means something
/// together with the client that listed it. List the accounts once with
/// [`Toss::accounts`], keep the sequence in your configuration, and build the handle from it
/// on later runs without a request.
///
/// `Debug` does not show the number.
///
/// ```
/// use hoga_toss::{AccountSeq, ErrorKind};
///
/// let seq = AccountSeq::new(1)?;
/// assert_eq!(seq.get(), 1);
/// assert_eq!(format!("{seq:?}"), "AccountSeq(****)");
///
/// assert_eq!(AccountSeq::new(0).unwrap_err().kind(), ErrorKind::InvalidRequest);
/// # Ok::<(), hoga_toss::Error>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct AccountSeq(i64);

impl AccountSeq {
    /// Takes a sequence read from configuration.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::InvalidRequest`] when the number is zero or negative
    /// (TOSS-ACCOUNT-7). The message does not include the number.
    pub fn new(seq: i64) -> Result<Self> {
        if seq <= 0 {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "an account sequence must be a positive number",
            ));
        }
        Ok(Self(seq))
    }

    /// The number, as Toss Securities gave it.
    ///
    /// Do not put the returned value in a log or an error message.
    #[must_use]
    pub fn get(self) -> i64 {
        self.0
    }
}

impl fmt::Debug for AccountSeq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccountSeq(****)")
    }
}

/// One account of the list [`Toss::accounts`] returns.
///
/// ```no_run
/// # async fn example(toss: &hoga_toss::Toss) -> hoga_toss::Result<()> {
/// for entry in toss.accounts().await? {
///     // The number is shown redacted; the sequence is what later calls need.
///     println!("{} {:?}", entry.number, entry.kind);
///     let account = toss.account(entry.seq);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AccountEntry {
    /// The sequence that names the account in requests.
    pub seq: AccountSeq,
    /// The account number. Its `Debug` and `Display` output is redacted.
    pub number: AccountId,
    /// What kind of account it is.
    pub kind: AccountKind,
}

/// The kind of an account.
///
/// ```
/// use hoga_toss::AccountKind;
///
/// fn describe(kind: &AccountKind) -> &str {
///     match kind {
///         AccountKind::Brokerage => "general trading",
///         AccountKind::Other(name) => name,
///         _ => "unknown",
///     }
/// }
/// assert_eq!(describe(&AccountKind::Brokerage), "general trading");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AccountKind {
    /// A general trading account (`BROKERAGE`), the only kind the API lists today.
    Brokerage,
    /// A kind this version does not know, as the broker named it.
    Other(String),
}

/// One element of the list, read leniently so that a wrong type is reported by field
/// (TOSS-ACCOUNT-5).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireAccount {
    #[serde(default)]
    account_seq: Option<serde_json::Value>,
    #[serde(default)]
    account_no: Option<serde_json::Value>,
    #[serde(default)]
    account_type: Option<serde_json::Value>,
}

impl WireAccount {
    fn into_entry(self) -> Result<AccountEntry> {
        let seq = self
            .account_seq
            .as_ref()
            .and_then(serde_json::Value::as_i64)
            .and_then(|seq| AccountSeq::new(seq).ok())
            .ok_or_else(|| unreadable("accountSeq"))?;
        let number = self
            .account_no
            .as_ref()
            .and_then(serde_json::Value::as_str)
            .and_then(|number| AccountId::new(number).ok())
            .ok_or_else(|| unreadable("accountNo"))?;
        let kind = match self
            .account_type
            .as_ref()
            .and_then(serde_json::Value::as_str)
        {
            Some("BROKERAGE") => AccountKind::Brokerage,
            Some(other) => AccountKind::Other(other.to_owned()),
            None => return Err(unreadable("accountType")),
        };
        Ok(AccountEntry { seq, number, kind })
    }
}

/// The error for a field that cannot be read. It names the field and never holds its value.
fn unreadable(field: &'static str) -> Error {
    Error::new(
        ErrorKind::Decode,
        format!("the list of accounts has an account without a usable {field}"),
    )
}

impl<M: LiveMode> Toss<M> {
    /// The accounts this client can use.
    ///
    /// Toss Securities allows this call once a second, and the answer rarely changes: list
    /// the accounts once and keep the [`AccountSeq`] of the one you use. The API lists
    /// general trading accounts only. A client without one gets an empty list.
    ///
    /// ```no_run
    /// # async fn example(toss: &hoga_toss::Toss) -> hoga_toss::Result<()> {
    /// let accounts = toss.accounts().await?;
    /// if let Some(first) = accounts.first() {
    ///     let account = toss.account(first.seq);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Decode`] when the list cannot be read; the error names the field and
    /// does not contain its value. Otherwise the errors of any query.
    pub async fn accounts(&self) -> Result<Vec<AccountEntry>> {
        let request = Request::get(Path::fixed(ACCOUNTS_PATH), ApiGroup::Account, Vec::new());
        let raw = self.query(request).await?;
        raw.result::<Vec<WireAccount>>()?
            .into_iter()
            .map(WireAccount::into_entry)
            .collect()
    }

    /// The handle of an account. Nothing is sent and nothing can fail here: a sequence this
    /// client cannot use is reported by the first call on the handle, as
    /// [`ErrorKind::NotFound`].
    ///
    /// ```
    /// use hoga_toss::{AccountSeq, Toss};
    ///
    /// # fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let account = toss.account(AccountSeq::new(1)?);
    /// assert_eq!(account.seq().get(), 1);
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn account(&self, seq: AccountSeq) -> TossAccount<M> {
        TossAccount {
            toss: self.clone(),
            seq,
        }
    }
}

/// An account of a client.
///
/// The features that belong to an account hang on this handle. It shares the connections,
/// the token and the rate limiters with the client it came from and keeps them alive.
/// Cloning is cheap. `Debug` does not show the sequence.
///
/// ```
/// use hoga_toss::{AccountSeq, LiveReadOnly, Toss, TossAccount};
///
/// fn first(toss: &Toss<LiveReadOnly>) -> hoga_toss::Result<TossAccount<LiveReadOnly>> {
///     Ok(toss.account(AccountSeq::new(1)?))
/// }
/// ```
///
/// A handle of a client with order permission is a [`Broker`](hoga_core::Broker). A
/// read-only handle does not implement [`Trading`](hoga_core::Trading) (TOSS-TRAIT-5):
///
/// ```compile_fail
/// fn trading<T: hoga_toss::Trading>() {}
///
/// trading::<hoga_toss::TossAccount<hoga_toss::LiveReadOnly>>();
/// ```
pub struct TossAccount<M: LiveMode> {
    toss: Toss<M>,
    seq: AccountSeq,
}

impl<M: LiveMode> TossAccount<M> {
    /// The sequence that names this account.
    ///
    /// ```
    /// # fn example(account: &hoga_toss::TossAccount<hoga_toss::LiveReadOnly>) {
    /// let seq = account.seq();
    /// # }
    /// ```
    #[must_use]
    pub fn seq(&self) -> AccountSeq {
        self.seq
    }

    /// The client this account came from.
    pub(crate) fn client(&self) -> &Toss<M> {
        &self.toss
    }

    /// Sends a query on this account (TOSS-ACCOUNT-10).
    pub(crate) async fn query(&self, request: Request<Query>) -> Result<Raw> {
        self.toss.query(request.on_account(self.seq)).await
    }
}

impl<M: OrdersAllowed + LiveMode> TossAccount<M> {
    /// Sends an order, amend or cancel request on this account. It exists only in the mode
    /// that allows orders (TOSS-ACCOUNT-11).
    pub(crate) async fn mutate(&self, request: Request<Mutation>) -> Result<Raw> {
        self.toss.mutate(request.on_account(self.seq)).await
    }
}

impl TossAccount<LiveTrading> {
    /// Lowers this to the same account without order permission. Everything is shared and
    /// no request is sent. There is no conversion in the other direction.
    ///
    /// ```
    /// use hoga_toss::{LiveReadOnly, LiveTrading, TossAccount};
    ///
    /// fn viewer(trader: &TossAccount<LiveTrading>) -> TossAccount<LiveReadOnly> {
    ///     trader.read_only()
    /// }
    /// ```
    ///
    /// A read-only handle has no such method.
    ///
    /// ```compile_fail
    /// use hoga_toss::{LiveReadOnly, TossAccount};
    ///
    /// fn viewer(viewer: &TossAccount<LiveReadOnly>) -> TossAccount<LiveReadOnly> {
    ///     viewer.read_only()
    /// }
    /// ```
    #[must_use]
    pub fn read_only(&self) -> TossAccount<LiveReadOnly> {
        TossAccount {
            toss: self.toss.read_only(),
            seq: self.seq,
        }
    }
}

impl<M: LiveMode> Clone for TossAccount<M> {
    fn clone(&self) -> Self {
        Self {
            toss: self.toss.clone(),
            seq: self.seq,
        }
    }
}

impl<M: LiveMode> fmt::Debug for TossAccount<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TossAccount")
            .field("seq", &self.seq)
            .field("client", &self.toss)
            .finish()
    }
}

#[cfg(test)]
mod tests;
