//! Client for the Korea Investment & Securities (KIS) Open API.
//!
//! [`Kis`] is the client; create one with [`Kis::builder`]. It offers the quote
//! ([`Kis::quote`]), the order book ([`Kis::order_book`]), candles ([`Kis::candles`],
//! [`Kis::minute_candles`]), the balance and positions ([`Kis::portfolio`]), buying power
//! ([`Kis::buying_power`]), the market calendar ([`Kis::market_days`]), orders ([`Kis::place`],
//! [`Kis::amend`], [`Kis::cancel`]), today's orders ([`Kis::orders`]), reconciliation of an
//! order whose outcome is unknown ([`Kis::find_orders`]), realtime trades, order books and
//! order updates ([`Kis::realtime`]), and the list of listed symbols (`Kis::symbols`, behind
//! the `symbols` feature, which is on by default).
//!
//! The values these return implement `serde::Serialize`, so they can be written out as JSON
//! or to any other `serde` format. Values that hold an account number do not
//! (`kis-serde.md`).
//!
//! Foundation types such as errors, secrets and token stores live in `hoga-core` and are
//! re-exported here. Depending on this crate alone is enough.
//!
//! The behaviour is defined by the specs in the repository's `docs/spec/`: `kis-client.md`,
//! `kis-quote.md`, `kis-order-book.md`, `kis-candle.md`, `kis-portfolio.md`,
//! `kis-buying-power.md`, `kis-calendar.md`, `kis-order.md`, `kis-realtime.md`, `kis-symbols.md`, `kis-serde.md`,
//! `kis-auth.md` and `kis-http.md`. A test named `kis_quote_N` refers to requirement
//! `KIS-QUOTE-N` of the spec, and the other specs follow the same scheme.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

/// Compiles the code samples of the READMEs, so that they cannot drift from the API.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
#[doc = include_str!("../../../README.md")]
#[doc = include_str!("../../../README.ko.md")]
struct _Readmes;

mod buying_power;
mod calendar;
mod candle;
mod client;
mod credentials;
mod environment;
mod http;
mod issue;
mod kst;
mod order;
mod order_book;
mod portfolio;
mod quote;
mod realtime;
#[cfg(test)]
mod serde_tests;
#[cfg(feature = "symbols")]
mod symbols;
#[cfg(test)]
mod test_log;
mod tokens;
mod wire;

pub use buying_power::BuyingPower;
pub use calendar::MarketDay;
pub use candle::{Candle, CandlePeriod, MinuteCandle};
pub use client::{Kis, KisBuilder};
pub use credentials::Credentials;
pub use hoga_core::{
    AccountId, Amount, BoxFuture, BrokerError, Error, ErrorKind, FileTokenStore, LiveReadOnly,
    LiveTrading, Market, MemoryTokenStore, Mode, OrdersAllowed, Paper, Percent, Price, PriceChange,
    Priority, Quantity, QuoteSource, RateLimit, RateLimiter, Result, RetryPolicy, Routing, Secret,
    StoredToken, Symbol, TokenKey, TokenStore, Venue, WhenLimited, jiff, mode, rust_decimal,
};
pub use order::{Order, OrderBuilder, OrderKind, OrderRecord, OrderRef, OrderType, Side};
pub use order_book::{Level, OrderBook};
pub use portfolio::{Balance, Portfolio, Position};
pub use quote::Quote;
pub use realtime::{
    Gap, OrderEvent, OrderUpdate, Realtime, RealtimeBuilder, Subscription, Trade, Update, WhenFull,
};
#[cfg(feature = "symbols")]
pub use symbols::{ListedSymbol, Listing, SecurityKind};

/// Types that represent the state of the builder.
///
/// They are the type parameters of [`KisBuilder`]. You never construct them; they are for
/// naming the type when a builder is passed between functions.
pub mod builder {
    pub use crate::client::{HasCredentials, HasTokenStore, NoCredentials, NoTokenStore};
    pub use crate::realtime::{NoPlaintext, PlaintextAllowed};
}
