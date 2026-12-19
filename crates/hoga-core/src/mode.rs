//! 클라이언트의 모드와 환경 (ADR-0006, `docs/spec/core-mode.md`).
//!
//! 모드는 환경(모의투자, 실전)과 주문 권한을 함께 나타내며, 클라이언트의 타입
//! 매개변수로 쓰인다. 값이 없는 타입이라 실행 중에는 아무 비용도 없다.
//!
//! 모드마다 환경과 주문 권한을 연관 타입으로 한 번만 적는다. [`Mode::LIVE`],
//! [`Mode::ALLOWS_ORDERS`], [`OrdersAllowed`]는 모두 그 두 타입에서 나오므로 서로 어긋날
//! 수 없다.

mod sealed {
    pub trait Sealed {}
}

/// 증권사가 따로 운영하는 거래 환경. [`PaperEnvironment`]와 [`LiveEnvironment`]만
/// 구현한다.
///
/// 키와 접속 주소가 환경마다 다르다. 인증 정보의 타입 매개변수로 쓰여, 모의투자 키를
/// 실전 클라이언트에 넣는 코드를 컴파일되지 않게 한다.
pub trait Environment: sealed::Sealed + Send + Sync + 'static {
    /// 기록과 `Debug` 출력에 쓰는 이름.
    const NAME: &'static str;
    /// 실제 돈이 오가는 환경인지.
    const LIVE: bool;
}

/// 모의투자 환경. 모드 [`Paper`]가 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaperEnvironment {}

/// 실전 환경. 실제 돈이 오간다. 모드 [`LiveReadOnly`]와 [`LiveTrading`]이 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LiveEnvironment {}

/// 주문 권한. [`Permitted`]와 [`Forbidden`]만 구현한다.
pub trait OrderPermission: sealed::Sealed + Send + Sync + 'static {
    /// 주문할 수 있는지.
    const ALLOWED: bool;
}

/// 주문, 정정, 취소를 할 수 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permitted {}

/// 주문, 정정, 취소를 할 수 없다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Forbidden {}

/// 클라이언트의 모드. [`Paper`], [`LiveReadOnly`], [`LiveTrading`]만 구현한다.
///
/// 밖에서 구현할 수 없다 (CORE-MODE-1). 모드가 늘어나면 주문 권한의 경계가 흐려지기
/// 때문이다.
///
/// ```compile_fail
/// use hoga_core::mode::{LiveEnvironment, Mode, Permitted};
///
/// enum Mine {}
///
/// impl Mode for Mine {
///     type Environment = LiveEnvironment;
///     type Orders = Permitted;
///     const NAME: &'static str = "mine";
/// }
/// ```
pub trait Mode: sealed::Sealed + Send + Sync + 'static {
    /// 이 모드가 쓰는 환경.
    type Environment: Environment;
    /// 이 모드의 주문 권한.
    type Orders: OrderPermission;

    /// 기록과 `Debug` 출력에 쓰는 이름.
    const NAME: &'static str;
    /// 실전 환경인지. 환경에서 정해진다.
    const LIVE: bool = <Self::Environment as Environment>::LIVE;
    /// 주문, 정정, 취소를 할 수 있는지. 주문 권한에서 정해지며 [`OrdersAllowed`]를
    /// 구현하는 모드에서 참이다.
    const ALLOWS_ORDERS: bool = <Self::Orders as OrderPermission>::ALLOWED;
}

/// 주문, 정정, 취소를 할 수 있는 모드.
///
/// 주문 권한이 [`Permitted`]인 모드, 곧 [`Paper`]와 [`LiveTrading`]이 구현한다. 이
/// trait을 요구하는 기능을 조회 전용 클라이언트로 호출하는 코드는 컴파일되지 않는다.
///
/// ```
/// use hoga_core::{LiveTrading, OrdersAllowed, Paper};
///
/// fn can_order<M: OrdersAllowed>() {}
///
/// can_order::<Paper>();
/// can_order::<LiveTrading>();
/// ```
///
/// ```compile_fail
/// use hoga_core::{LiveReadOnly, OrdersAllowed};
///
/// fn can_order<M: OrdersAllowed>() {}
///
/// can_order::<LiveReadOnly>();
/// ```
pub trait OrdersAllowed: Mode<Orders = Permitted> {}

impl<M: Mode<Orders = Permitted>> OrdersAllowed for M {}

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
impl sealed::Sealed for PaperEnvironment {}
impl sealed::Sealed for LiveEnvironment {}
impl sealed::Sealed for LiveReadOnly {}
impl sealed::Sealed for LiveTrading {}
impl sealed::Sealed for Permitted {}
impl sealed::Sealed for Forbidden {}

impl Environment for PaperEnvironment {
    const NAME: &'static str = "paper";
    const LIVE: bool = false;
}

impl Environment for LiveEnvironment {
    const NAME: &'static str = "live";
    const LIVE: bool = true;
}

impl OrderPermission for Permitted {
    const ALLOWED: bool = true;
}

impl OrderPermission for Forbidden {
    const ALLOWED: bool = false;
}

impl Mode for Paper {
    type Environment = PaperEnvironment;
    type Orders = Permitted;
    const NAME: &'static str = "Paper";
}

impl Mode for LiveReadOnly {
    type Environment = LiveEnvironment;
    type Orders = Forbidden;
    const NAME: &'static str = "LiveReadOnly";
}

impl Mode for LiveTrading {
    type Environment = LiveEnvironment;
    type Orders = Permitted;
    const NAME: &'static str = "LiveTrading";
}

#[cfg(test)]
mod tests {
    use super::*;

    fn orders_allowed<M: OrdersAllowed>() -> &'static str {
        M::NAME
    }

    #[test]
    fn core_mode_4_modes_environments_and_permissions_take_no_space() {
        assert_eq!(size_of::<Paper>(), 0);
        assert_eq!(size_of::<LiveReadOnly>(), 0);
        assert_eq!(size_of::<LiveTrading>(), 0);
        assert_eq!(size_of::<PaperEnvironment>(), 0);
        assert_eq!(size_of::<LiveEnvironment>(), 0);
        assert_eq!(size_of::<Permitted>(), 0);
        assert_eq!(size_of::<Forbidden>(), 0);
    }

    #[test]
    fn core_mode_2_only_the_live_modes_are_live() {
        let live = [Paper::LIVE, LiveReadOnly::LIVE, LiveTrading::LIVE];

        assert_eq!(live, [false, true, true]);
    }

    #[test]
    fn core_mode_3_paper_and_live_trading_allow_orders() {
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
