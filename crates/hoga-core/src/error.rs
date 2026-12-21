//! 오류 타입 (ADR-0010).

use std::fmt;
use std::sync::Arc;

use jiff::Timestamp;

/// hoga의 함수가 돌려주는 결과.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// hoga의 오류.
///
/// [`kind`](Self::kind)로 증권사와 무관한 분류를 얻고, 증권사가 응답한 오류라면
/// [`broker`](Self::broker)로 원본 코드와 메시지를 얻는다. `Display`와 `Debug` 출력에는
/// 앱 키, 시크릿, 토큰이 들어가지 않는다.
///
/// 복제할 수 있다. 하나의 실패를 기다리던 여러 요청이 같은 오류를 받을 때 쓴다. 복제본은
/// 원인이 된 오류를 원본과 함께 가리킨다.
#[derive(Clone)]
pub struct Error {
    inner: Box<Inner>,
}

#[derive(Clone)]
struct Inner {
    kind: ErrorKind,
    message: String,
    broker: Option<BrokerError>,
    /// 응답을 받았다면 그 HTTP 상태 코드. 증권사 오류가 아니어도 남는다.
    http_status: Option<u16>,
    /// 통신 실패의 세부. `Transport`일 때만 뜻이 있다.
    transport: Option<TransportFailure>,
    order_not_placed: bool,
    /// 주문, 정정, 취소 요청을 보내기 시작한 시각.
    order_sent_at: Option<Timestamp>,
    source: Option<Arc<dyn std::error::Error + Send + Sync + 'static>>,
}

/// 통신 실패의 세부.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransportFailure {
    /// 연결을 맺지 못했다.
    Connect,
    /// 시간 제한을 넘었다.
    Timeout,
}

impl Error {
    /// 분류와 메시지로 오류를 만든다.
    ///
    /// 증권사 구현과 [`TokenStore`](crate::TokenStore) 구현이 쓰는 생성자다. 메시지에
    /// 비밀값, 계좌번호, 응답 본문을 넣지 않는다.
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

    /// 원인이 된 오류를 붙인다. 비밀값을 담을 수 있는 오류는 붙이지 않는다.
    #[must_use]
    pub fn with_source(
        mut self,
        source: impl Into<Box<dyn std::error::Error + Send + Sync + 'static>>,
    ) -> Self {
        self.inner.source = Some(Arc::from(source.into()));
        self
    }

    /// 증권사가 응답한 원본 오류를 붙인다. 그 응답의 HTTP 상태 코드도 함께 남는다.
    #[must_use]
    pub fn with_broker(mut self, broker: BrokerError) -> Self {
        if let Some(status) = broker.http_status {
            self.inner.http_status = Some(status);
        }
        self.inner.broker = Some(broker);
        self
    }

    pub(crate) fn set_order_not_placed(mut self) -> Self {
        // 결과를 모르는 오류는 "접수되지 않음"이 될 수 없다 (ADR-0007).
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

    /// 증권사와 무관한 분류.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        self.inner.kind
    }

    /// 증권사가 응답한 원본 오류. 증권사의 응답에서 나온 오류가 아니면 `None`이다.
    #[must_use]
    pub fn broker(&self) -> Option<&BrokerError> {
        self.inner.broker.as_ref()
    }

    /// 응답의 HTTP 상태 코드. 응답을 받지 못했으면 `None`이다.
    ///
    /// 증권사가 판정할 수 없는 응답(게이트웨이의 502 등)을 보낸 경우에도 상태 코드가
    /// 남는다. 그때 [`broker`](Self::broker)는 `None`이다.
    #[must_use]
    pub fn http_status(&self) -> Option<u16> {
        self.inner.http_status
    }

    /// 시간 제한을 넘어 실패했는지. [`ErrorKind::Transport`]에서만 참일 수 있다.
    #[must_use]
    pub fn is_timeout(&self) -> bool {
        self.inner.transport == Some(TransportFailure::Timeout)
    }

    /// 연결을 맺지 못해 실패했는지. 이때 요청은 나가지 않았다.
    /// [`ErrorKind::Transport`]에서만 참일 수 있다.
    #[must_use]
    pub fn is_connect(&self) -> bool {
        self.inner.transport == Some(TransportFailure::Connect)
    }

    /// 주문, 정정, 취소 요청이 확실히 접수되지 않았는지.
    ///
    /// 참이면 그 요청은 증권사에 접수되지 않았다. 다시 주문할지는 호출한 쪽이 정하며,
    /// hoga는 이 경우에도 요청을 다시 보내지 않는다. 거짓이면 접수됐을 수도 있으므로
    /// 주문 내역으로 확인해야 한다. 주문, 정정, 취소가 아닌 요청의 오류에서는 뜻이 없고
    /// 거짓이다.
    ///
    /// [`is_retryable`](Self::is_retryable)과는 다른 질문이다. 잔고 부족으로 거부된
    /// 주문은 다시 보낼 만하지 않지만 확실히 접수되지 않았다.
    #[must_use]
    pub fn order_definitely_not_placed(&self) -> bool {
        self.inner.order_not_placed
    }

    /// 주문, 정정, 취소 요청을 보내기 시작한 시각.
    ///
    /// 결과를 알 수 없는 주문([`ErrorKind::OrderOutcomeUnknown`])을 주문 내역과 대조할 때
    /// 쓴다. 그 주문이 접수됐다면 이 시각보다 뒤에 접수됐다. 이 프로그램의 시계로 잰
    /// 값이라 증권사의 시계와 조금 다를 수 있다. 요청을 보내지 않았거나 주문, 정정,
    /// 취소가 아닌 요청의 오류에서는 `None`이다.
    #[must_use]
    pub fn order_sent_at(&self) -> Option<Timestamp> {
        self.inner.order_sent_at
    }

    /// 같은 요청을 나중에 다시 보내 볼 만한 오류인지.
    ///
    /// 분류만으로 정해진다. hoga가 자동으로 다시 보낸다는 뜻이 아니다. 주문의 결과를
    /// 알 수 없는 경우에는 항상 거짓이다.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        // 분류를 더하면 여기서 컴파일 오류가 나도록 모든 분류를 적는다.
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
            write!(f, " (증권사 응답 {broker})")?;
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

/// 오류의 분류.
///
/// 분류는 앞으로 늘어날 수 있으므로 `match`에는 `_` 가지를 둔다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// 인증 정보가 틀렸거나 권한이 없다.
    Auth,
    /// 호출 제한에 걸렸다. 증권사가 거부했거나, 기다리지 않도록 설정한 제한기가 요청을
    /// 보내지 않았다.
    RateLimited,
    /// 요청 내용이 잘못됐다.
    InvalidRequest,
    /// 가리킨 대상이 없다. 없는 종목, 없는 주문 번호가 해당한다. 요청의 형식은 맞다.
    NotFound,
    /// 증권사가 주문을 거부했다. 주문은 접수되지 않았다.
    OrderRejected,
    /// 주문을 보냈으나 결과를 알 수 없다. 접수되었을 수도 있다.
    OrderOutcomeUnknown,
    /// 장 운영 시간이 아니다.
    MarketClosed,
    /// 이 증권사나 환경이 지원하지 않는 기능이다.
    Unsupported,
    /// hoga의 설정이 잘못됐다. 인증 정보가 없거나 형식이 틀린 경우, 토큰 파일의 권한이
    /// 너무 넓은 경우가 해당한다. 요청을 보내기 전에 드러난다.
    Configuration,
    /// 토큰 저장소를 읽거나 쓰지 못했다.
    Storage,
    /// 연결, TLS, 시간 초과 같은 통신 실패.
    Transport,
    /// 증권사의 응답을 해석하지 못했다.
    Decode,
    /// 위에 속하지 않는 증권사 오류.
    Other,
}

/// 증권사가 응답한 오류의 원본.
///
/// `Display`는 `코드: 메시지`를 출력한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokerError {
    broker: &'static str,
    code: String,
    message: String,
    http_status: Option<u16>,
}

impl BrokerError {
    /// 증권사의 이름, 오류 코드, 메시지 원문, HTTP 상태 코드로 만든다.
    ///
    /// 증권사의 이름은 [`TokenKey`](crate::TokenKey)의 증권사 표기와 같게 쓴다.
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

    /// 오류를 응답한 증권사. 같은 코드도 증권사마다 뜻이 다르다.
    #[must_use]
    pub fn broker(&self) -> &'static str {
        self.broker
    }

    /// 증권사의 오류 코드.
    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    /// 증권사의 오류 메시지 원문.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// 응답의 HTTP 상태 코드.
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
        let source = std::io::Error::other("연결이 끊겼습니다");
        let error = Error::new(ErrorKind::Transport, "요청이 실패했습니다")
            .with_broker(BrokerError::new("kis", "EGW00201", "초과", Some(500)))
            .with_source(source);

        assert_eq!(error.kind(), ErrorKind::Transport);
        assert!(error.to_string().contains("요청이 실패했습니다"));
        assert_eq!(error.broker().map(BrokerError::code), Some("EGW00201"));
        assert_eq!(error.http_status(), Some(500));
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(cause.as_deref(), Some("연결이 끊겼습니다"));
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

        // 결과를 모르는 오류에는 표시가 붙지 않는다.
        assert!(!unknown.order_definitely_not_placed());
        assert!(rejected.order_definitely_not_placed());
        assert!(before_send.order_definitely_not_placed());
        assert!(!query.order_definitely_not_placed());
    }

    #[test]
    fn core_error_5_display_includes_the_broker_code_and_message() {
        let error = Error::new(ErrorKind::RateLimited, "토큰 발급이 거부되었습니다").with_broker(
            BrokerError::new(
                "kis",
                "EGW00133".to_owned(),
                "잠시 후".to_owned(),
                Some(403),
            ),
        );

        assert_eq!(
            error.to_string(),
            "토큰 발급이 거부되었습니다 (증권사 응답 EGW00133: 잠시 후)"
        );
    }

    #[test]
    fn core_error_6_a_clone_carries_everything_the_original_does() {
        let original = Error::new(ErrorKind::RateLimited, "거부되었습니다")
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
