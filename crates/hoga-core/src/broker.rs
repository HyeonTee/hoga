//! 증권사 크레이트를 구현할 때 쓰는 것.
//!
//! hoga를 쓰는 프로그램에는 필요 없다. 증권사 크레이트는 이 모듈을 다시 내보내지 않는다
//! (ADR-0016).

use jiff::Timestamp;

use crate::error::{Error, TransportFailure};
pub use crate::shared::{Registered, SharedKey, SharedRegistry};

/// 증권사 구현만 붙이는 오류의 표시.
///
/// 이 표시들은 요청이 어디까지 진행됐는지 아는 자리, 즉 요청을 보내는 증권사 구현에서만
/// 정할 수 있다. 그래서 [`Error`]의 공개 메서드가 아니라 이 trait으로 둔다.
pub trait ErrorExt: sealed::Sealed + Sized {
    /// 주문, 정정, 취소 요청이 확실히 접수되지 않았다고 표시한다.
    ///
    /// 요청을 보내기 전에 실패했거나 증권사가 거부 응답을 보낸 경우에만 부른다. 요청을
    /// 보내기 시작한 뒤 확정 응답을 받지 못한 오류에는 붙이지 않는다(ADR-0007).
    /// [`ErrorKind::OrderOutcomeUnknown`](crate::ErrorKind::OrderOutcomeUnknown) 오류에는
    /// 붙지 않는다.
    #[must_use]
    fn order_not_placed(self) -> Self;

    /// 주문, 정정, 취소 요청을 보내기 시작한 시각을 남긴다.
    ///
    /// 보내기 시작한 뒤의 오류에만 붙인다. 결과를 모르는 오류에는 반드시 붙인다. 호출한
    /// 쪽이 이 시각으로 주문 내역에서 그 주문을 찾는다(ADR-0007).
    #[must_use]
    fn with_order_sent_at(self, at: Timestamp) -> Self;

    /// 응답의 HTTP 상태 코드를 남긴다.
    #[must_use]
    fn with_http_status(self, status: u16) -> Self;

    /// 시간 제한을 넘어 실패했다고 표시한다.
    #[must_use]
    fn timed_out(self) -> Self;

    /// 연결을 맺지 못해 실패했다고 표시한다. 요청은 나가지 않았다.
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
