//! Client for the Kiwoom Securities REST and realtime APIs.
//!
//! [`Kiwoom`] is the client; create one with [`Kiwoom::builder`]. An app key of Kiwoom
//! Securities belongs to one account, so the account methods take no account argument;
//! [`Kiwoom::account`] reports which account the key belongs to. This version offers the quote
//! ([`Kiwoom::quote`]), the order book ([`Kiwoom::order_book`]), candles
//! ([`Kiwoom::candles`], [`Kiwoom::minute_candles`]), buying power
//! ([`Kiwoom::buying_power`]), the balance and positions ([`Kiwoom::portfolio`]), the list
//! of listed symbols ([`Kiwoom::symbols`]), and orders: placing, amending and cancelling
//! ([`Kiwoom::place`], [`Kiwoom::amend`], [`Kiwoom::cancel`]) and today's orders
//! ([`Kiwoom::orders`], [`Kiwoom::find_orders`]). Realtime trades, order books and order updates come over
//! one WebSocket connection ([`Kiwoom::realtime`]).
//!
//! Foundation types such as errors, secrets and token stores live in `hoga-core` and are
//! re-exported here. Depending on this crate alone is enough.
//!
//! The behaviour is defined by the specs in the repository's `docs/spec/`: `kiwoom-client.md`,
//! `kiwoom-auth.md`, `kiwoom-http.md`, `kiwoom-account.md`, `kiwoom-quote.md`,
//! `kiwoom-order-book.md`, `kiwoom-candle.md`, `kiwoom-buying-power.md`,
//! `kiwoom-portfolio.md`, `kiwoom-symbols.md`, `kiwoom-order.md` and `kiwoom-realtime.md`. A
//! test named `kiwoom_quote_N` refers to requirement `KIWOOM-QUOTE-N` of the spec, and the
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
mod buying_power;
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
mod symbols;
#[cfg(test)]
mod test_log;
mod tokens;
mod wire;

pub use buying_power::BuyingPower;
pub use candle::{Candle, CandlePeriod, MinuteCandle};
pub use client::{Kiwoom, KiwoomBuilder};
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
pub use symbols::{ListedSymbol, Listing, SecurityKind, TradingWarning};

/// Types that represent the state of the builder.
///
/// They are the type parameters of [`KiwoomBuilder`]. You never construct them; they are for
/// naming the type when a builder is passed between functions.
pub mod builder {
    pub use crate::client::{HasCredentials, HasTokenStore, NoCredentials, NoTokenStore};
}
