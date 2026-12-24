//! Deciding when a request may be sent (ADR-0009).

use hoga_core::{BoxFuture, Priority, RateLimiter, Result};

/// Decides when a request may be sent (ADR-0009).
///
/// It is called for every request, so it accepts dynamic dispatch and the allocation of one
/// future. That lets tests replace the limiter, and the cost is negligible next to the round
/// trip of one request.
pub trait Limiter: Send + Sync + 'static {
    /// Waits for a turn to call `api`, the broker's name for the API being called. A limiter
    /// that counts every API together ignores the name. On an error the request is not sent.
    fn acquire(&self, class: RequestClass, api: &'static str) -> BoxFuture<'_, Result<()>>;
}

/// The class the rate limiter uses to decide priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestClass {
    /// A query.
    Query,
    /// An order, amend or cancel.
    Mutation,
    /// Token issuance. It goes first because no other request can go out without a token.
    Issue,
}

impl RequestClass {
    /// The name of the class as it is logged.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Query => "query",
            Self::Mutation => "mutation",
            Self::Issue => "issue",
        }
    }

    /// The order when waiting in the rate limiter. Mutations and issuance go before queries.
    #[must_use]
    pub const fn priority(self) -> Priority {
        match self {
            Self::Query => Priority::Normal,
            Self::Mutation | Self::Issue => Priority::Urgent,
        }
    }
}

/// One limiter for every API.
impl Limiter for RateLimiter {
    fn acquire(&self, class: RequestClass, _api: &'static str) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            RateLimiter::acquire(self, class.priority()).await?;
            Ok(())
        })
    }
}
