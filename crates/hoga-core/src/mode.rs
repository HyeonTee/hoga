//! Client modes and environments (ADR-0006, `docs/spec/core-mode.md`).
//!
//! A mode combines an environment (paper trading or live) with an order permission, and is
//! used as a type parameter of the client. Modes are uninhabited types, so they cost nothing
//! at run time.
//!
//! Each mode states its environment and its order permission once, as associated types.
//! [`Mode::LIVE`], [`Mode::ALLOWS_ORDERS`] and [`OrdersAllowed`] are all derived from those
//! two types, so they cannot disagree.

mod sealed {
    pub trait Sealed {}
}

/// A trading environment that a broker operates separately. Implemented only by
/// [`PaperEnvironment`] and [`LiveEnvironment`].
///
/// Keys and endpoints differ between environments. This trait is used as a type parameter
/// of the credentials, so that code which passes a paper trading key to a live client does
/// not compile.
pub trait Environment: sealed::Sealed + Send + Sync + 'static {
    /// The name used in logs and in `Debug` output.
    const NAME: &'static str;
    /// Whether real money moves in this environment.
    const LIVE: bool;
}

/// The paper trading environment. Used by the mode [`Paper`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaperEnvironment {}

/// The live environment, where real money moves. Used by the modes [`LiveReadOnly`] and
/// [`LiveTrading`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LiveEnvironment {}

/// An order permission. Implemented only by [`Permitted`] and [`Forbidden`].
pub trait OrderPermission: sealed::Sealed + Send + Sync + 'static {
    /// Whether orders can be placed.
    const ALLOWED: bool;
}

/// Orders can be placed, amended and cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permitted {}

/// Orders cannot be placed, amended or cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Forbidden {}

/// A client mode. Implemented only by [`Paper`], [`LiveReadOnly`] and [`LiveTrading`].
///
/// It cannot be implemented outside this crate (CORE-MODE-1), because additional modes would
/// blur the boundary of the order permission.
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
    /// The environment this mode uses.
    type Environment: Environment;
    /// The order permission of this mode.
    type Orders: OrderPermission;

    /// The name used in logs and in `Debug` output.
    const NAME: &'static str;
    /// Whether this is the live environment. Derived from the environment.
    const LIVE: bool = <Self::Environment as Environment>::LIVE;
    /// Whether orders can be placed, amended and cancelled. Derived from the order
    /// permission; true for the modes that implement [`OrdersAllowed`].
    const ALLOWS_ORDERS: bool = <Self::Orders as OrderPermission>::ALLOWED;
}

/// A mode in which orders can be placed, amended and cancelled.
///
/// Implemented by the modes whose order permission is [`Permitted`], namely [`Paper`] and
/// [`LiveTrading`]. Code that calls a feature requiring this trait on a read-only client
/// does not compile.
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
#[diagnostic::on_unimplemented(
    message = "a `{Self}` client cannot place, amend or cancel orders",
    label = "this mode has no order permission",
    note = "build the client with `.live().allow_live_orders()` to send live orders, or use a paper trading client"
)]
pub trait OrdersAllowed: Mode<Orders = Permitted> {}

impl<M: Mode<Orders = Permitted>> OrdersAllowed for M {}

/// A mode of the live environment.
///
/// Implemented by the modes whose environment is [`LiveEnvironment`], namely [`LiveReadOnly`]
/// and [`LiveTrading`]. A broker without a paper trading server takes its mode through this
/// trait, so a paper client of that broker cannot be named.
///
/// ```
/// use hoga_core::{LiveMode, LiveReadOnly, LiveTrading};
///
/// fn live<M: LiveMode>() {}
///
/// live::<LiveReadOnly>();
/// live::<LiveTrading>();
/// ```
///
/// ```compile_fail
/// use hoga_core::{LiveMode, Paper};
///
/// fn live<M: LiveMode>() {}
///
/// live::<Paper>();
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a mode of the live environment",
    label = "this broker has no paper trading server",
    note = "use `LiveReadOnly` or `LiveTrading`"
)]
pub trait LiveMode: Mode<Environment = LiveEnvironment> {}

impl<M: Mode<Environment = LiveEnvironment>> LiveMode for M {}

/// Paper trading. Trades use virtual money.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Paper {}

/// Read-only access to the live environment. Orders cannot be placed, amended or cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LiveReadOnly {}

/// The live environment with orders allowed. Orders are placed with real money.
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
    fn core_mode_5_the_live_modes_are_live_modes() {
        fn live<M: LiveMode>() -> bool {
            M::LIVE
        }

        assert!(live::<LiveReadOnly>());
        assert!(live::<LiveTrading>());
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
