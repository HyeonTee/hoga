//! The distinction between paper trading and live.

use std::num::NonZeroU32;

use hoga_core::RateLimit;
use hoga_core::mode::Environment;

/// The two environments that Korea Investment & Securities (KIS) runs separately. Keys,
/// endpoints and tokens differ per environment.
///
/// The public types are the environment types of `hoga_core::mode`; this value is only used to
/// pick the KIS facts that belong to an environment (address, variable names, call interval).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Site {
    /// Paper trading.
    Paper,
    /// Live.
    Live,
}

impl Site {
    /// The value for an environment type (KIS-CLIENT-5).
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

    /// The environment variable the app key is read from (KIS-AUTH-2).
    pub(crate) const fn app_key_var(self) -> &'static str {
        match self {
            Self::Paper => "HOGA_KIS_PAPER_APP_KEY",
            Self::Live => "HOGA_KIS_LIVE_APP_KEY",
        }
    }

    /// The environment variable the app secret is read from (KIS-AUTH-2).
    pub(crate) const fn app_secret_var(self) -> &'static str {
        match self {
            Self::Paper => "HOGA_KIS_PAPER_APP_SECRET",
            Self::Live => "HOGA_KIS_LIVE_APP_SECRET",
        }
    }

    /// The address of the realtime connection (KIS-RT-3). KIS offers it only unencrypted.
    pub(crate) const fn realtime_url(self) -> &'static str {
        match self {
            Self::Paper => "ws://ops.koreainvestment.com:31000",
            Self::Live => "ws://ops.koreainvestment.com:21000",
        }
    }

    /// The `tr_id` of realtime order updates (KIS-RT-60).
    pub(crate) const fn order_updates_tr_id(self) -> &'static str {
        match self {
            Self::Paper => "H0STCNI9",
            Self::Live => "H0STCNI0",
        }
    }

    /// The other environment.
    pub(crate) const fn other(self) -> Self {
        match self {
            Self::Paper => Self::Live,
            Self::Live => Self::Paper,
        }
    }

    /// The default call interval (ADR-0009).
    ///
    /// Paper trading uses 1 second, a measured value. Live uses 50 ms, the value from the
    /// official example, because it has not been measured yet. The evidence is under
    /// "Rate limits" in `docs/brokers/kis.md`.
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
