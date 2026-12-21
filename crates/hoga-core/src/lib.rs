//! hoga의 기반 타입.
//!
//! 증권사와 무관하게 모양이 정해진 타입을 둔다(ADR-0002). 오류, 비밀값, 모드, 종목과
//! 금액, 토큰 저장소, 호출 제한기, 재시도 정책이 있다. 증권사 크레이트가 이 크레이트의
//! 공개 타입을 다시 내보내므로, 증권사 크레이트를 쓰는 프로그램은 이 크레이트에 직접
//! 의존하지 않아도 된다(ADR-0016).
//!
//! 증권사 크레이트를 구현할 때만 쓰는 것은 [`broker`] 모듈에 있다.
//!
//! 동작의 기준은 저장소의 `docs/spec/`에 있는 `core-*.md` 명세다. 테스트 이름의
//! `core_token_N`은 `core-token-store.md`의 요구 사항 `CORE-TOKEN-N`을 가리키며, 다른
//! 명세도 같은 방식이다.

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
pub mod mode;
mod rate;
mod retry;
mod secret;
mod shared;
mod symbol;
#[cfg(test)]
mod test_log;
mod token;

pub use account::AccountId;
pub use decimal::{Amount, Percent, Price, PriceChange, Quantity};
pub use error::{BrokerError, Error, ErrorKind, Result};
/// `jiff`. [`StoredToken`]의 만료 시각에 쓴다 (ADR-0015).
pub use jiff;
pub use mode::{LiveReadOnly, LiveTrading, Mode, OrdersAllowed, Paper};
pub use rate::{Priority, RateLimit, RateLimiter, WhenLimited};
pub use retry::RetryPolicy;
/// `rust_decimal`. [`Price`] 등과 십진수를 주고받을 때 쓴다 (ADR-0005).
pub use rust_decimal;
pub use secret::Secret;
pub use symbol::{Market, QuoteSource, Routing, Symbol, Venue};
pub use token::{BoxFuture, FileTokenStore, MemoryTokenStore, StoredToken, TokenKey, TokenStore};
