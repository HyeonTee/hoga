# Errors

- Status: Implemented
- Related ADRs: ADR-0007, ADR-0010, ADR-0011

## Scope

Covers the error type `Error`, its kind `ErrorKind`, and the broker's original error `BrokerError`, which every broker crate shares. How a broker's response maps to a kind is defined by that broker's spec.

## Public API

```rust
pub struct Error { /* private */ }

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self;
    pub fn with_broker(self, broker: BrokerError) -> Self;
    pub fn with_source(self, source: impl std::error::Error + Send + Sync + 'static) -> Self;
    pub fn kind(&self) -> ErrorKind;
    pub fn broker(&self) -> Option<&BrokerError>;
    pub fn http_status(&self) -> Option<u16>;
    pub fn is_timeout(&self) -> bool;
    pub fn is_connect(&self) -> bool;
    pub fn is_retryable(&self) -> bool;
    pub fn order_definitely_not_placed(&self) -> bool;
    pub fn order_sent_at(&self) -> Option<jiff::Timestamp>;
}

#[non_exhaustive]
pub enum ErrorKind { Auth, RateLimited, InvalidRequest, NotFound, OrderRejected, OrderOutcomeUnknown,
                     MarketClosed, Unsupported, Transport, Configuration, Storage, Decode, Other }

pub struct BrokerError { /* broker name, code, message, HTTP status */ }

impl BrokerError {
    pub fn new(broker: &'static str, code: impl Into<String>, message: impl Into<String>, http_status: Option<u16>) -> Self;
    pub fn broker(&self) -> &'static str;
    pub fn code(&self) -> &str;
    pub fn message(&self) -> &str;
    pub fn http_status(&self) -> Option<u16>;
}
impl Display for BrokerError { /* "code: message" */ }
impl std::error::Error for BrokerError {}

// Used only by broker implementations (hoga_core::broker)
pub trait ErrorExt {
    fn order_not_placed(self) -> Self;
    fn with_order_sent_at(self, at: jiff::Timestamp) -> Self;
    fn with_http_status(self, status: u16) -> Self;
    fn timed_out(self) -> Self;
    fn not_connected(self) -> Self;
}
```

## Requirements

- **CORE-ERROR-1**: `Error` holds a kind, a message, the broker's original error, an HTTP status and a source. The message and the source never contain a secret, an account number or a response body (ADR-0011).
- **CORE-ERROR-2**: `is_retryable` is true only when the kind is `RateLimited` or `Transport`. Adding a kind does not compile until this decision is updated (a `match` that lists every kind).
- **CORE-ERROR-3**: Only a broker implementation can attach the "order definitely not placed" mark, through `broker::ErrorExt::order_not_placed`. The mark is never attached to an `OrderOutcomeUnknown` error. An error without the mark means the outcome is unknown (ADR-0007).
- **CORE-ERROR-4**: `http_status` is the HTTP status code of the response, when one was received. It is kept even when the broker did not send an error that can be classified (for example a 502 from a gateway). Attaching an original error with `with_broker` keeps that error's status code as well.
- **CORE-ERROR-5**: `BrokerError` records which broker the error came from, because the same code means different things at different brokers. Its `Display` is `code: message`, and the `Display` of `Error` appends it.
- **CORE-ERROR-6**: `Error` can be cloned, and the clone holds everything the original holds. It is `Send` and `Sync`.
- **CORE-ERROR-7**: `is_timeout` and `is_connect` are true only for transport failures that a broker implementation marked with `ErrorExt::timed_out` or `not_connected`.
- **CORE-ERROR-8**: `order_sent_at` is the time at which sending of an order, amend or cancel request began. It has a value only on errors to which a broker implementation attached it with `ErrorExt::with_order_sent_at`. It is used to reconcile an order with an unknown outcome against the order history (ADR-0007). The error does not carry the contents of the order because the order types still live in the broker crates (ADR-0002) and the caller that placed the order already has them.

## Open questions

None.
