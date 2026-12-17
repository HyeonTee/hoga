//! 모의투자와 실전의 구분.

/// 한국투자증권이 따로 운영하는 두 환경. 키, 접속 주소, 토큰이 환경마다 다르다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Environment {
    /// 모의투자.
    Paper,
    /// 실전.
    Live,
}

impl Environment {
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
}
