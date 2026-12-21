//! Items for implementing a broker crate.
//!
//! Programs that use hoga do not need this module. Broker crates do not re-export it
//! (ADR-0016).

use jiff::Timestamp;

use crate::error::{Error, TransportFailure};
pub use crate::shared::{Registered, SharedKey, SharedRegistry};

/// Error markers that only a broker implementation sets.
///
/// These markers can only be decided where it is known how far a request got, which is the
/// broker implementation that sends it. That is why they are on this trait and not public
/// methods of [`Error`].
pub trait ErrorExt: sealed::Sealed + Sized {
    /// Marks an order, amend or cancel request as definitely not accepted.
    ///
    /// Call this only when the request failed before it was sent or the broker answered with
    /// a rejection. Do not set it on an error where sending had started and no definite
    /// response arrived (ADR-0007). It has no effect on an
    /// [`ErrorKind::OrderOutcomeUnknown`](crate::ErrorKind::OrderOutcomeUnknown) error.
    #[must_use]
    fn order_not_placed(self) -> Self;

    /// Records the time at which sending an order, amend or cancel request started.
    ///
    /// Set this only on errors that happen after sending started, and always on errors with
    /// an unknown outcome. The caller uses this time to find the order in the order history
    /// (ADR-0007).
    #[must_use]
    fn with_order_sent_at(self, at: Timestamp) -> Self;

    /// Records the HTTP status code of the response.
    #[must_use]
    fn with_http_status(self, status: u16) -> Self;

    /// Marks the error as a failure caused by exceeding a timeout.
    #[must_use]
    fn timed_out(self) -> Self;

    /// Marks the error as a failure to establish a connection. The request was not sent.
    #[must_use]
    fn not_connected(self) -> Self;
}

impl ErrorExt for Error {
    fn order_not_placed(self) -> Self {
        self.set_order_not_placed()
    }

    fn with_order_sent_at(self, at: Timestamp) -> Self {
        self.set_order_sent_at(at)
    }

    fn with_http_status(self, status: u16) -> Self {
        self.set_http_status(status)
    }

    fn timed_out(self) -> Self {
        self.set_transport_failure(TransportFailure::Timeout)
    }

    fn not_connected(self) -> Self {
        self.set_transport_failure(TransportFailure::Connect)
    }
}

mod sealed {
    pub trait Sealed {}

    impl Sealed for crate::Error {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrokerError, ErrorKind};

    #[test]
    fn core_error_3_only_a_broker_implementation_marks_an_order_as_not_placed() {
        let rejected = Error::new(ErrorKind::OrderRejected, "x").order_not_placed();
        let unknown = Error::new(ErrorKind::OrderOutcomeUnknown, "x").order_not_placed();

        assert!(rejected.order_definitely_not_placed());
        assert!(!unknown.order_definitely_not_placed());
    }

    #[test]
    fn core_error_8_the_time_an_order_was_sent_is_kept_when_marked() {
        let at: Timestamp = "2026-12-21T00:11:51Z".parse().unwrap();
        let unknown = Error::new(ErrorKind::OrderOutcomeUnknown, "x").with_order_sent_at(at);
        let unsent = Error::new(ErrorKind::Transport, "x").order_not_placed();

        assert_eq!(unknown.order_sent_at(), Some(at));
        assert_eq!(unknown.clone().order_sent_at(), Some(at));
        assert!(!unknown.order_definitely_not_placed());
        assert_eq!(unsent.order_sent_at(), None);
    }

    #[test]
    fn core_error_4_the_http_status_is_kept_with_or_without_a_broker_error() {
        let unjudged = Error::new(ErrorKind::Transport, "x").with_http_status(502);
        let judged = Error::new(ErrorKind::RateLimited, "x").with_broker(BrokerError::new(
            "kis",
            "EGW00201",
            "초과",
            Some(500),
        ));

        assert_eq!(unjudged.http_status(), Some(502));
        assert!(unjudged.broker().is_none());
        assert_eq!(judged.http_status(), Some(500));
        assert_eq!(Error::new(ErrorKind::Other, "x").http_status(), None);
    }

    #[test]
    fn core_error_7_timeouts_and_connection_failures_are_told_apart() {
        let timeout = Error::new(ErrorKind::Transport, "x").timed_out();
        let connect = Error::new(ErrorKind::Transport, "x").not_connected();
        let other = Error::new(ErrorKind::Transport, "x");

        assert!(timeout.is_timeout() && !timeout.is_connect());
        assert!(connect.is_connect() && !connect.is_timeout());
        assert!(!other.is_timeout() && !other.is_connect());
    }
}
