//! Raw calls: APIs of Kiwoom Securities that hoga has no method for
//! (`docs/spec/kiwoom-raw.md`).

use std::fmt;

use hoga_core::broker::ErrorExt;
use hoga_core::jiff::Timestamp;
use hoga_core::{Error, ErrorKind, Mode, OrdersAllowed, Result};
use serde::{Deserialize, Serialize};

use crate::Kiwoom;
use crate::http::{Mutation, NextKey, Query, Raw, Request};

#[cfg(test)]
mod tests;

/// The API IDs that place, amend or cancel an order or request a currency exchange, as listed
/// in `docs/brokers/kiwoom.md`. They are never sent as a query, which may be retried
/// (KIWOOM-RAW-8).
const ORDER_APIS: [&str; 17] = [
    // Stock orders: buy, sell, amend, cancel.
    "kt10000", "kt10001", "kt10002", "kt10003", // Credit orders.
    "kt10006", "kt10007", "kt10008", "kt10009", // Gold spot orders.
    "kt50000", "kt50001", "kt50002", "kt50003", // US stock orders.
    "ust20000", "ust20001", "ust20002", "ust20003", // Currency exchange request.
    "ust31302",
];

/// A query to an API of Kiwoom Securities that hoga has no method for (ADR-0021).
///
/// The path and the API ID are `&'static str`: they appear in logs and the API ID selects the
/// rate limiter, so they must be literals and not text built from account data
/// (KIWOOM-RAW-4). The body may hold anything; it is not logged and not shown by `Debug`.
///
/// ```
/// use hoga_kiwoom::RawQuery;
/// use serde::Serialize;
///
/// #[derive(Serialize)]
/// struct Body<'a> {
///     stk_cd: &'a str,
/// }
///
/// # fn main() -> hoga_kiwoom::Result<()> {
/// // The brokers trading a symbol: an API hoga has no method for.
/// let query = RawQuery::new("/api/dostk/stkinfo", "ka10002", &Body { stk_cd: "005930" })?;
/// # let _ = query;
/// # Ok(())
/// # }
/// ```
#[must_use = "a query does nothing until it is passed to `Kiwoom::raw_query`"]
pub struct RawQuery {
    request: Request<Query>,
}

impl RawQuery {
    /// Describes a request to `path` with the `api-id` header and `body` as JSON
    /// (KIWOOM-RAW-1).
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`] if the body cannot be serialized as JSON
    pub fn new(path: &'static str, api_id: &'static str, body: &impl Serialize) -> Result<Self> {
        Ok(Self {
            request: Request::query(path, api_id, body)?,
        })
    }

    /// Asks for the page a previous response pointed at (KIWOOM-RAW-2).
    pub fn next_page(mut self, page: RawPage) -> Self {
        self.request = self.request.next_page(page.0);
        self
    }
}

impl fmt::Debug for RawQuery {
    /// Does not show the body (KIWOOM-RAW-6).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawQuery")
            .field("path", &self.request.path())
            .field("api_id", &self.request.api_id())
            .finish_non_exhaustive()
    }
}

/// A request that changes the account, to an API of Kiwoom Securities that hoga has no method
/// for. It is sent exactly once (ADR-0021).
///
/// Use it for an order type hoga does not offer, a credit order, an overseas order.
///
/// ```
/// use hoga_kiwoom::RawMutation;
/// use serde::Serialize;
///
/// #[derive(Serialize)]
/// struct Body<'a> {
///     dmst_stex_tp: &'a str,
///     stk_cd: &'a str,
///     ord_qty: &'a str,
///     trde_tp: &'a str,
/// }
///
/// # fn main() -> hoga_kiwoom::Result<()> {
/// let body = Body { dmst_stex_tp: "KRX", stk_cd: "005930", ord_qty: "1", trde_tp: "3" };
/// let mutation = RawMutation::new("/api/dostk/crdordr", "kt10006", &body)?;
/// # let _ = mutation;
/// # Ok(())
/// # }
/// ```
#[must_use = "a mutation does nothing until it is passed to `Kiwoom::raw_mutation`"]
pub struct RawMutation {
    request: Request<Mutation>,
}

impl RawMutation {
    /// Describes a request to `path` with the `api-id` header and `body` as JSON
    /// (KIWOOM-RAW-3).
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`] if the body cannot be serialized as JSON. The error is
    ///   marked as definitely not placed.
    pub fn new(path: &'static str, api_id: &'static str, body: &impl Serialize) -> Result<Self> {
        Ok(Self {
            request: Request::post(path, api_id, body)?,
        })
    }
}

impl fmt::Debug for RawMutation {
    /// Does not show the body (KIWOOM-RAW-6).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawMutation")
            .field("path", &self.request.path())
            .field("api_id", &self.request.api_id())
            .finish_non_exhaustive()
    }
}

/// Where the next page of a raw query starts. It comes only from
/// [`RawResponse::next_page`], so a next page cannot be asked for with a made-up key.
#[derive(Clone)]
pub struct RawPage(NextKey);

impl fmt::Debug for RawPage {
    /// Does not show the key (KIWOOM-RAW-6).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawPage").finish_non_exhaustive()
    }
}

/// The response to a raw call: a body Kiwoom Securities marked as successful, not read by
/// hoga.
pub struct RawResponse {
    raw: Raw,
}

impl RawResponse {
    /// Reads the body as JSON into the caller's type, which may borrow strings from the
    /// response (KIWOOM-RAW-12).
    ///
    /// ```
    /// # use hoga_kiwoom::{RawResponse, Result};
    /// use serde::Deserialize;
    ///
    /// #[derive(Deserialize)]
    /// struct Brokers<'a> {
    ///     sel_trde_ori_nm_1: &'a str,
    /// }
    ///
    /// fn first_seller(response: &RawResponse) -> Result<&str> {
    ///     Ok(response.decode::<Brokers<'_>>()?.sel_trde_ori_nm_1)
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Decode`] if the body does not fit the type. The error gives the path and
    ///   the position, and nothing from the body.
    pub fn decode<'a, T: Deserialize<'a>>(&'a self) -> Result<T> {
        self.raw.decode()
    }

    /// The body as Kiwoom Securities sent it (KIWOOM-RAW-13). It can hold account data.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Decode`] if the body is not UTF-8.
    pub fn text(&self) -> Result<&str> {
        std::str::from_utf8(self.raw.body())
            .map_err(|_| Error::new(ErrorKind::Decode, "the response body is not UTF-8"))
    }

    /// The page after this one, when the response says there is one (KIWOOM-RAW-14).
    #[must_use]
    pub fn next_page(&self) -> Option<RawPage> {
        self.raw.next_page().cloned().map(RawPage)
    }

    /// When sending began, for a mutation; `None` for a query (KIWOOM-RAW-15).
    #[must_use]
    pub fn sent_at(&self) -> Option<Timestamp> {
        self.raw.sent_at()
    }
}

impl fmt::Debug for RawResponse {
    /// Does not show the body (KIWOOM-RAW-17).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawResponse")
            .field("has_next_page", &self.raw.next_page().is_some())
            .field("sent_at", &self.sent_at())
            .finish_non_exhaustive()
    }
}

/// A path is relative to the server and starts with `/` (KIWOOM-RAW-5).
fn check_path(path: &str) -> Result<()> {
    if path.starts_with('/') {
        Ok(())
    } else {
        Err(Error::new(
            ErrorKind::InvalidRequest,
            "the path of a raw call must start with `/`",
        ))
    }
}

impl<M: Mode> Kiwoom<M> {
    /// Sends a query to an API hoga has no method for (KIWOOM-RAW-7).
    ///
    /// hoga adds the token, waits for the rate limiter of the API, retries by the configured
    /// policy, and classifies a failure as for its own calls. Reading the response is the
    /// caller's part.
    ///
    /// A query may be sent more than once. Every Kiwoom API is a `POST`, so hoga cannot tell
    /// an order from a query by the request: it refuses the order APIs it knows
    /// (KIWOOM-RAW-8), and anything else that changes the account must go through
    /// [`Kiwoom::raw_mutation`].
    ///
    /// ```no_run
    /// # use hoga_kiwoom::{Kiwoom, RawQuery};
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let body = [("stk_cd", "005930")];
    /// let body: std::collections::BTreeMap<_, _> = body.into_iter().collect();
    /// let response = kiwoom
    ///     .raw_query(RawQuery::new("/api/dostk/stkinfo", "ka10002", &body)?)
    ///     .await?;
    /// println!("{}", response.text()?);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`] if the path does not start with `/`, or the API ID is
    ///   one that places, amends or cancels an order
    /// - The errors of any query: [`ErrorKind::Auth`], [`ErrorKind::RateLimited`],
    ///   [`ErrorKind::Transport`], and the kind Kiwoom's error code maps to
    pub async fn raw_query(&self, query: RawQuery) -> Result<RawResponse> {
        check_path(query.request.path())?;
        if ORDER_APIS.contains(&query.request.api_id()) {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "this API changes the account and must never be retried: send it with `raw_mutation`",
            ));
        }
        let raw = self.query(query.request).await?;
        Ok(RawResponse { raw })
    }
}

impl<M: OrdersAllowed> Kiwoom<M> {
    /// Sends a request that changes the account to an API hoga has no method for, exactly
    /// once (KIWOOM-RAW-9).
    ///
    /// It is never retried (ADR-0007). Once this returns a response, Kiwoom Securities has
    /// accepted the request: an error from [`RawResponse::decode`] after that says nothing
    /// about the order.
    ///
    /// It exists only in the modes that may order. A read-only client does not have it
    /// (KIWOOM-RAW-10):
    ///
    /// ```compile_fail
    /// # use hoga_kiwoom::{Kiwoom, LiveReadOnly, RawMutation};
    /// # async fn example(kiwoom: Kiwoom<LiveReadOnly>, mutation: RawMutation) {
    /// let _ = kiwoom.raw_mutation(mutation).await;
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Every error says whether the request was definitely not placed
    /// ([`Error::order_definitely_not_placed`]).
    ///
    /// - [`ErrorKind::InvalidRequest`] if the path does not start with `/` (not placed)
    /// - [`ErrorKind::OrderOutcomeUnknown`] if no definitive response arrived after sending
    ///   began; [`Error::order_sent_at`] gives the time
    /// - The kind Kiwoom's error code maps to, if Kiwoom rejected the request (not placed)
    pub async fn raw_mutation(&self, mutation: RawMutation) -> Result<RawResponse> {
        check_path(mutation.request.path()).map_err(ErrorExt::order_not_placed)?;
        let raw = self.mutate_raw(mutation.request).await?;
        Ok(RawResponse { raw })
    }
}
