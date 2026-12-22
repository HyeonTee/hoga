//! Order types (`docs/spec/kiwoom-buying-power.md`). Placing orders is not offered yet.

use hoga_core::Price;

/// The type of an order.
///
/// A limit order always has a price and a market order cannot have one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OrderType {
    /// Limit. Fills only at this price or a better one.
    Limit(Price),
    /// Market. Sets no price and goes in at whatever price it fills at now.
    Market,
}
