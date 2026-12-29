//! What hoga's broker crates share below their public API.
//!
//! **This crate is not meant for use by programs.** Depend on a broker crate or on `hoga`
//! instead. It is published because the broker crates depend on it, and it may break
//! compatibility in any release (ADR-0016).
//!
//! - [`tokens`]: obtaining and refreshing access tokens (`docs/spec/transport-auth.md`).
//! - [`http`]: the HTTP transport (`docs/spec/transport-http.md`).
//! - [`limit`]: the interface between a request and the rate limiter.
//! - [`realtime`]: the loop that keeps a realtime connection alive
//!   (`docs/spec/transport-realtime.md`).

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

pub mod http;
pub mod limit;
pub mod realtime;
#[cfg(test)]
mod test_log;
pub mod tokens;
