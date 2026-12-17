//! hoga의 기반 타입.
//!
//! 증권사와 무관하게 모양이 정해진 타입을 둔다(ADR-0002). 지금은 오류, 비밀값, 토큰
//! 저장소가 있다. 증권사 크레이트가 이 크레이트의 공개 타입을 다시 내보내므로, 증권사
//! 크레이트를 쓰는 프로그램은 이 크레이트에 직접 의존하지 않아도 된다(ADR-0016).
//!
//! 토큰 저장소의 동작 기준은 저장소의 `docs/spec/kis-auth.md`다. 테스트 이름의
//! `kis_auth_N`은 그 명세의 요구 사항 `KIS-AUTH-N`을 가리킨다.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod error;
mod secret;
mod token;

pub use error::{BrokerError, Error, ErrorKind, Result};
pub use secret::Secret;
pub use token::{BoxFuture, FileTokenStore, MemoryTokenStore, StoredToken, TokenKey, TokenStore};
