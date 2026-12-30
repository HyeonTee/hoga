//! Client for the Toss Securities Open API.
//!
//! [`Toss`] is the client; create one with [`Toss::builder`]. Toss Securities has no paper
//! trading server, so every client reaches real accounts: the builder has no mode until
//! `.live()` is called, and placing orders needs `.allow_live_orders()` as well.
//!
//! This version holds the foundation: credentials ([`Credentials`]), the token, the client
//! and its builder, the HTTP layer underneath, and accounts ([`Toss::accounts`],
//! [`Toss::account`], [`TossAccount`]). The market data, portfolio, order and realtime
//! features are built on it and are not in this version yet.
//!
//! Foundation types such as errors, secrets and token stores live in `hoga-core` and are
//! re-exported here. Depending on this crate alone is enough.
//!
//! The behaviour is defined by the specs in the repository's `docs/spec/`: `toss-client.md`,
//! `toss-auth.md`, `toss-http.md` and `toss-account.md`. A test named `toss_client_N` refers to requirement
//! `TOSS-CLIENT-N` of the spec, and the other specs follow the same scheme.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

/// Compiles the code samples of the README, so that they cannot drift from the API.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct _Readme;

mod account;
mod client;
mod credentials;
mod http;
mod issue;
#[cfg(test)]
mod test_log;

pub use account::{AccountEntry, AccountKind, AccountSeq, TossAccount};
pub use client::{Toss, TossBuilder};
pub use credentials::Credentials;
pub use hoga_core::{
    AccountId, BoxFuture, BrokerError, Error, ErrorKind, FileTokenStore, LiveMode, LiveReadOnly,
    LiveTrading, MemoryTokenStore, Mode, OrdersAllowed, Priority, RateLimit, RateLimiter, Result,
    RetryPolicy, Secret, StoredToken, TokenKey, TokenStore, WhenLimited, jiff, mode,
};

/// Types that represent the state of the builder.
///
/// They are the type parameters of [`TossBuilder`]. You never construct them; they are for
/// naming the type when a builder is passed between functions.
pub mod builder {
    pub use crate::client::{HasCredentials, HasTokenStore, NoCredentials, NoMode, NoTokenStore};
}
