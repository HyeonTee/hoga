//! 한국투자증권 Open API 클라이언트.
//!
//! 아직 인증을 이루는 조각만 구현되어 있다. 인증 정보, 토큰 저장소, 토큰 발급 응답의
//! 해석이 여기에 해당하며, 요청을 보내는 클라이언트는 없다.
//!
//! 동작의 기준은 저장소의 `docs/spec/kis-auth.md`다. 테스트 이름의 `kis_auth_N`은 그
//! 명세의 요구 사항 `KIS-AUTH-N`을 가리킨다.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "요청을 보내는 클라이언트가 붙기 전이라 내부 조각을 쓰는 곳이 테스트뿐이다"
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
mod credentials;
mod environment;
mod error;
mod secret;
mod token;

pub use credentials::Credentials;
pub use error::{BrokerError, Error, ErrorKind, Result};
pub use token::{BoxFuture, FileTokenStore, MemoryTokenStore, StoredToken, TokenKey, TokenStore};
