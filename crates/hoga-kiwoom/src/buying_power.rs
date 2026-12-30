//! Buying power query (`docs/spec/kiwoom-buying-power.md`).

use hoga_core::{
    BuyingPower, Error, ErrorKind, Market, Mode, OrderType, Price, Result, Symbol, Venue,
};
use serde::Deserialize;

use crate::client::Kiwoom;
use crate::http::Request;
use crate::wire::{Fields, Text, text};

const PATH: &str = "/api/dostk/acnt";
const API_ID: &str = "kt00011";
const FIELDS: Fields = Fields("buying power");

impl<M: Mode> Kiwoom<M> {
    /// Queries how much of a symbol the account of the key can buy with an order of the given
    /// type.
    ///
    /// Nothing is ordered. Pass the same [`OrderType`] as the order you are about to place: the
    /// quantity depends on the price. Kiwoom Securities works a quantity out only for a price,
    /// so for a market order hoga first asks for the quote and uses the KRX upper price limit.
    ///
    /// `margin_amount` is worked out at the margin rate Kiwoom Securities applies to this
    /// symbol and account.
    ///
    /// ```no_run
    /// use hoga_kiwoom::{Kiwoom, OrderType, Symbol};
    ///
    /// # async fn example(kiwoom: Kiwoom) -> hoga_kiwoom::Result<()> {
    /// let power = kiwoom
    ///     .buying_power(Symbol::kr("005930")?, OrderType::Market)
    ///     .await?;
    /// if let (Some(quantity), Some(unit_price)) = (power.quantity, power.unit_price) {
    ///     println!("can buy {quantity} shares at up to {unit_price}");
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`]: the limit price is 0. No request is sent.
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market. No request is
    ///   sent.
    /// - [`ErrorKind::NotFound`]: Kiwoom Securities does not know the symbol.
    /// - [`ErrorKind::Decode`]: a response does not have the expected shape.
    /// - [`ErrorKind::Other`]: Kiwoom Securities refused the price. Its live server refuses a
    ///   limit price below the lower price limit; the paper server does not. The reason is in
    ///   [`Error::broker`].
    /// - Any other reason a request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn buying_power(&self, symbol: Symbol, order_type: OrderType) -> Result<BuyingPower> {
        // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
        match symbol.market() {
            Market::Kr => {}
            _ => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "the Kiwoom buying power query supports only symbols on the Korean market",
                ));
            }
        }
        let unit_price = match order_type {
            OrderType::Limit(price) => {
                // Kiwoom answers a price of 0 with quantities of 0, as if nothing could be
                // bought.
                if price.as_decimal().is_zero() {
                    return Err(Error::new(
                        ErrorKind::InvalidRequest,
                        "the limit price must be greater than 0",
                    ));
                }
                price
            }
            OrderType::Market => {
                let limit = self.quote(symbol).await?.upper_limit.ok_or_else(|| {
                    Error::new(
                        ErrorKind::Decode,
                        "quote response: the upper price limit is missing",
                    )
                })?;
                if limit.as_decimal().is_zero() {
                    return Err(Error::new(
                        ErrorKind::Decode,
                        "quote response: the upper price limit is 0",
                    ));
                }
                limit
            }
            // Order types can grow. An unknown one is not asked about.
            _ => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "this version of hoga-kiwoom does not know this order type",
                ));
            }
        };

        let request = Request::query(
            PATH,
            API_ID,
            &Body {
                stk_cd: symbol.code(),
                uv: &unit_price.as_decimal().normalize().to_string(),
            },
        )?;
        let raw = match self.query(request).await {
            Ok(raw) => raw,
            Err(error) => return Err(self.explain(symbol, error).await),
        };
        raw.decode::<Wire<'_>>()?
            .into_buying_power(symbol, unit_price)
    }

    /// Kiwoom rejects an unknown symbol with a message that says only that the query failed.
    /// When a rejection carries no known cause, the quote says whether the symbol exists.
    /// A failure of that check leaves the rejection as it was.
    async fn explain(&self, symbol: Symbol, error: Error) -> Error {
        if error.broker().is_none() || error.kind() != ErrorKind::Other {
            return error;
        }
        match self.ensure_listed(symbol, Venue::Krx.into()).await {
            Err(missing) if missing.kind() == ErrorKind::NotFound => missing,
            Ok(()) | Err(_) => error,
        }
    }
}

#[derive(serde::Serialize)]
struct Body<'a> {
    stk_cd: &'a str,
    /// The price per share to work the quantities out with.
    uv: &'a str,
}

/// The fields read from the response, which is one flat object. The HTTP layer has already
/// looked at the field that decides the outcome (`return_code`).
///
/// Deserializing does not fail here even when a field has the wrong shape, so that the error
/// can name the field at fault. Strings borrow from the body.
#[derive(Deserialize)]
struct Wire<'a> {
    /// The margin rate applied to this symbol and account, such as `20%`.
    #[serde(borrow)]
    aplc_rt: Option<Text<'a>>,
    #[serde(borrow)]
    profa_20ord_alow_amt: Option<Text<'a>>,
    #[serde(borrow)]
    profa_20ord_alowq: Option<Text<'a>>,
    #[serde(borrow)]
    profa_30ord_alow_amt: Option<Text<'a>>,
    #[serde(borrow)]
    profa_30ord_alowq: Option<Text<'a>>,
    #[serde(borrow)]
    profa_40ord_alow_amt: Option<Text<'a>>,
    #[serde(borrow)]
    profa_40ord_alowq: Option<Text<'a>>,
    #[serde(borrow)]
    profa_50ord_alow_amt: Option<Text<'a>>,
    #[serde(borrow)]
    profa_50ord_alowq: Option<Text<'a>>,
    #[serde(borrow)]
    profa_60ord_alow_amt: Option<Text<'a>>,
    #[serde(borrow)]
    profa_60ord_alowq: Option<Text<'a>>,
    #[serde(borrow)]
    profa_100ord_alow_amt: Option<Text<'a>>,
    #[serde(borrow)]
    profa_100ord_alowq: Option<Text<'a>>,
    /// Without margin buying.
    #[serde(borrow)]
    min_ord_alow_amt: Option<Text<'a>>,
    #[serde(borrow)]
    min_ord_alowq: Option<Text<'a>>,
    #[serde(borrow)]
    ord_alowa: Option<Text<'a>>,
}

impl Wire<'_> {
    fn into_buying_power(self, symbol: Symbol, unit_price: Price) -> Result<BuyingPower> {
        // The response has an amount and a quantity for every margin rate. The ones that hold
        // for this symbol and account are those of the applied rate.
        let (amount_name, amount, quantity_name, quantity) = match text(&self.aplc_rt) {
            Some("20%") => (
                "profa_20ord_alow_amt",
                &self.profa_20ord_alow_amt,
                "profa_20ord_alowq",
                &self.profa_20ord_alowq,
            ),
            Some("30%") => (
                "profa_30ord_alow_amt",
                &self.profa_30ord_alow_amt,
                "profa_30ord_alowq",
                &self.profa_30ord_alowq,
            ),
            Some("40%") => (
                "profa_40ord_alow_amt",
                &self.profa_40ord_alow_amt,
                "profa_40ord_alowq",
                &self.profa_40ord_alowq,
            ),
            Some("50%") => (
                "profa_50ord_alow_amt",
                &self.profa_50ord_alow_amt,
                "profa_50ord_alowq",
                &self.profa_50ord_alowq,
            ),
            Some("60%") => (
                "profa_60ord_alow_amt",
                &self.profa_60ord_alow_amt,
                "profa_60ord_alowq",
                &self.profa_60ord_alowq,
            ),
            Some("100%") => (
                "profa_100ord_alow_amt",
                &self.profa_100ord_alow_amt,
                "profa_100ord_alowq",
                &self.profa_100ord_alowq,
            ),
            Some(_) | None => return Err(FIELDS.unreadable("aplc_rt")),
        };
        Ok(BuyingPower::new(
            symbol,
            FIELDS.plain("min_ord_alow_amt", &self.min_ord_alow_amt)?,
        )
        .with_cash(FIELDS.plain("ord_alowa", &self.ord_alowa)?)
        .with_quantity(FIELDS.plain("min_ord_alowq", &self.min_ord_alowq)?)
        .with_unit_price(unit_price)
        .with_margin_amount(FIELDS.plain(amount_name, amount)?)
        .with_margin_quantity(FIELDS.plain(quantity_name, quantity)?))
    }
}

#[cfg(test)]
mod tests;
