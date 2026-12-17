//! 한국투자증권 Open API 클라이언트.
//!
//! 아직 클라이언트를 이루는 조각만 구현되어 있다. 인증 정보, 토큰의 발급과 갱신, 요청을
//! 보내는 HTTP 계층이 여기에 해당하며, 이들을 묶은 클라이언트는 없다.
//!
//! 오류, 비밀값, 토큰 저장소 같은 기반 타입은 `hoga-core`에 있고 이 크레이트가 다시
//! 내보낸다. 이 크레이트만 의존성에 적으면 된다.
//!
//! 동작의 기준은 저장소의 `docs/spec/kis-auth.md`와 `docs/spec/kis-http.md`다. 테스트
//! 이름의 `kis_auth_N`과 `kis_http_N`은 각 명세의 요구 사항 `KIS-AUTH-N`과
//! `KIS-HTTP-N`을 가리킨다.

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
mod http;
mod issue;
#[cfg(test)]
mod test_log;
mod tokens;

pub use credentials::Credentials;
pub use hoga_core::{
    BoxFuture, BrokerError, Error, ErrorKind, FileTokenStore, MemoryTokenStore, Priority,
    RateLimit, RateLimiter, Result, Secret, SharedKey, SharedRegistry, StoredToken, TokenKey,
    TokenStore, WhenLimited,
};
pub use http::RetryPolicy;
