//! Raw calls: APIs of Toss Securities that hoga has no method for (`docs/spec/toss-raw.md`).

use std::fmt;

use hoga_core::broker::ErrorExt;
use hoga_core::jiff::Timestamp;
use hoga_core::{Error, ErrorKind, LiveMode, OrdersAllowed, Result};
use serde::{Deserialize, Serialize};

use crate::account::TossAccount;
use crate::client::Toss;
use crate::http::{ApiGroup, Path, Payload, Raw, Request};

#[cfg(test)]
mod tests;

/// Where every API of Toss Securities except the token endpoint is. A token issued through a
/// raw call would invalidate the one the client uses, so nothing else is called
/// (TOSS-RAW-5).
const API_ROOT: &str = "/api/";

/// The path of a raw call and the values for the places in it.
struct RawPath {
    template: &'static str,
    values: Vec<(&'static str, String)>,
}

impl RawPath {
    const fn new(template: &'static str) -> Self {
        Self {
            template,
            values: Vec::new(),
        }
    }

    /// Checks the path and puts the values in it (TOSS-RAW-4, 5).
    fn fill(&self) -> Result<Path> {
        if !self.template.starts_with(API_ROOT) {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "the path of a raw call must start with `/api/`",
            ));
        }
        let values: Vec<_> = self
            .values
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        Path::fill(self.template, &values)
    }
}

/// A query to an API of Toss Securities that hoga has no method for (ADR-0021).
///
/// It is a `GET`. The path and the names of parameters and places are `&'static str`: they
/// appear in logs, so they must be literals and not text built from account data
/// (TOSS-RAW-6). The values may be anything; they are not logged and not shown by `Debug`.
///
/// ```
/// use hoga_toss::{ApiGroup, RawQuery};
///
/// // The symbols that rose the most today: an API hoga has no method for.
/// let ranking = RawQuery::get("/api/v1/rankings", ApiGroup::Ranking)
///     .param("type", "TOP_GAINERS")
///     .param("marketCountry", "KR")
///     .param("duration", "1d");
/// # let _ = ranking;
/// ```
#[must_use = "a query does nothing until it is passed to `raw_query`"]
pub struct RawQuery {
    path: RawPath,
    group: ApiGroup,
    parameters: Vec<(&'static str, String)>,
}

impl RawQuery {
    /// Describes a `GET` request to `path`, limited in `group` (TOSS-RAW-1).
    ///
    /// The path and the group are those the documentation of the API gives. They are checked
    /// when the query is passed to the client.
    ///
    /// ```
    /// use hoga_toss::{ApiGroup, RawQuery};
    ///
    /// let sectors = RawQuery::get("/api/v1/sectors", ApiGroup::Sector);
    /// # let _ = sectors;
    /// ```
    pub fn get(path: &'static str, group: ApiGroup) -> Self {
        Self {
            path: RawPath::new(path),
            group,
            parameters: Vec::new(),
        }
    }

    /// Adds a parameter of the query string (TOSS-RAW-1). Parameters are sent in the order
    /// they were added, percent-encoded.
    ///
    /// ```
    /// use hoga_toss::{ApiGroup, RawQuery};
    ///
    /// let rate = RawQuery::get("/api/v1/exchange-rate", ApiGroup::MarketInfo)
    ///     .param("baseCurrency", "USD")
    ///     .param("quoteCurrency", "KRW");
    /// # let _ = rate;
    /// ```
    pub fn param(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.parameters.push((name, value.into()));
        self
    }

    /// Fills the place `{name}` in the path (TOSS-RAW-4). The value is percent-encoded as one
    /// segment of the path. Logs and errors show the path with its place, not the value.
    ///
    /// ```
    /// use hoga_toss::{ApiGroup, RawQuery};
    ///
    /// let warnings = RawQuery::get("/api/v1/stocks/{symbol}/warnings", ApiGroup::Stock)
    ///     .path_value("symbol", "005930");
    /// # let _ = warnings;
    /// ```
    pub fn path_value(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.path.values.push((name, value.into()));
        self
    }

    fn into_request(self) -> Result<Request<crate::http::Query>> {
        Ok(Request::get(self.path.fill()?, self.group, self.parameters))
    }
}

impl fmt::Debug for RawQuery {
    /// Shows the names of the parameters and not the values (TOSS-RAW-7).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parameters: Vec<_> = self.parameters.iter().map(|(name, _)| *name).collect();
        f.debug_struct("RawQuery")
            .field("path", &self.path.template)
            .field("group", &self.group)
            .field("parameters", &parameters)
            .finish_non_exhaustive()
    }
}

/// A request that changes something, to an API of Toss Securities that hoga has no method
/// for. It is sent exactly once (ADR-0021).
///
/// Use it for a conditional order, a US order, or an order of 100 million won or more, which
/// Toss Securities takes only with `confirmHighValueOrder` in the body. hoga adds nothing to
/// the body and reads nothing in it (TOSS-RAW-17).
///
/// ```
/// use hoga_toss::{ApiGroup, RawMutation};
/// use serde::Serialize;
///
/// #[derive(Serialize)]
/// #[serde(rename_all = "camelCase")]
/// struct UsOrder<'a> {
///     symbol: &'a str,
///     side: &'a str,
///     order_type: &'a str,
///     quantity: &'a str,
///     price: &'a str,
/// }
///
/// # fn main() -> hoga_toss::Result<()> {
/// let body = UsOrder { symbol: "AAPL", side: "BUY", order_type: "LIMIT", quantity: "1", price: "180.50" };
/// let order = RawMutation::post("/api/v1/orders", ApiGroup::Order, &body)?;
/// # let _ = order;
/// # Ok(())
/// # }
/// ```
#[must_use = "a mutation does nothing until it is passed to `TossAccount::raw_mutation`"]
pub struct RawMutation {
    path: RawPath,
    group: ApiGroup,
    payload: Payload,
}

impl RawMutation {
    /// Describes a `POST` request to `path` with `body` as JSON, limited in `group`
    /// (TOSS-RAW-2).
    ///
    /// ```
    /// use hoga_toss::{ApiGroup, RawMutation};
    ///
    /// # fn main() -> hoga_toss::Result<()> {
    /// // What the API takes is in the documentation of Toss Securities.
    /// let body = std::collections::BTreeMap::from([("orderType", "LIMIT"), ("price", "181.00")]);
    /// let amend = RawMutation::post("/api/v1/orders/{orderId}/modify", ApiGroup::Order, &body)?
    ///     .path_value("orderId", "the ID of the order");
    /// # let _ = amend;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`] if the body cannot be serialized as JSON. The error is
    ///   marked as definitely not placed.
    pub fn post(path: &'static str, group: ApiGroup, body: &impl Serialize) -> Result<Self> {
        Ok(Self {
            path: RawPath::new(path),
            group,
            payload: Payload::post(body)?,
        })
    }

    /// Describes a `DELETE` request to `path`, without a body, limited in `group`
    /// (TOSS-RAW-3).
    ///
    /// ```
    /// use hoga_toss::{ApiGroup, RawMutation};
    ///
    /// let cancel = RawMutation::delete(
    ///     "/api/v1/conditional-orders/{conditionalOrderId}",
    ///     ApiGroup::ConditionalOrder,
    /// )
    /// .path_value("conditionalOrderId", "the ID of the conditional order");
    /// # let _ = cancel;
    /// ```
    pub fn delete(path: &'static str, group: ApiGroup) -> Self {
        Self {
            path: RawPath::new(path),
            group,
            payload: Payload::Delete,
        }
    }

    /// Fills the place `{name}` in the path (TOSS-RAW-4). The value is percent-encoded as one
    /// segment of the path. Logs and errors show the path with its place, not the value.
    ///
    /// ```
    /// use hoga_toss::{ApiGroup, RawMutation};
    ///
    /// let delete = RawMutation::delete("/api/v1/strategies/{strategyId}", ApiGroup::Strategy)
    ///     .path_value("strategyId", "the ID of the strategy");
    /// # let _ = delete;
    /// ```
    pub fn path_value(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.path.values.push((name, value.into()));
        self
    }

    /// Every error is marked as definitely not placed: nothing has been sent.
    fn into_request(self) -> Result<Request<crate::http::Mutation>> {
        let path = self.path.fill().map_err(ErrorExt::order_not_placed)?;
        Ok(Request::mutation(path, self.group, self.payload))
    }
}

impl fmt::Debug for RawMutation {
    /// Shows neither the body nor the values in the path (TOSS-RAW-7).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawMutation")
            .field("method", &self.payload.method())
            .field("path", &self.path.template)
            .field("group", &self.group)
            .finish_non_exhaustive()
    }
}

/// The response to a raw call: a body Toss Securities marked as a success.
///
/// `Debug` does not show the body, which can hold account data (TOSS-RAW-24).
pub struct RawResponse {
    raw: Raw,
}

impl RawResponse {
    /// Reads the `result` member of the body into your type (TOSS-RAW-19). Strings may borrow
    /// from the response. The type describes `result`, not the object around it.
    ///
    /// The response to a `DELETE` has no body, so decoding it is always an error
    /// (TOSS-RAW-21).
    ///
    /// ```
    /// use hoga_toss::{RawResponse, Result};
    /// use serde::Deserialize;
    ///
    /// #[derive(Deserialize)]
    /// struct Rankings<'a> {
    ///     #[serde(borrow)]
    ///     rankings: Vec<Ranked<'a>>,
    /// }
    ///
    /// #[derive(Deserialize)]
    /// struct Ranked<'a> {
    ///     symbol: &'a str,
    /// }
    ///
    /// fn symbols(response: &RawResponse) -> Result<Vec<&str>> {
    ///     let result: Rankings<'_> = response.decode()?;
    ///     Ok(result.rankings.iter().map(|ranked| ranked.symbol).collect())
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Decode`] if `result` does not fit the type, or there is no body. The
    ///   error gives the path and the position, and nothing from the body.
    pub fn decode<'a, T: Deserialize<'a>>(&'a self) -> Result<T> {
        self.raw.result()
    }

    /// The whole body as Toss Securities sent it, `result` and what is around it
    /// (TOSS-RAW-20). It can hold account data. The response to a `DELETE` is an empty string
    /// (TOSS-RAW-21).
    ///
    /// ```
    /// use hoga_toss::{RawResponse, Result};
    ///
    /// fn is_empty(response: &RawResponse) -> Result<bool> {
    ///     Ok(response.text()?.is_empty())
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Decode`] if the body is not UTF-8.
    pub fn text(&self) -> Result<&str> {
        std::str::from_utf8(self.raw.body())
            .map_err(|_| Error::new(ErrorKind::Decode, "the response body is not UTF-8"))
    }

    /// When sending began, for a mutation; `None` for a query (TOSS-RAW-22).
    ///
    /// ```
    /// use hoga_toss::{RawResponse, jiff::Timestamp};
    ///
    /// fn sent(response: &RawResponse) -> Option<Timestamp> {
    ///     response.sent_at()
    /// }
    /// ```
    #[must_use]
    pub fn sent_at(&self) -> Option<Timestamp> {
        self.raw.sent_at()
    }
}

impl fmt::Debug for RawResponse {
    /// Does not show the body (TOSS-RAW-24).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawResponse")
            .field("sent_at", &self.sent_at())
            .finish_non_exhaustive()
    }
}

impl<M: LiveMode> Toss<M> {
    /// Sends a query to an API hoga has no method for, without an account (TOSS-RAW-12).
    ///
    /// hoga adds the token, waits for the rate limiter of the group, retries by the configured
    /// policy, and classifies a failure as for its own calls. Reading the response is the
    /// caller's part. For an API on an account, use [`TossAccount::raw_query`].
    ///
    /// ```no_run
    /// use hoga_toss::{ApiGroup, LiveReadOnly, RawQuery, Toss};
    ///
    /// # async fn example(toss: &Toss<LiveReadOnly>) -> hoga_toss::Result<()> {
    /// let ranking = toss
    ///     .raw_query(
    ///         RawQuery::get("/api/v1/rankings", ApiGroup::Ranking)
    ///             .param("type", "TOP_GAINERS")
    ///             .param("marketCountry", "KR")
    ///             .param("duration", "1d"),
    ///     )
    ///     .await?;
    /// println!("{}", ranking.text()?);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// The client has no `raw_mutation`: everything that changes something is on an account,
    /// so it is sent through a [`TossAccount`] (TOSS-RAW-14).
    ///
    /// ```compile_fail
    /// # use hoga_toss::{LiveTrading, RawMutation, Toss};
    /// # async fn example(toss: &Toss<LiveTrading>, mutation: RawMutation) {
    /// let _ = toss.raw_mutation(mutation).await;
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`] if the path does not start with `/api/`, or the values
    ///   do not match the places in it (nothing is sent), or Toss Securities finds the request
    ///   invalid
    /// - The errors of any query: [`ErrorKind::Auth`], [`ErrorKind::RateLimited`],
    ///   [`ErrorKind::Transport`], and the kind the broker's error code maps to
    pub async fn raw_query(&self, query: RawQuery) -> Result<RawResponse> {
        let raw = self.query(query.into_request()?).await?;
        Ok(RawResponse { raw })
    }
}

impl<M: LiveMode> TossAccount<M> {
    /// Sends a query on this account to an API hoga has no method for (TOSS-RAW-12).
    ///
    /// It is [`Toss::raw_query`] with the account header of this handle.
    ///
    /// ```no_run
    /// use hoga_toss::{ApiGroup, LiveReadOnly, RawQuery, TossAccount};
    ///
    /// # async fn example(account: &TossAccount<LiveReadOnly>) -> hoga_toss::Result<()> {
    /// let open = account
    ///     .raw_query(
    ///         RawQuery::get("/api/v1/conditional-orders", ApiGroup::ConditionalOrderHistory)
    ///             .param("status", "OPEN"),
    ///     )
    ///     .await?;
    /// println!("{} bytes", open.text()?.len());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// As [`Toss::raw_query`].
    pub async fn raw_query(&self, query: RawQuery) -> Result<RawResponse> {
        let raw = self.query(query.into_request()?).await?;
        Ok(RawResponse { raw })
    }
}

impl<M: OrdersAllowed + LiveMode> TossAccount<M> {
    /// Sends a request that changes something on this account to an API hoga has no method
    /// for, exactly once (TOSS-RAW-15).
    ///
    /// It is never retried (ADR-0007). Once this returns a response, Toss Securities has
    /// accepted the request: an error from [`RawResponse::decode`] after that says nothing
    /// about the order (TOSS-RAW-23).
    ///
    /// Toss Securities has no paper trading: this reaches a real account.
    ///
    /// ```no_run
    /// use hoga_toss::{ApiGroup, LiveTrading, RawMutation, TossAccount};
    ///
    /// # async fn example(account: &TossAccount<LiveTrading>, id: &str) -> hoga_toss::Result<()> {
    /// let cancel = RawMutation::delete(
    ///     "/api/v1/conditional-orders/{conditionalOrderId}",
    ///     ApiGroup::ConditionalOrder,
    /// )
    /// .path_value("conditionalOrderId", id);
    /// account.raw_mutation(cancel).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// It exists only in the mode that may order. A read-only handle does not have it
    /// (TOSS-RAW-16):
    ///
    /// ```compile_fail
    /// # use hoga_toss::{LiveReadOnly, RawMutation, TossAccount};
    /// # async fn example(account: &TossAccount<LiveReadOnly>, mutation: RawMutation) {
    /// let _ = account.raw_mutation(mutation).await;
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Every error says whether the request was definitely not placed
    /// ([`Error::order_definitely_not_placed`]).
    ///
    /// - [`ErrorKind::InvalidRequest`] if the path does not start with `/api/`, or the values
    ///   do not match the places in it (nothing is sent), or Toss Securities finds the request
    ///   invalid (not placed)
    /// - [`ErrorKind::OrderOutcomeUnknown`] if no definitive response arrived after sending
    ///   began; [`Error::order_sent_at`] gives the time
    /// - The kind the broker's error code maps to, if Toss Securities rejected the request (not
    ///   placed)
    pub async fn raw_mutation(&self, mutation: RawMutation) -> Result<RawResponse> {
        let raw = self.mutate(mutation.into_request()?).await?;
        Ok(RawResponse { raw })
    }
}
