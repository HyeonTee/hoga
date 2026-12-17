//! 모의투자와 실전의 구분.

use std::num::NonZeroU32;

use hoga_core::{Mode, RateLimit};

/// 한국투자증권이 따로 운영하는 두 환경. 키, 접속 주소, 토큰이 환경마다 다르다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Environment {
    /// 모의투자.
    Paper,
    /// 실전.
    Live,
}

impl Environment {
    /// 모드가 쓰는 환경 (KIS-CLIENT-5).
    pub(crate) const fn of<M: Mode>() -> Self {
        if M::LIVE { Self::Live } else { Self::Paper }
    }

    /// 토큰 이름과 파일 이름에 쓰는 표기.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Paper => "paper",
            Self::Live => "live",
        }
    }

    /// 앱 키를 읽는 환경 변수 이름 (KIS-AUTH-2).
    pub(crate) const fn app_key_var(self) -> &'static str {
        match self {
            Self::Paper => "HOGA_KIS_PAPER_APP_KEY",
            Self::Live => "HOGA_KIS_LIVE_APP_KEY",
        }
    }

    /// 시크릿을 읽는 환경 변수 이름 (KIS-AUTH-2).
    pub(crate) const fn app_secret_var(self) -> &'static str {
        match self {
            Self::Paper => "HOGA_KIS_PAPER_APP_SECRET",
            Self::Live => "HOGA_KIS_LIVE_APP_SECRET",
        }
    }

    /// 호출 간격의 기본값 (ADR-0009).
    ///
    /// 모의투자는 1초로, 실측한 값이다. 실전은 50ms로, 실측 전이라 공식 예제의 값을
    /// 쓴다. 근거는 `docs/brokers/kis.md`의 "호출 제한"에 있다.
    pub(crate) fn default_rate_limit(self) -> RateLimit {
        let per_second = match self {
            Self::Paper => NonZeroU32::MIN,
            Self::Live => NonZeroU32::MIN.saturating_add(19),
        };
        RateLimit::per_second(per_second)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn kis_client_5_each_mode_maps_to_its_environment() {
        use hoga_core::{LiveReadOnly, LiveTrading, Paper};

        assert_eq!(Environment::of::<Paper>(), Environment::Paper);
        assert_eq!(Environment::of::<LiveReadOnly>(), Environment::Live);
        assert_eq!(Environment::of::<LiveTrading>(), Environment::Live);
    }

    #[test]
    fn kis_http_57_default_intervals_follow_the_fact_sheet() {
        assert_eq!(
            Environment::Paper.default_rate_limit().interval(),
            Duration::from_secs(1)
        );
        assert_eq!(
            Environment::Live.default_rate_limit().interval(),
            Duration::from_millis(50)
        );
    }
}
