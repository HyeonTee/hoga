//! Client for the Toss Securities Open API.
//!
//! [`Toss`] is the client; create one with [`Toss::builder`]. Toss Securities has no paper
//! trading server, so every client reaches real accounts: the builder has no mode until
//! `.live()` is called, and placing orders needs `.allow_live_orders()` as well.
//!
//! This version holds credentials ([`Credentials`]), the token, the client and its builder,
//! accounts ([`Toss::accounts`], [`Toss::account`], [`TossAccount`]), and market data for
//! Korean symbols on the consolidated feed of KRX and NXT: the last price ([`Toss::quote`],
//! [`Toss::quotes`]), the price limits ([`Toss::price_limits`]), the order book
//! ([`Toss::order_book`]), daily and 1-minute candles ([`Toss::candles`],
//! [`Toss::minute_candles`]) and the list of listed symbols ([`Toss::symbols`]). An account
//! gives its Korean positions ([`TossAccount::portfolio`]), what it can sell
//! ([`TossAccount::sellable_quantity`]) and what it can buy with
//! ([`TossAccount::buying_power`]). An account of a client with order permission places,
//! amends and cancels orders ([`TossAccount::place`], [`TossAccount::amend`],
//! [`TossAccount::cancel`]), and any account reads today's orders ([`TossAccount::orders`],
//! [`TossAccount::find_orders`]). A realtime connection ([`Toss::realtime`], [`Realtime`])
//! gives the trades and order books of symbols and the order events of an account
//! ([`TossOrders`]). The client and its account handles implement the common traits
//! ([`MarketData`], [`Account`], [`Trading`]), and the realtime values the realtime ones.
//!
//! An API hoga has no method for (US stocks, conditional orders, rankings) can be called with
//! [`Toss::raw_query`], [`TossAccount::raw_query`] and [`TossAccount::raw_mutation`].
//!
//! The queries and realtime market data have been checked against the live server. The order
//! requests and the order events have been checked against a fake server only; Toss
//! Securities has no paper trading.
//!
//! Foundation types such as errors, secrets and token stores live in `hoga-core` and are
//! re-exported here. Depending on this crate alone is enough.
//!
//! The behaviour is defined by the specs in the repository's `docs/spec/`: `toss-client.md`,
//! `toss-auth.md`, `toss-http.md`, `toss-account.md`, `toss-quote.md`, `toss-order-book.md`,
//! `toss-candle.md`, `toss-symbols.md`, `toss-portfolio.md`, `toss-buying-power.md`,
//! `toss-order.md`, `toss-realtime.md`, `toss-traits.md` and `toss-raw.md`. A test named
//! `toss_client_N` refers to requirement `TOSS-CLIENT-N` of the spec, and the other specs
//! follow the same scheme.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

/// Compiles the code samples of the README, so that they cannot drift from the API.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct _Readme;

mod account;
mod buying_power;
mod candle;
mod client;
mod credentials;
mod http;
mod issue;
mod kst;
mod order;
mod order_book;
mod portfolio;
mod quote;
mod raw;
mod realtime;
mod support;
mod symbols;
#[cfg(test)]
mod test_log;
mod traits;
mod wire;

pub use account::{AccountEntry, AccountKind, AccountSeq, TossAccount};
pub use client::{Toss, TossBuilder};
pub use credentials::Credentials;
pub use hoga_core::{
    Account, AccountId, Amount, Balance, BoxFuture, Broker, BrokerError, BuyingPower, Candle,
    CandlePeriod, DynAccount, DynBroker, DynMarketData, DynRealtimeMarketData, DynRealtimeOrders,
    DynTrading, Error, ErrorKind, FileTokenStore, Level, ListedSymbol, Listing, LiveMode,
    LiveReadOnly, LiveTrading, Market, MarketData, MarketDataSupport, MemoryTokenStore,
    MinuteCandle, Mode, Order, OrderBook, OrderBuilder, OrderEvent, OrderKind, OrderRecord,
    OrderRef, OrderType, OrderUpdate, OrdersAllowed, Percent, Portfolio, Position, Price, Priority,
    Quantity, Quote, QuoteSource, RateLimit, RateLimiter, RealtimeMarketData, RealtimeOrders,
    Result, RetryPolicy, Routing, Secret, SecurityKind, Side, StoredToken, Symbol, SymbolState,
    TokenKey, TokenStore, Trade, Trading, TradingSupport, TradingWarning, Venue, WhenLimited, jiff,
    mode, rust_decimal,
};
pub use http::ApiGroup;
pub use quote::PriceLimits;
pub use raw::{RawMutation, RawQuery, RawResponse};
pub use realtime::{Gap, Realtime, RealtimeBuilder, Subscription, TossOrders, Update, WhenFull};

/// Types that represent the state of the builder.
///
/// They are the type parameters of [`TossBuilder`]. You never construct them; they are for
/// naming the type when a builder is passed between functions.
pub mod builder {
    pub use crate::client::{HasCredentials, HasTokenStore, NoCredentials, NoMode, NoTokenStore};
}
