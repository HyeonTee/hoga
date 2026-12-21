//! Error types (ADR-0010).

use std::fmt;
use std::sync::Arc;

use jiff::Timestamp;

/// The result type returned by hoga functions.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// A hoga error.
///
/// [`kind`](Self::kind) gives a classification that does not depend on the broker. If the
/// error came from a broker response, [`broker`](Self::broker) gives the original code and
/// message. The `Display` and `Debug` output never contains an app key, an app secret or a
/// token.
///
/// The error can be cloned, so that several requests waiting on one failure can each receive
/// the same error. A clone shares the source error with the original.
#[derive(Clone)]
pub struct Error {
    inner: Box<Inner>,
}

#[derive(Clone)]
struct Inner {
    kind: ErrorKind,
    message: String,
    broker: Option<BrokerError>,
    /// The HTTP status code, if a response was received. Kept even when the response is not
    /// a broker error.
    http_status: Option<u16>,
    /// What kind of transport failure this is. Meaningful only for `Transport`.
    transport: Option<TransportFailure>,
    order_not_placed: bool,
    /// The time at which sending an order, amend or cancel request started.
    order_sent_at: Option<Timestamp>,
    source: Option<Arc<dyn std::error::Error + Send + Sync + 'static>>,
}

/// The kind of transport failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransportFailure {
    /// The connection could not be established.
    Connect,
    /// A timeout was exceeded.
    Timeout,
}

impl Error {
    /// Creates an error from a kind and a message.
    ///
    /// This constructor is for broker implementations and [`TokenStore`](crate::TokenStore)
    /// implementations. Do not put a secret, an account number or a response body in the
    /// message.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            inner: Box::new(Inner {
                kind,
                message: message.into(),
                broker: None,
                http_status: None,
                transport: None,
                order_not_placed: false,
                order_sent_at: None,
                source: None,
            }),
        }
    }

    /// Attaches the source error. Do not attach an error that may contain a secret.
    #[must_use]
    pub fn with_source(
        mut self,
        source: impl Into<Box<dyn std::error::Error + Send + Sync + 'static>>,
    ) -> Self {
        self.inner.source = Some(Arc::from(source.into()));
        self
    }

    /// Attaches the original error the broker responded with. The HTTP status code of that
    /// response is recorded as well.
    #[must_use]
    pub fn with_broker(mut self, broker: BrokerError) -> Self {
        if let Some(status) = broker.http_status {
            self.inner.http_status = Some(status);
        }
        self.inner.broker = Some(broker);
        self
    }

    pub(crate) fn set_order_not_placed(mut self) -> Self {
        // An error with an unknown outcome can never be "not accepted" (ADR-0007).
        if self.inner.kind != ErrorKind::OrderOutcomeUnknown {
            self.inner.order_not_placed = true;
        }
        self
    }

    pub(crate) fn set_order_sent_at(mut self, at: Timestamp) -> Self {
        self.inner.order_sent_at = Some(at);
        self
    }

    pub(crate) fn set_http_status(mut self, status: u16) -> Self {
        self.inner.http_status = Some(status);
        self
    }

    pub(crate) fn set_transport_failure(mut self, failure: TransportFailure) -> Self {
        self.inner.transport = Some(failure);
        self
    }

    /// Returns the broker-independent classification.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        self.inner.kind
    }

    /// Returns the original error the broker responded with, or `None` if the error did not
    /// come from a broker response.
    #[must_use]
    pub fn broker(&self) -> Option<&BrokerError> {
        self.inner.broker.as_ref()
    }

    /// Returns the HTTP status code of the response, or `None` if no response was received.
    ///
    /// The status code is kept even when the broker sent a response that cannot be judged,
    /// such as a 502 from a gateway. In that case [`broker`](Self::broker) is `None`.
    #[must_use]
    pub fn http_status(&self) -> Option<u16> {
        self.inner.http_status
    }

    /// Returns whether the failure was caused by exceeding a timeout.
    ///
    /// Can be true only for [`ErrorKind::Transport`].
    #[must_use]
    pub fn is_timeout(&self) -> bool {
        self.inner.transport == Some(TransportFailure::Timeout)
    }

    /// Returns whether the failure was a failure to establish a connection. In that case
    /// the request was not sent.
    ///
    /// Can be true only for [`ErrorKind::Transport`].
    #[must_use]
    pub fn is_connect(&self) -> bool {
        self.inner.transport == Some(TransportFailure::Connect)
    }

    /// Returns whether an order, amend or cancel request was definitely not accepted.
    ///
    /// If true, the broker did not accept the request. Whether to place the order again is
    /// the caller's decision; hoga does not resend the request in this case either. If
    /// false, the request may have been accepted, so check the order history. For errors
    /// from requests other than order, amend and cancel, the value has no meaning and is
    /// false.
    ///
    /// This is a different question from [`is_retryable`](Self::is_retryable). An order
    /// rejected for insufficient balance is not worth resending, but it was definitely not
    /// accepted.
    #[must_use]
    pub fn order_definitely_not_placed(&self) -> bool {
        self.inner.order_not_placed
    }

    /// Returns the time at which sending an order, amend or cancel request started.
    ///
    /// Use it to reconcile an order with an unknown outcome
    /// ([`ErrorKind::OrderOutcomeUnknown`]) against the order history. If the order was
    /// accepted, it was accepted after this time. The value is measured with this program's
    /// clock, so it may differ slightly from the broker's clock. It is `None` if the request
    /// was not sent, and for errors from requests other than order, amend and cancel.
    #[must_use]
    pub fn order_sent_at(&self) -> Option<Timestamp> {
        self.inner.order_sent_at
    }

    /// Returns whether it is worth sending the same request again later.
    ///
    /// The answer depends only on the kind. It does not mean that hoga resends the request
    /// automatically. It is always false when the outcome of an order is unknown.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        // Every kind is listed so that adding one is a compile error here.
        match self.inner.kind {
            ErrorKind::RateLimited | ErrorKind::Transport => true,
            ErrorKind::Auth
            | ErrorKind::InvalidRequest
            | ErrorKind::NotFound
            | ErrorKind::OrderRejected
            | ErrorKind::OrderOutcomeUnknown
            | ErrorKind::MarketClosed
            | ErrorKind::Unsupported
            | ErrorKind::Configuration
            | ErrorKind::Storage
            | ErrorKind::Decode
            | ErrorKind::Other => false,
        }
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Error")
            .field("kind", &self.inner.kind)
            .field("message", &self.inner.message)
            .field("broker", &self.inner.broker)
            .field("http_status", &self.inner.http_status)
            .field("transport", &self.inner.transport)
            .field("order_not_placed", &self.inner.order_not_placed)
            .field("order_sent_at", &self.inner.order_sent_at)
            .field("source", &self.inner.source)
            .finish()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.inner.message)?;
        if let Some(broker) = &self.inner.broker {
            write!(f, " (broker response {broker})")?;
        }
        Ok(())
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.inner.source {
            Some(source) => Some(source.as_ref()),
            None => None,
        }
    }
}

/// The classification of an error.
///
/// More kinds may be added later, so a `match` on this enum needs a `_` arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The credentials are wrong or lack permission.
    Auth,
    /// A rate limit was hit. Either the broker rejected the request, or a rate limiter
    /// configured not to wait did not send it.
    RateLimited,
    /// The request is invalid.
    InvalidRequest,
    /// The thing the request refers to does not exist, such as an unknown symbol or an
    /// unknown order number. The request itself is well formed.
    NotFound,
    /// The broker rejected the order. The order was not accepted.
    OrderRejected,
    /// The order was sent but its outcome is unknown. It may have been accepted.
    OrderOutcomeUnknown,
    /// The market is not open.
    MarketClosed,
    /// This broker or environment does not support the feature.
    Unsupported,
    /// hoga is misconfigured: for example, the credentials are missing or malformed, or the
    /// permissions of the token file are too broad. This is detected before a request is
    /// sent.
    Configuration,
    /// The token store could not be read or written.
    Storage,
    /// A transport failure such as a connection error, a TLS error or a timeout.
    Transport,
    /// The broker's response could not be decoded.
    Decode,
    /// A broker error that fits none of the kinds above.
    Other,
}

/// The original error a broker responded with.
///
/// `Display` prints `code: message`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokerError {
    broker: &'static str,
    code: String,
    message: String,
    http_status: Option<u16>,
}

impl BrokerError {
    /// Creates a broker error from the broker's name, the error code, the message exactly as
    /// the broker sent it, and the HTTP status code.
    ///
    /// Use the same broker name as in [`TokenKey`](crate::TokenKey).
    pub fn new(
        broker: &'static str,
        code: impl Into<String>,
        message: impl Into<String>,
        http_status: Option<u16>,
    ) -> Self {
        Self {
            broker,
            code: code.into(),
            message: message.into(),
            http_status,
        }
    }

    /// Returns the broker that responded with the error. The same code means different
    /// things at different brokers.
    #[must_use]
    pub fn broker(&self) -> &'static str {
        self.broker
    }

    /// Returns the broker's error code.
    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Returns the broker's error message, exactly as the broker sent it.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns the HTTP status code of the response.
    #[must_use]
    pub fn http_status(&self) -> Option<u16> {
        self.http_status
    }
}

impl fmt::Display for BrokerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for BrokerError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_error_1_an_error_carries_its_kind_message_broker_error_and_source() {
        let source = std::io::Error::other("connection lost");
        let error = Error::new(ErrorKind::Transport, "request failed")
            .with_broker(BrokerError::new("kis", "EGW00201", "초과", Some(500)))
            .with_source(source);

        assert_eq!(error.kind(), ErrorKind::Transport);
        assert!(error.to_string().contains("request failed"));
        assert_eq!(error.broker().map(BrokerError::code), Some("EGW00201"));
        assert_eq!(error.http_status(), Some(500));
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(cause.as_deref(), Some("connection lost"));
    }

    #[test]
    fn core_error_2_only_rate_limited_and_transport_are_retryable() {
        let retryable = [ErrorKind::RateLimited, ErrorKind::Transport];
        let all = [
            ErrorKind::Auth,
            ErrorKind::RateLimited,
            ErrorKind::InvalidRequest,
            ErrorKind::NotFound,
            ErrorKind::OrderRejected,
            ErrorKind::OrderOutcomeUnknown,
            ErrorKind::MarketClosed,
            ErrorKind::Unsupported,
            ErrorKind::Configuration,
            ErrorKind::Storage,
            ErrorKind::Transport,
            ErrorKind::Decode,
            ErrorKind::Other,
        ];

        for kind in all {
            assert_eq!(
                Error::new(kind, "x").is_retryable(),
                retryable.contains(&kind),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn core_error_3_order_is_not_marked_as_not_placed_unless_the_creator_says_so() {
        let unknown = Error::new(ErrorKind::OrderOutcomeUnknown, "x").set_order_not_placed();
        let rejected = Error::new(ErrorKind::OrderRejected, "x").set_order_not_placed();
        let before_send = Error::new(ErrorKind::Transport, "x").set_order_not_placed();
        let query = Error::new(ErrorKind::Transport, "x");

        // The marker is not set on an error with an unknown outcome.
        assert!(!unknown.order_definitely_not_placed());
        assert!(rejected.order_definitely_not_placed());
        assert!(before_send.order_definitely_not_placed());
        assert!(!query.order_definitely_not_placed());
    }

    #[test]
    fn core_error_5_display_includes_the_broker_code_and_message() {
        let error = Error::new(ErrorKind::RateLimited, "token issuance was rejected").with_broker(
            BrokerError::new(
                "kis",
                "EGW00133".to_owned(),
                "잠시 후".to_owned(),
                Some(403),
            ),
        );

        assert_eq!(
            error.to_string(),
            "token issuance was rejected (broker response EGW00133: 잠시 후)"
        );
    }

    #[test]
    fn core_error_6_a_clone_carries_everything_the_original_does() {
        let original = Error::new(ErrorKind::RateLimited, "rejected")
            .with_broker(BrokerError::new("kis", "EGW00133", "잠시 후", Some(403)))
            .with_source(std::io::Error::other("disk"))
            .set_order_not_placed();

        let clone = original.clone();

        assert_eq!(clone.kind(), original.kind());
        assert_eq!(clone.to_string(), original.to_string());
        assert_eq!(clone.broker(), original.broker());
        assert!(clone.order_definitely_not_placed());
        assert_eq!(clone.http_status(), Some(403));
        assert_eq!(clone.broker().unwrap().broker(), "kis");
        let source = std::error::Error::source(&clone).unwrap();
        assert_eq!(source.to_string(), "disk");
    }

    #[test]
    fn source_is_exposed_through_the_error_trait() {
        let io = std::io::Error::other("disk");
        let error = Error::new(ErrorKind::Storage, "x").with_source(io);

        let source = std::error::Error::source(&error).unwrap();
        assert_eq!(source.to_string(), "disk");
    }

    #[test]
    fn error_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync + 'static>() {}
        assert_send_sync::<Error>();
    }
}
