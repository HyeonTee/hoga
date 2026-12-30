//! hoga: the Open APIs of Korean brokers behind one interface.
//!
//! This crate has no logic of its own (ADR-0016). It re-exports the common types and traits of
//! `hoga-core` at its root, and each broker crate as a module behind a feature of the same
//! name. No broker is on by default.
//!
//! | Feature | Module | Broker |
//! |---|---|---|
//! | `kis` | `hoga::kis` | Korea Investment & Securities (한국투자증권) |
//! | `kiwoom` | `hoga::kiwoom` | Kiwoom Securities (키움증권) |
//! | `toss` | `hoga::toss` | Toss Securities (토스증권) |
//!
//! Code written against the traits runs on any broker:
//!
//! ```
//! use hoga::{Broker, Order, Quantity, Symbol};
//!
//! async fn buy_one(broker: &impl Broker, symbol: Symbol) -> hoga::Result<()> {
//!     let quote = broker.quote(symbol).await?;
//!     let order = Order::buy(symbol, Quantity::from(1_u32)).limit(quote.price)?;
//!     let placed = broker.place(&order).await?;
//!     println!("placed {}", placed.number());
//!     Ok(())
//! }
//!
//! # async fn example() -> hoga::Result<()> {
//! // A key of Kiwoom Securities belongs to one account, so the client is the broker.
//! let kiwoom = hoga::kiwoom::Kiwoom::builder()
//!     .credentials_from_env()?
//!     .token_cache_dir(".hoga")?
//!     .build()
//!     .await?;
//! buy_one(&kiwoom, Symbol::kr("005930")?).await?;
//!
//! // A key of KIS reaches several accounts, so the broker is a client bound to one of them.
//! let kis = hoga::kis::Kis::builder()
//!     .credentials_from_env()?
//!     .token_cache_dir(".hoga")?
//!     .build()
//!     .await?;
//! let account = kis.account(hoga::AccountId::new("12345678-01")?)?;
//! buy_one(&account, Symbol::kr("005930")?).await?;
//!
//! // Toss Securities has no paper trading: its client is read-only until orders are allowed.
//! let toss = hoga::toss::Toss::builder()
//!     .live()
//!     .allow_live_orders()
//!     .credentials_from_env()?
//!     .token_cache_dir(".hoga")?
//!     .build()
//!     .await?;
//! let account = toss.account(hoga::toss::AccountSeq::new(1)?);
//! buy_one(&account, Symbol::kr("005930")?).await?;
//! # Ok(())
//! # }
//! ```
//!
//! To choose the broker at run time, hold it as a `Box<dyn DynBroker>`, which is a [`Broker`]
//! too.
//!
//! The types at the root are the ones the broker modules use: `hoga::Symbol` and
//! `hoga::kis::Symbol` are the same type. The `hoga-crate.md` spec under `docs/spec/` in the
//! repository defines what this crate offers; a test named `hoga_crate_N` points at
//! requirement `HOGA-CRATE-N`.

#![cfg_attr(docsrs, feature(doc_cfg))]

/// Compiles the code samples of the project's READMEs, so that they cannot drift from the API.
/// The tests are built with every broker on.
#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
#[doc = include_str!("../../../README.ko.md")]
struct _Readmes;

pub use hoga_core::realtime::{Gap, Subscription, Update, WhenFull};
pub use hoga_core::{
    Account, AccountId, Amount, Balance, BoxFuture, Broker, BrokerError, BuyingPower, Candle,
    CandlePeriod, DynAccount, DynBroker, DynMarketData, DynRealtimeMarketData, DynRealtimeOrders,
    DynTrading, Error, ErrorKind, FileTokenStore, Level, ListedSymbol, Listing, LiveMode,
    LiveReadOnly, LiveTrading, Market, MarketData, MarketDataSupport, MemoryTokenStore,
    MinuteCandle, Mode, Order, OrderBook, OrderBuilder, OrderEvent, OrderKind, OrderRecord,
    OrderRef, OrderType, OrderUpdate, OrdersAllowed, Paper, Percent, Portfolio, Position, Price,
    PriceChange, Priority, Quantity, Quote, QuoteSource, RateLimit, RateLimiter,
    RealtimeMarketData, RealtimeOrders, Result, RetryPolicy, Routing, Secret, SecurityKind, Side,
    StoredToken, Symbol, SymbolState, TokenKey, TokenStore, Trade, Trading, TradingSupport,
    TradingWarning, Venue, WhenLimited, jiff, mode, rust_decimal,
};
/// Korea Investment & Securities (KIS, 한국투자증권): the crate `hoga-kis`.
#[cfg(feature = "kis")]
#[cfg_attr(docsrs, doc(cfg(feature = "kis")))]
pub use hoga_kis as kis;
/// Kiwoom Securities (키움증권): the crate `hoga-kiwoom`.
#[cfg(feature = "kiwoom")]
#[cfg_attr(docsrs, doc(cfg(feature = "kiwoom")))]
pub use hoga_kiwoom as kiwoom;
/// Toss Securities (토스증권): the crate `hoga-toss`.
#[cfg(feature = "toss")]
#[cfg_attr(docsrs, doc(cfg(feature = "toss")))]
pub use hoga_toss as toss;
