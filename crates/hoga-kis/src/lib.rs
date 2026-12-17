//! 한국투자증권 Open API 클라이언트.
//!
//! [`Kis`]가 클라이언트이고 [`Kis::builder`]로 만든다. 지금은 현재가 조회([`Kis::quote`])까지
//! 구현되어 있으며, 계좌와 주문 기능은 아직 없다.
//!
//! 오류, 비밀값, 토큰 저장소 같은 기반 타입은 `hoga-core`에 있고 이 크레이트가 다시
//! 내보낸다. 이 크레이트만 의존성에 적으면 된다.
//!
//! 동작의 기준은 저장소의 `docs/spec/`에 있는 `kis-client.md`, `kis-quote.md`,
//! `kis-auth.md`, `kis-http.md`다. 테스트 이름의 `kis_quote_N`은 명세의 요구 사항
//! `KIS-QUOTE-N`을 가리키며 다른 명세도 같은 방식이다.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "주문 기능이 붙기 전이라 변경 요청을 보내는 쪽을 쓰는 곳이 테스트뿐이다"
    )
)]
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod auth;
mod client;
mod credentials;
mod environment;
mod http;
mod issue;
mod quote;
#[cfg(test)]
mod test_log;
mod tokens;

pub use client::{HasCredentials, HasTokenStore, Kis, KisBuilder, NoCredentials, NoTokenStore};
pub use credentials::Credentials;
pub use hoga_core::{
    Amount, BoxFuture, BrokerError, Error, ErrorKind, FileTokenStore, LiveReadOnly, LiveTrading,
    Market, MemoryTokenStore, Mode, OrdersAllowed, Paper, Percent, Price, PriceChange, Priority,
    Quantity, QuoteSource, RateLimit, RateLimiter, Result, Secret, SharedKey, SharedRegistry,
    StoredToken, Symbol, TokenKey, TokenStore, Venue, WhenLimited,
};
pub use http::RetryPolicy;
pub use quote::Quote;
