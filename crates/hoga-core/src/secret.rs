//! 비밀값을 감싸는 타입 (ADR-0011).

use std::fmt;

use zeroize::Zeroizing;

/// `Debug` 출력에 쓰는 고정 문구.
const REDACTED: &str = "[가려짐]";

/// 앱 키, 시크릿, 토큰처럼 드러나면 안 되는 문자열.
///
/// `Debug`는 값 대신 고정된 문구를 출력하고, `Display`와 `Serialize`는 구현하지 않는다.
/// 해제될 때 내용을 지운다.
#[derive(Clone)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    /// 값을 감싼다.
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// 값을 꺼낸다. 꺼낸 값을 로그나 오류 메시지에 넣지 않는다.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kis_auth_5_debug_never_shows_the_value() {
        let secret = Secret::new("super-secret-value");

        assert_eq!(format!("{secret:?}"), REDACTED);
        assert_eq!(format!("{secret:#?}"), REDACTED);
    }

    #[test]
    fn expose_returns_the_original_value() {
        assert_eq!(Secret::new("value").expose(), "value");
    }
}
