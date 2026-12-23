//! The distinction between paper trading and live.

use std::num::NonZeroU32;

use hoga_core::RateLimit;
use hoga_core::mode::Environment;

/// The two environments that Kiwoom Securities runs separately. Keys,
/// endpoints and tokens differ per environment.
///
/// The public types are the environment types of `hoga_core::mode`; this value is only used to
/// pick the Kiwoom facts that belong to an environment (address, variable names, call interval).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Site {
    /// Paper trading.
    Paper,
    /// Live.
    Live,
}

impl Site {
    /// The value for an environment type (KIWOOM-CLIENT-5).
    pub(crate) const fn of<E: Environment>() -> Self {
        if E::LIVE { Self::Live } else { Self::Paper }
    }

    /// The spelling used in token names and file names.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Paper => "paper",
            Self::Live => "live",
        }
    }

    /// The environment variable the app key is read from (KIWOOM-AUTH-2).
    pub(crate) const fn app_key_var(self) -> &'static str {
        match self {
            Self::Paper => "HOGA_KIWOOM_PAPER_APP_KEY",
            Self::Live => "HOGA_KIWOOM_LIVE_APP_KEY",
        }
    }

    /// The environment variable the app secret is read from (KIWOOM-AUTH-2).
    pub(crate) const fn app_secret_var(self) -> &'static str {
        match self {
            Self::Paper => "HOGA_KIWOOM_PAPER_APP_SECRET",
            Self::Live => "HOGA_KIWOOM_LIVE_APP_SECRET",
        }
    }

    /// The official address of the realtime connection (KIWOOM-RT-3).
    pub(crate) const fn realtime_url(self) -> &'static str {
        match self {
            Self::Paper => "wss://mockapi.kiwoom.com:10000/api/dostk/websocket",
            Self::Live => "wss://api.kiwoom.com:10000/api/dostk/websocket",
        }
    }

    /// The host of the official realtime address.
    pub(crate) const fn realtime_host(self) -> &'static str {
        match self {
            Self::Paper => "mockapi.kiwoom.com",
            Self::Live => "api.kiwoom.com",
        }
    }

    /// The other environment.
    pub(crate) const fn other(self) -> Self {
        match self {
            Self::Paper => Self::Live,
            Self::Live => Self::Paper,
        }
    }

    /// The default call interval of one API (ADR-0009, KIWOOM-HTTP-57).
    ///
    /// One second, the spacing at which the paper server accepted every call. Live uses the
    /// same value because its limits have not been measured yet. The evidence is under "Rate
    /// limits" in `docs/brokers/kiwoom.md`.
    pub(crate) fn default_rate_limit(self) -> RateLimit {
        match self {
            Self::Paper | Self::Live => RateLimit::per_second(NonZeroU32::MIN),
        }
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
    fn kiwoom_client_5_each_mode_maps_to_its_environment() {
        use hoga_core::{LiveReadOnly, LiveTrading, Paper};

        assert_eq!(site_of::<Paper>(), Site::Paper);
        assert_eq!(site_of::<LiveReadOnly>(), Site::Live);
        assert_eq!(site_of::<LiveTrading>(), Site::Live);
        assert_eq!(Site::Paper.other(), Site::Live);
        assert_eq!(Site::Live.other(), Site::Paper);
    }

    #[test]
    fn kiwoom_http_57_default_intervals_follow_the_fact_sheet() {
        assert_eq!(
            Site::Paper.default_rate_limit().interval(),
            Duration::from_secs(1)
        );
        assert_eq!(
            Site::Live.default_rate_limit().interval(),
            Duration::from_secs(1)
        );
    }
}
