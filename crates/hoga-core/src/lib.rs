//! Foundation types for hoga.
//!
//! This crate holds the types whose shape does not depend on any broker (ADR-0002): errors,
//! secrets, modes, symbols and amounts, token stores, the rate limiter, the retry policy and
//! realtime subscriptions.
//! Broker crates re-export the public types of this crate, so a program that uses a broker
//! crate does not need to depend on this crate directly (ADR-0016).
//!
//! Items that are only needed to implement a broker crate live in the [`broker`] module.
//!
//! The `core-*.md` specs under `docs/spec/` in the repository define the behaviour. A test
//! named `core_token_N` points at requirement `CORE-TOKEN-N` in `core-token-store.md`, and the
//! other specs follow the same scheme.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod account;
pub mod broker;
mod decimal;
mod error;
mod listing;
mod market;
pub mod mode;
mod order;
mod portfolio;
mod rate;
pub mod realtime;
mod retry;
mod secret;
mod shared;
mod support;
mod symbol;
#[cfg(test)]
mod test_log;
mod token;
mod traits;

pub use account::AccountId;
pub use decimal::{Amount, Percent, Price, PriceChange, Quantity};
pub use error::{BrokerError, Error, ErrorKind, Result};
/// `jiff`, used for the expiry time of a [`StoredToken`] (ADR-0015).
pub use jiff;
pub use listing::{ListedSymbol, Listing, SecurityKind, SymbolState, TradingWarning};
pub use market::{Candle, CandlePeriod, Level, MinuteCandle, OrderBook, Quote, Side, Trade};
pub use mode::{LiveMode, LiveReadOnly, LiveTrading, Mode, OrdersAllowed, Paper};
pub use order::{
    Order, OrderBuilder, OrderEvent, OrderKind, OrderRecord, OrderRef, OrderType, OrderUpdate,
};
pub use portfolio::{Balance, BuyingPower, Portfolio, Position};
pub use rate::{Priority, RateLimit, RateLimiter, WhenLimited};
pub use retry::RetryPolicy;
/// `rust_decimal`, used to convert [`Price`] and the other decimal types to and from decimals
/// (ADR-0005).
pub use rust_decimal;
pub use secret::Secret;
pub use support::{MarketDataSupport, TradingSupport};
pub use symbol::{Market, QuoteSource, Routing, Symbol, Venue};
pub use token::{BoxFuture, FileTokenStore, MemoryTokenStore, StoredToken, TokenKey, TokenStore};
pub use traits::{
    Account, Broker, DynAccount, DynBroker, DynMarketData, DynRealtimeMarketData,
    DynRealtimeOrders, DynTrading, MarketData, RealtimeMarketData, RealtimeOrders, Trading,
};
