//! Client for the Korea Investment & Securities (KIS) Open API.
//!
//! [`Kis`] is the client; create one with [`Kis::builder`]. It offers the quote
//! ([`Kis::quote`]), the order book ([`Kis::order_book`]), candles ([`Kis::candles`],
//! [`Kis::minute_candles`]), the market calendar ([`Kis::market_days`]), realtime trades, order
//! books and order updates ([`Kis::realtime`]), and the list of listed symbols (`Kis::symbols`,
//! behind the `symbols` feature, which is on by default).
//!
//! What belongs to one account is on [`KisAccount`], which [`Kis::account`] returns: the balance
//! and positions ([`KisAccount::portfolio`]), buying power ([`KisAccount::buying_power`]),
//! orders ([`KisAccount::place`], [`KisAccount::amend`], [`KisAccount::cancel`]), today's
//! orders ([`KisAccount::orders`]) and reconciliation of an order whose outcome is unknown
//! ([`KisAccount::find_orders`]).
//!
//! The values these return implement `serde::Serialize`, so they can be written out as JSON
//! or to any other `serde` format. A value that holds an account number (an order update) does not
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

mod account;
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
mod support;
#[cfg(feature = "symbols")]
mod symbols;
#[cfg(test)]
mod test_log;
mod traits;
mod wire;

pub use account::KisAccount;
pub use calendar::MarketDay;
pub use client::{Kis, KisBuilder};
pub use credentials::Credentials;
pub use hoga_core::{
    Account, AccountId, Amount, Balance, BoxFuture, Broker, BrokerError, BuyingPower, Candle,
    CandlePeriod, DynAccount, DynBroker, DynMarketData, DynRealtimeMarketData, DynRealtimeOrders,
    DynTrading, Error, ErrorKind, FileTokenStore, Level, ListedSymbol, Listing, LiveReadOnly,
    LiveTrading, Market, MarketData, MarketDataSupport, MemoryTokenStore, MinuteCandle, Mode,
    Order, OrderBook, OrderBuilder, OrderEvent, OrderKind, OrderRecord, OrderRef, OrderType,
    OrderUpdate, OrdersAllowed, Paper, Percent, Portfolio, Position, Price, PriceChange, Priority,
    Quantity, Quote, QuoteSource, RateLimit, RateLimiter, RealtimeMarketData, RealtimeOrders,
    Result, RetryPolicy, Routing, Secret, SecurityKind, Side, StoredToken, Symbol, SymbolState,
    TokenKey, TokenStore, Trade, Trading, TradingSupport, TradingWarning, Venue, WhenLimited, jiff,
    mode, rust_decimal,
};
pub use realtime::{Gap, KisOrders, Realtime, RealtimeBuilder, Subscription, Update, WhenFull};

/// Types that represent the state of the builder.
///
/// They are the type parameters of [`KisBuilder`]. You never construct them; they are for
/// naming the type when a builder is passed between functions.
pub mod builder {
    pub use crate::client::{HasCredentials, HasTokenStore, NoCredentials, NoTokenStore};
    pub use crate::realtime::{NoPlaintext, PlaintextAllowed};
}
