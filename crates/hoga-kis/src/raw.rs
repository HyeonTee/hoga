//! Raw calls: APIs of KIS that hoga has no method for (`docs/spec/kis-raw.md`).

use std::fmt;

use hoga_core::broker::ErrorExt;
use hoga_core::jiff::Timestamp;
use hoga_core::{Error, ErrorKind, Mode, OrdersAllowed, Result};
use serde::{Deserialize, Serialize};

use crate::Kis;
use crate::http::{Mutation, Query, Raw, Request};

#[cfg(test)]
mod tests;

/// A `GET` request to an API of KIS that hoga has no method for (ADR-0021).
///
/// The path, the `tr_id` and the parameter names are `&'static str`: they appear in logs, so
/// they must be literals and not text built from account data (KIS-RAW-4). Values may hold
/// anything; they are not logged and not shown by `Debug`.
///
/// ```
/// use hoga_kis::RawQuery;
///
/// // The members trading a symbol: an API hoga has no method for.
/// let query = RawQuery::get(
///     "/uapi/domestic-stock/v1/quotations/inquire-member",
///     "FHKST01010600",
/// )
/// .param("FID_COND_MRKT_DIV_CODE", "J")
/// .param("FID_INPUT_ISCD", "005930");
/// # let _ = query;
/// ```
#[must_use = "a query does nothing until it is passed to `Kis::raw_query`"]
pub struct RawQuery {
    request: Request<Query>,
    names: Vec<&'static str>,
}

impl RawQuery {
    /// Describes a `GET` request to `path` with the `tr_id` header (KIS-RAW-1).
    ///
    /// The `tr_id` of an API can differ between the paper and the live server; pass the one of
    /// the server the client talks to.
    pub fn get(path: &'static str, tr_id: &'static str) -> Self {
        Self {
            request: Request::get(path, tr_id),
            names: Vec::new(),
        }
    }

    /// Adds a query parameter. Parameters are sent in the order they were added (KIS-RAW-1).
    pub fn param(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.request = self.request.param(name, value);
        self.names.push(name);
        self
    }

    /// Asks for the next page of a paginated API (KIS-RAW-2).
    ///
    /// Pass the position parameters the API wants on a next page (such as `CTX_AREA_FK100`,
    /// from the previous response) with [`RawQuery::param`].
    pub fn next_page(mut self) -> Self {
        self.request = self.request.next_page();
        self
    }
}

impl fmt::Debug for RawQuery {
    /// Shows the parameter names and not their values, which can hold an account number
    /// (KIS-RAW-6).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawQuery")
            .field("path", &self.request.path())
            .field("tr_id", &self.request.tr_id())
            .field("params", &self.names)
            .finish_non_exhaustive()
    }
}

/// A `POST` request to an API of KIS that hoga has no method for, sent exactly once
/// (ADR-0021).
///
/// Use it for anything that changes the account: an order type hoga does not offer, a
/// reservation order, an overseas order.
///
/// ```
/// use hoga_kis::RawMutation;
/// use serde::Serialize;
///
/// #[derive(Serialize)]
/// struct Body<'a> {
///     #[serde(rename = "CANO")]
///     account: &'a str,
///     #[serde(rename = "PDNO")]
///     symbol: &'a str,
/// }
///
/// # fn main() -> hoga_kis::Result<()> {
/// let body = Body { account: "12345678", symbol: "005930" };
/// let mutation = RawMutation::post(
///     "/uapi/domestic-stock/v1/trading/order-resv",
///     "CTSC0008U",
///     &body,
/// )?;
/// # let _ = mutation;
/// # Ok(())
/// # }
/// ```
#[must_use = "a mutation does nothing until it is passed to `Kis::raw_mutation`"]
pub struct RawMutation {
    request: Request<Mutation>,
}

impl RawMutation {
    /// Describes a `POST` request to `path` with the `tr_id` header and `body` as JSON
    /// (KIS-RAW-3).
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`] if the body cannot be serialized as JSON. The error is
    ///   marked as definitely not placed.
    pub fn post(path: &'static str, tr_id: &'static str, body: &impl Serialize) -> Result<Self> {
        Ok(Self {
            request: Request::post(path, tr_id, body)?,
        })
    }
}

impl fmt::Debug for RawMutation {
    /// Does not show the body, which can hold an account number (KIS-RAW-6).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawMutation")
            .field("path", &self.request.path())
            .field("tr_id", &self.request.tr_id())
            .finish_non_exhaustive()
    }
}

/// The response to a raw call: a body KIS marked as successful, not read by hoga.
pub struct RawResponse {
    raw: Raw,
}

impl RawResponse {
    /// Reads the body as JSON into the caller's type, which may borrow strings from the
    /// response (KIS-RAW-11).
    ///
    /// ```
    /// # use hoga_kis::{RawResponse, Result};
    /// use serde::Deserialize;
    ///
    /// #[derive(Deserialize)]
    /// struct Members<'a> {
    ///     #[serde(borrow)]
    ///     output: Vec<Member<'a>>,
    /// }
    ///
    /// #[derive(Deserialize)]
    /// struct Member<'a> {
    ///     seln_mbcr_name1: &'a str,
    /// }
    ///
    /// fn first_seller(response: &RawResponse) -> Result<Option<&str>> {
    ///     let members: Members<'_> = response.decode()?;
    ///     Ok(members.output.first().map(|member| member.seln_mbcr_name1))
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

    /// The body as KIS sent it (KIS-RAW-12). It can hold account data.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Decode`] if the body is not UTF-8.
    pub fn text(&self) -> Result<&str> {
        std::str::from_utf8(self.raw.body())
            .map_err(|_| Error::new(ErrorKind::Decode, "the response body is not UTF-8"))
    }

    /// Whether KIS says the query has a next page (KIS-RAW-13).
    #[must_use]
    pub fn has_next_page(&self) -> bool {
        self.raw.has_next_page()
    }

    /// When sending began, for a mutation; `None` for a query (KIS-RAW-14).
    #[must_use]
    pub fn sent_at(&self) -> Option<Timestamp> {
        self.raw.sent_at()
    }
}

impl fmt::Debug for RawResponse {
    /// Does not show the body (KIS-RAW-16).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawResponse")
            .field("has_next_page", &self.has_next_page())
            .field("sent_at", &self.sent_at())
            .finish_non_exhaustive()
    }
}

/// A path is relative to the server and starts with `/` (KIS-RAW-5).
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

impl<M: Mode> Kis<M> {
    /// Sends a query to an API hoga has no method for (KIS-RAW-7).
    ///
    /// hoga adds the token and the app key headers, waits for the rate limiter, retries by the
    /// configured policy, and classifies a failure as for its own calls. Reading the response
    /// is the caller's part.
    ///
    /// ```no_run
    /// # use hoga_kis::{Kis, RawQuery};
    /// # async fn example(kis: Kis) -> hoga_kis::Result<()> {
    /// let response = kis
    ///     .raw_query(
    ///         RawQuery::get(
    ///             "/uapi/domestic-stock/v1/quotations/inquire-member",
    ///             "FHKST01010600",
    ///         )
    ///         .param("FID_COND_MRKT_DIV_CODE", "J")
    ///         .param("FID_INPUT_ISCD", "005930"),
    ///     )
    ///     .await?;
    /// println!("{}", response.text()?);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`] if the path does not start with `/`
    /// - The errors of any query: [`ErrorKind::Auth`], [`ErrorKind::RateLimited`],
    ///   [`ErrorKind::Transport`], and the kind KIS's error code maps to
    pub async fn raw_query(&self, query: RawQuery) -> Result<RawResponse> {
        check_path(query.request.path())?;
        let raw = self.query(query.request).await?;
        Ok(RawResponse { raw })
    }
}

impl<M: OrdersAllowed> Kis<M> {
    /// Sends a request that changes the account to an API hoga has no method for, exactly
    /// once (KIS-RAW-8).
    ///
    /// It is never retried (ADR-0007). Once this returns a response, KIS has accepted the
    /// request: an error from [`RawResponse::decode`] after that says nothing about the order.
    ///
    /// It exists only in the modes that may order. A read-only client does not have it
    /// (KIS-RAW-9):
    ///
    /// ```compile_fail
    /// # use hoga_kis::{Kis, LiveReadOnly, RawMutation};
    /// # async fn example(kis: Kis<LiveReadOnly>, mutation: RawMutation) {
    /// let _ = kis.raw_mutation(mutation).await;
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
    /// - The kind KIS's error code maps to, if KIS rejected the request (not placed)
    pub async fn raw_mutation(&self, mutation: RawMutation) -> Result<RawResponse> {
        check_path(mutation.request.path()).map_err(ErrorExt::order_not_placed)?;
        let raw = self.mutate_raw(mutation.request).await?;
        Ok(RawResponse { raw })
    }
}
