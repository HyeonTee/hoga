//! hoga의 기반 타입.
//!
//! 증권사와 무관하게 모양이 정해진 타입을 둔다(ADR-0002). 지금은 오류, 비밀값, 토큰
//! 저장소, 호출 제한기가 있다. 증권사 크레이트가 이 크레이트의 공개 타입을 다시
//! 내보내므로, 증권사 크레이트를 쓰는 프로그램은 이 크레이트에 직접 의존하지 않아도
//! 된다(ADR-0016).
//!
//! 토큰 저장소의 동작 기준은 저장소의 `docs/spec/kis-auth.md`이고, 호출 제한기의 기준은
//! `docs/spec/core-rate-limiter.md`다. 테스트 이름의 `kis_auth_N`과 `core_rate_N`은 각
//! 명세의 요구 사항 `KIS-AUTH-N`과 `CORE-RATE-N`을 가리킨다.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod decimal;
mod error;
mod mode;
mod rate;
mod secret;
mod shared;
mod symbol;
#[cfg(test)]
mod test_log;
mod token;

pub use decimal::{Amount, Percent, Price, PriceChange, Quantity};
pub use error::{BrokerError, Error, ErrorKind, Result};
pub use mode::{LiveReadOnly, LiveTrading, Mode, OrdersAllowed, Paper};
pub use rate::{Priority, RateLimit, RateLimiter, WhenLimited};
pub use secret::Secret;
pub use shared::{SharedKey, SharedRegistry};
pub use symbol::{Market, QuoteSource, Symbol, Venue};
pub use token::{BoxFuture, FileTokenStore, MemoryTokenStore, StoredToken, TokenKey, TokenStore};
