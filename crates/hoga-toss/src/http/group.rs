//! The groups Toss Securities limits calls in, and a rate limiter for each (TOSS-HTTP-57, 64).

use std::time::Duration;

use hoga_core::{BoxFuture, Error, ErrorKind, RateLimit, RateLimiter, Result};
use hoga_transport::limit::{Limiter, RequestClass};

/// The group Toss Securities limits an API in, for raw calls
/// ([`RawQuery`](crate::RawQuery), [`RawMutation`](crate::RawMutation)).
///
/// The documentation of each API names its group ("Rate Limits Group"). Calls are counted per
/// client and group, so a burst in one group does not hold up another. A raw call waits its
/// turn together with hoga's own calls of the same group.
///
/// ```
/// use hoga_toss::{ApiGroup, RawQuery};
///
/// // The documentation says: Rate Limits Group: `MARKET_INFO`.
/// let calendar = RawQuery::get("/api/v1/market-calendar/KR", ApiGroup::MarketInfo);
/// # let _ = calendar;
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ApiGroup {
    /// The list of accounts.
    Account,
    /// Holdings.
    Asset,
    /// The transactions of an account.
    Transaction,
    /// Symbol information and warnings.
    Stock,
    /// The list of every symbol of a market.
    StockAll,
    /// Who trades a symbol: investors, programs, short selling, credit and lending.
    StockTradingTrend,
    /// Exchange rates and market calendars.
    MarketInfo,
    /// Prices, order books, trades and price limits.
    MarketData,
    /// Candles.
    MarketDataChart,
    /// Rankings of symbols.
    Ranking,
    /// Market indicators: their prices and who trades.
    MarketIndicator,
    /// Candles of market indicators.
    MarketIndicatorChart,
    /// Sectors, and the stocks and ETFs in them.
    Sector,
    /// Rankings of sectors.
    SectorRanking,
    /// Placing, amending and cancelling orders.
    Order,
    /// Orders already placed.
    OrderHistory,
    /// Buying power, sellable quantity and commissions.
    OrderInfo,
    /// Creating, amending and cancelling conditional orders.
    ConditionalOrder,
    /// Conditional orders already created.
    ConditionalOrderHistory,
    /// Creating and deleting strategies.
    Strategy,
    /// Strategies already created, and their runs.
    StrategyHistory,
    /// A group added after this version of hoga: one call a second, the lowest limit Toss
    /// Securities documents (TOSS-RAW-10).
    Other,
}

impl ApiGroup {
    /// Every group.
    const ALL: [Self; 22] = [
        Self::Account,
        Self::Asset,
        Self::Transaction,
        Self::Stock,
        Self::StockAll,
        Self::StockTradingTrend,
        Self::MarketInfo,
        Self::MarketData,
        Self::MarketDataChart,
        Self::Ranking,
        Self::MarketIndicator,
        Self::MarketIndicatorChart,
        Self::Sector,
        Self::SectorRanking,
        Self::Order,
        Self::OrderHistory,
        Self::OrderInfo,
        Self::ConditionalOrder,
        Self::ConditionalOrderHistory,
        Self::Strategy,
        Self::StrategyHistory,
        Self::Other,
    ];

    /// The broker's name of the group. Logs show it, and the limiters are found by it.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Account => "ACCOUNT",
            Self::Asset => "ASSET",
            Self::Transaction => "TRANSACTION",
            Self::Stock => "STOCK",
            Self::StockAll => "STOCK_ALL",
            Self::StockTradingTrend => "STOCK_TRADING_TREND",
            Self::MarketInfo => "MARKET_INFO",
            Self::MarketData => "MARKET_DATA",
            Self::MarketDataChart => "MARKET_DATA_CHART",
            Self::Ranking => "RANKING",
            Self::MarketIndicator => "MARKET_INDICATOR",
            Self::MarketIndicatorChart => "MARKET_INDICATOR_CHART",
            Self::Sector => "SECTOR",
            Self::SectorRanking => "SECTOR_RANKING",
            Self::Order => "ORDER",
            Self::OrderHistory => "ORDER_HISTORY",
            Self::OrderInfo => "ORDER_INFO",
            Self::ConditionalOrder => "CONDITIONAL_ORDER",
            Self::ConditionalOrderHistory => "CONDITIONAL_ORDER_HISTORY",
            Self::Strategy => "STRATEGY",
            Self::StrategyHistory => "STRATEGY_HISTORY",
            Self::Other => "OTHER",
        }
    }

    /// The documented number of calls a second. `ORDER_INFO` is allowed 6, but 3 in the first
    /// ten minutes of the session; the lower number is used all day (TOSS-HTTP-57,
    /// TOSS-RAW-9).
    const fn per_second(self) -> u32 {
        match self {
            Self::Account | Self::StockAll | Self::Other => 1,
            Self::MarketInfo | Self::OrderInfo => 3,
            Self::Asset
            | Self::Transaction
            | Self::Stock
            | Self::Ranking
            | Self::MarketIndicatorChart
            | Self::Sector
            | Self::SectorRanking
            | Self::OrderHistory
            | Self::ConditionalOrder
            | Self::Strategy => 5,
            Self::StockTradingTrend
            | Self::MarketIndicator
            | Self::Order
            | Self::ConditionalOrderHistory
            | Self::StrategyHistory => 10,
            Self::MarketData => 15,
            Self::MarketDataChart => 20,
        }
    }
}

/// What one rate limiter is for: a group of APIs, or token issuance.
///
/// A request holds an [`ApiGroup`], so an API call cannot be put in the group of token
/// issuance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Group {
    /// Token issuance.
    Auth,
    /// Everything else.
    Api(ApiGroup),
}

impl Group {
    /// Every group.
    pub(crate) fn all() -> impl Iterator<Item = Self> {
        std::iter::once(Self::Auth).chain(ApiGroup::ALL.into_iter().map(Self::Api))
    }

    /// The broker's name of the group.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Auth => "AUTH",
            Self::Api(group) => group.name(),
        }
    }

    /// The documented number of calls a second.
    const fn per_second(self) -> u32 {
        match self {
            Self::Auth => 5,
            Self::Api(group) => group.per_second(),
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
    /// In the order of [`Group::all`].
    by_group: Vec<(&'static str, RateLimiter)>,
}

impl GroupLimiters {
    /// Makes the limiter of every group.
    pub(crate) fn new(make: impl Fn(Group) -> Result<RateLimiter>) -> Result<Self> {
        let by_group = Group::all()
            .map(|group| Ok((group.name(), make(group)?)))
            .collect::<Result<_>>()?;
        Ok(Self { by_group })
    }
}

impl Limiter for GroupLimiters {
    /// Waits for a turn in the group named `group`. The transport passes the name it was
    /// given with the request, which is always [`ApiGroup::name`].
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
        check([
            (Group::Auth, 200),
            (Group::Api(ApiGroup::Account), 1000),
            (Group::Api(ApiGroup::Asset), 200),
            (Group::Api(ApiGroup::Stock), 200),
            (Group::Api(ApiGroup::StockAll), 1000),
            (Group::Api(ApiGroup::MarketData), 67),
            (Group::Api(ApiGroup::MarketDataChart), 50),
            (Group::Api(ApiGroup::Order), 100),
            (Group::Api(ApiGroup::OrderHistory), 200),
            (Group::Api(ApiGroup::OrderInfo), 334),
        ]);
    }

    #[test]
    fn toss_raw_9_the_groups_only_raw_calls_use_follow_the_same_rule() {
        check([
            (Group::Api(ApiGroup::StockTradingTrend), 100),
            (Group::Api(ApiGroup::MarketIndicator), 100),
            (Group::Api(ApiGroup::ConditionalOrderHistory), 100),
            (Group::Api(ApiGroup::StrategyHistory), 100),
            (Group::Api(ApiGroup::Transaction), 200),
            (Group::Api(ApiGroup::Ranking), 200),
            (Group::Api(ApiGroup::MarketIndicatorChart), 200),
            (Group::Api(ApiGroup::Sector), 200),
            (Group::Api(ApiGroup::SectorRanking), 200),
            (Group::Api(ApiGroup::ConditionalOrder), 200),
            (Group::Api(ApiGroup::Strategy), 200),
            (Group::Api(ApiGroup::MarketInfo), 334),
        ]);
    }

    #[test]
    fn toss_raw_10_an_unknown_group_is_allowed_one_call_a_second() {
        check([(Group::Api(ApiGroup::Other), 1000)]);
    }

    #[test]
    fn toss_http_64_every_group_has_a_limiter_under_a_name_of_its_own() {
        let names: std::collections::HashSet<_> = Group::all().map(Group::name).collect();
        assert_eq!(names.len(), Group::all().count());
        // `ALL` is written by hand; the last variant's place in the enum says how many
        // there are.
        assert_eq!(ApiGroup::Other as usize + 1, ApiGroup::ALL.len());
    }

    /// Checks the default interval of each group, in milliseconds.
    fn check(expected: impl IntoIterator<Item = (Group, u64)>) {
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
        for group in Group::all() {
            limiters
                .acquire(RequestClass::Query, group.name())
                .await
                .unwrap();
        }
        assert_eq!(started.elapsed(), Duration::ZERO);

        // The second call of a group waits for that group's interval.
        limiters
            .acquire(RequestClass::Query, ApiGroup::MarketData.name())
            .await
            .unwrap();
        assert_eq!(started.elapsed(), Duration::from_millis(67));
        limiters
            .acquire(RequestClass::Query, ApiGroup::Account.name())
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
