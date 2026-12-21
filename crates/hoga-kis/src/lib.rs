//! 한국투자증권 Open API 클라이언트.
//!
//! [`Kis`]가 클라이언트이고 [`Kis::builder`]로 만든다. 현재가 조회([`Kis::quote`]), 호가창
//! 조회([`Kis::order_book`]), 봉 조회([`Kis::candles`], [`Kis::minute_candles`]), 잔고와 보유
//! 종목 조회([`Kis::portfolio`]), 주문([`Kis::place`], [`Kis::amend`], [`Kis::cancel`]),
//! 당일 주문 조회([`Kis::orders`]), 결과를 모르는 주문의 대조([`Kis::find_orders`])가 있다.
//!
//! 오류, 비밀값, 토큰 저장소 같은 기반 타입은 `hoga-core`에 있고 이 크레이트가 다시
//! 내보낸다. 이 크레이트만 의존성에 적으면 된다.
//!
//! 동작의 기준은 저장소의 `docs/spec/`에 있는 `kis-client.md`, `kis-quote.md`,
//! `kis-order-book.md`, `kis-candle.md`, `kis-portfolio.md`, `kis-order.md`, `kis-auth.md`,
//! `kis-http.md`다. 테스트 이름의 `kis_quote_N`은 명세의 요구 사항
//! `KIS-QUOTE-N`을 가리키며 다른 명세도 같은 방식이다.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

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
#[cfg(test)]
mod test_log;
mod tokens;
mod wire;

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

/// 빌더의 상태를 나타내는 타입.
///
/// [`KisBuilder`]의 타입 매개변수로 쓰인다. 직접 만들 일은 없고, 빌더를 함수 사이에
/// 넘길 때 타입을 적는 데 쓴다.
pub mod builder {
    pub use crate::client::{HasCredentials, HasTokenStore, NoCredentials, NoTokenStore};
}
