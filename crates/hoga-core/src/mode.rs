//! 클라이언트의 모드 (ADR-0006).
//!
//! 모드는 환경(모의투자, 실전)과 주문 권한을 함께 나타내며, 클라이언트의 타입
//! 매개변수로 쓰인다. 값이 없는 타입이라 실행 중에는 아무 비용도 없다.

mod sealed {
    pub trait Sealed {}
}

/// 클라이언트의 모드. [`Paper`], [`LiveReadOnly`], [`LiveTrading`]만 구현한다.
///
/// 밖에서 구현할 수 없다. 모드가 늘어나면 주문 권한의 경계가 흐려지기 때문이다.
pub trait Mode: sealed::Sealed + Send + Sync + 'static {
    /// 기록과 `Debug` 출력에 쓰는 이름.
    const NAME: &'static str;
    /// 실전 환경인지.
    const LIVE: bool;
    /// 주문, 정정, 취소를 할 수 있는지. [`OrdersAllowed`]를 구현하는 모드에서 참이다.
    const ALLOWS_ORDERS: bool;
}

/// 주문, 정정, 취소를 할 수 있는 모드.
///
/// [`Paper`]와 [`LiveTrading`]이 구현한다. [`LiveReadOnly`]는 구현하지 않으므로, 이
/// trait을 요구하는 기능을 조회 전용 클라이언트로 호출하는 코드는 컴파일되지 않는다.
pub trait OrdersAllowed: Mode {}

/// 모의투자. 가상의 돈으로 거래한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Paper {}

/// 실전 환경의 조회 전용. 주문, 정정, 취소를 할 수 없다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LiveReadOnly {}

/// 실전 환경의 주문 허용. 실제 돈으로 주문이 나간다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LiveTrading {}

impl sealed::Sealed for Paper {}
impl sealed::Sealed for LiveReadOnly {}
impl sealed::Sealed for LiveTrading {}

impl Mode for Paper {
    const NAME: &'static str = "Paper";
    const LIVE: bool = false;
    const ALLOWS_ORDERS: bool = true;
}

impl Mode for LiveReadOnly {
    const NAME: &'static str = "LiveReadOnly";
    const LIVE: bool = true;
    const ALLOWS_ORDERS: bool = false;
}

impl Mode for LiveTrading {
    const NAME: &'static str = "LiveTrading";
    const LIVE: bool = true;
    const ALLOWS_ORDERS: bool = true;
}

impl OrdersAllowed for Paper {}
impl OrdersAllowed for LiveTrading {}

#[cfg(test)]
mod tests {
    use super::*;

    fn orders_allowed<M: OrdersAllowed>() -> &'static str {
        M::NAME
    }

    #[test]
    fn kis_client_5_only_the_live_modes_are_live() {
        let live = [Paper::LIVE, LiveReadOnly::LIVE, LiveTrading::LIVE];

        assert_eq!(live, [false, true, true]);
    }

    #[test]
    fn kis_client_6_paper_and_live_trading_allow_orders() {
        assert_eq!(orders_allowed::<Paper>(), "Paper");
        assert_eq!(orders_allowed::<LiveTrading>(), "LiveTrading");
        let allowed = [
            Paper::ALLOWS_ORDERS,
            LiveReadOnly::ALLOWS_ORDERS,
            LiveTrading::ALLOWS_ORDERS,
        ];
        assert_eq!(allowed, [true, false, true]);
    }
}
