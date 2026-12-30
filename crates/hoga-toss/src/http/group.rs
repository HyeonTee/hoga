//! The groups Toss Securities limits calls in, and a rate limiter for each (TOSS-HTTP-57, 64).

use std::time::Duration;

use hoga_core::{BoxFuture, Error, ErrorKind, RateLimit, RateLimiter, Result};
use hoga_transport::limit::{Limiter, RequestClass};

/// The group an API is limited in (TOSS-HTTP-64). Toss Securities counts calls per client and
/// group, so a burst in one group does not hold up another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Group {
    /// Token issuance.
    Auth,
    /// The list of accounts.
    Account,
    /// Holdings.
    Asset,
    /// Symbol information.
    Stock,
    /// The list of every symbol.
    StockAll,
    /// Prices, order books, trades and price limits.
    MarketData,
    /// Candles.
    MarketDataChart,
    /// Placing, amending and cancelling orders.
    Order,
    /// Orders already placed.
    OrderHistory,
    /// Buying power and sellable quantity.
    OrderInfo,
}

impl Group {
    /// Every group.
    pub(crate) const ALL: [Self; 10] = [
        Self::Auth,
        Self::Account,
        Self::Asset,
        Self::Stock,
        Self::StockAll,
        Self::MarketData,
        Self::MarketDataChart,
        Self::Order,
        Self::OrderHistory,
        Self::OrderInfo,
    ];

    /// The broker's name of the group. Logs show it, and the limiters are found by it.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Auth => "AUTH",
            Self::Account => "ACCOUNT",
            Self::Asset => "ASSET",
            Self::Stock => "STOCK",
            Self::StockAll => "STOCK_ALL",
            Self::MarketData => "MARKET_DATA",
            Self::MarketDataChart => "MARKET_DATA_CHART",
            Self::Order => "ORDER",
            Self::OrderHistory => "ORDER_HISTORY",
            Self::OrderInfo => "ORDER_INFO",
        }
    }

    /// The documented number of calls a second. `ORDER_INFO` is allowed 6, but 3 in the first
    /// ten minutes of the session; the lower number is used all day (TOSS-HTTP-57).
    const fn per_second(self) -> u32 {
        match self {
            Self::Account | Self::StockAll => 1,
            Self::OrderInfo => 3,
            Self::Auth | Self::Asset | Self::Stock | Self::OrderHistory => 5,
            Self::Order => 10,
            Self::MarketData => 15,
            Self::MarketDataChart => 20,
        }
    }

    /// The default interval between calls: one second divided by the limit, rounded up to
    /// the millisecond (TOSS-HTTP-57).
    pub(crate) fn default_interval(self) -> Duration {
        Duration::from_millis(u64::from(1000_u32.div_ceil(self.per_second())))
    }

    /// The default limit of the group.
    pub(crate) fn default_limit(self) -> Result<RateLimit> {
        RateLimit::every(self.default_interval())
    }
}

/// One rate limiter for each group (TOSS-HTTP-64).
pub(crate) struct GroupLimiters {
    /// In the order of [`Group::ALL`].
    by_group: Vec<(&'static str, RateLimiter)>,
}

impl GroupLimiters {
    /// Makes the limiter of every group.
    pub(crate) fn new(make: impl Fn(Group) -> Result<RateLimiter>) -> Result<Self> {
        let by_group = Group::ALL
            .iter()
            .map(|group| Ok((group.name(), make(*group)?)))
            .collect::<Result<_>>()?;
        Ok(Self { by_group })
    }
}

impl Limiter for GroupLimiters {
    /// Waits for a turn in the group named `group`. The transport passes the name it was
    /// given with the request, which is always [`Group::name`].
    fn acquire(&self, class: RequestClass, group: &'static str) -> BoxFuture<'_, Result<()>> {
        let limiter = self
            .by_group
            .iter()
            .find(|(name, _)| *name == group)
            .map(|(_, limiter)| limiter);
        Box::pin(async move {
            let Some(limiter) = limiter else {
                return Err(Error::new(
                    ErrorKind::Configuration,
                    "the request names a rate limit group that does not exist",
                ));
            };
            limiter.acquire(class.priority()).await?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toss_http_57_the_default_interval_is_a_second_divided_by_the_limit() {
        let expected = [
            (Group::Auth, 200),
            (Group::Account, 1000),
            (Group::Asset, 200),
            (Group::Stock, 200),
            (Group::StockAll, 1000),
            (Group::MarketData, 67),
            (Group::MarketDataChart, 50),
            (Group::Order, 100),
            (Group::OrderHistory, 200),
            (Group::OrderInfo, 334),
        ];
        assert_eq!(expected.len(), Group::ALL.len());
        for (group, millis) in expected {
            assert_eq!(
                group.default_interval(),
                Duration::from_millis(millis),
                "{}",
                group.name()
            );
            assert_eq!(
                group.default_limit().unwrap().interval(),
                Duration::from_millis(millis)
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn toss_http_64_each_group_waits_on_its_own_limiter() {
        let limiters =
            GroupLimiters::new(|group| Ok(RateLimiter::isolated(group.default_limit()?))).unwrap();
        let started = tokio::time::Instant::now();

        // The first call of each group goes at once: one group does not hold up another.
        for group in Group::ALL {
            limiters
                .acquire(RequestClass::Query, group.name())
                .await
                .unwrap();
        }
        assert_eq!(started.elapsed(), Duration::ZERO);

        // The second call of a group waits for that group's interval.
        limiters
            .acquire(RequestClass::Query, Group::MarketData.name())
            .await
            .unwrap();
        assert_eq!(started.elapsed(), Duration::from_millis(67));
        limiters
            .acquire(RequestClass::Query, Group::Account.name())
            .await
            .unwrap();
        assert_eq!(started.elapsed(), Duration::from_secs(1));
    }

    #[tokio::test]
    async fn toss_http_64_a_name_that_is_no_group_sends_nothing() {
        let limiters = GroupLimiters::new(|_| Ok(RateLimiter::unlimited())).unwrap();

        let error = limiters
            .acquire(RequestClass::Query, "NO_SUCH_GROUP")
            .await
            .unwrap_err();

        assert_eq!(error.kind(), ErrorKind::Configuration);
    }
}
