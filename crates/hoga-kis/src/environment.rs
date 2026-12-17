//! 모의투자와 실전의 구분.

use std::num::NonZeroU32;

use hoga_core::RateLimit;
use hoga_core::mode::Environment;

/// 한국투자증권이 따로 운영하는 두 환경. 키, 접속 주소, 토큰이 환경마다 다르다.
///
/// 공개 타입으로는 `hoga_core::mode`의 환경 타입을 쓰고, 이 값은 그 환경에 딸린
/// 한국투자증권의 사실(주소, 변수 이름, 호출 간격)을 고르는 데만 쓴다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Site {
    /// 모의투자.
    Paper,
    /// 실전.
    Live,
}

impl Site {
    /// 환경 타입에 해당하는 값 (KIS-CLIENT-5).
    pub(crate) const fn of<E: Environment>() -> Self {
        if E::LIVE { Self::Live } else { Self::Paper }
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

    /// 다른 환경.
    pub(crate) const fn other(self) -> Self {
        match self {
            Self::Paper => Self::Live,
            Self::Live => Self::Paper,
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

    use hoga_core::Mode;

    use super::*;

    fn site_of<M: Mode>() -> Site {
        Site::of::<M::Environment>()
    }

    #[test]
    fn kis_client_5_each_mode_maps_to_its_environment() {
        use hoga_core::{LiveReadOnly, LiveTrading, Paper};

        assert_eq!(site_of::<Paper>(), Site::Paper);
        assert_eq!(site_of::<LiveReadOnly>(), Site::Live);
        assert_eq!(site_of::<LiveTrading>(), Site::Live);
        assert_eq!(Site::Paper.other(), Site::Live);
        assert_eq!(Site::Live.other(), Site::Paper);
    }

    #[test]
    fn kis_http_57_default_intervals_follow_the_fact_sheet() {
        assert_eq!(
            Site::Paper.default_rate_limit().interval(),
            Duration::from_secs(1)
        );
        assert_eq!(
            Site::Live.default_rate_limit().interval(),
            Duration::from_millis(50)
        );
    }
}
