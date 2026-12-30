//! Buying power query (`docs/spec/kis-buying-power.md`).

use std::str::FromStr;

use hoga_core::{BuyingPower, Error, ErrorKind, Market, Mode, OrderType, Price, Result, Symbol};
use serde::Deserialize;

use crate::account::KisAccount;
use crate::environment::Site;
use crate::http::{Query, Request};
use crate::order::plain;
use crate::wire::{Object, Text};

const PATH: &str = "/uapi/domestic-stock/v1/trading/inquire-psbl-order";

impl<M: Mode> KisAccount<M> {
    /// Queries how much of a symbol the account can buy with an order of the given type.
    ///
    /// Nothing is ordered. Pass the same [`OrderType`] as the order you are about to place: the
    /// quantity depends on the price, and for a market order KIS works it out at the upper
    /// price limit.
    ///
    /// ```no_run
    /// use hoga_kis::{AccountId, Kis, OrderType, Symbol};
    ///
    /// # async fn example() -> hoga_kis::Result<()> {
    /// let kis = Kis::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    ///
    /// let account = kis.account(AccountId::new("12345678-01")?)?;
    /// let power = account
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
    /// - [`ErrorKind::InvalidRequest`]: the limit price is 0 (no request is sent), or KIS does
    ///   not accept the account number.
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market (no request is
    ///   sent).
    /// - [`ErrorKind::NotFound`]: KIS does not know the symbol.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape.
    /// - Any other reason the request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn buying_power(&self, symbol: Symbol, order_type: OrderType) -> Result<BuyingPower> {
        let tr_id = tr_id(Site::of::<M::Environment>());
        let request = request(tr_id, self.parts(), symbol, order_type)?;
        let raw = self.client().query(request).await?;
        raw.decode::<Wire<'_>>()?.into_buying_power(symbol)
    }
}

const fn tr_id(site: Site) -> &'static str {
    match site {
        Site::Paper => "VTTC8908R",
        Site::Live => "TTTC8908R",
    }
}

fn request(
    tr_id: &'static str,
    (number, product): (&str, &str),
    symbol: Symbol,
    order_type: OrderType,
) -> Result<Request<Query>> {
    // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
    match symbol.market() {
        Market::Kr => {}
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "the KIS buying power query supports only symbols on the Korean market",
            ));
        }
    }
    let (division, price) = match order_type {
        OrderType::Limit(price) => {
            // KIS answers a limit price of 0 with a quantity at a price of its own choosing.
            if price.as_decimal().is_zero() {
                return Err(Error::new(
                    ErrorKind::InvalidRequest,
                    "the limit price must be greater than 0",
                ));
            }
            ("00", plain(price.as_decimal()))
        }
        OrderType::Market => ("01", "0".to_owned()),
        // Order types can grow. An unknown one is not sent.
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "this version of hoga-kis does not know this order type",
            ));
        }
    };
    Ok(Request::get(PATH, tr_id)
        .param("CANO", number)
        .param("ACNT_PRDT_CD", product)
        .param("PDNO", symbol.code())
        .param("ORD_UNPR", price)
        .param("ORD_DVSN", division)
        .param("CMA_EVLU_AMT_ICLD_YN", "N")
        .param("OVRS_ICLD_YN", "N"))
}

#[derive(Deserialize)]
struct Wire<'a> {
    #[serde(borrow)]
    output: Option<Object<Output<'a>>>,
}

#[derive(Deserialize)]
struct Output<'a> {
    #[serde(borrow)]
    ord_psbl_cash: Option<Text<'a>>,
    #[serde(borrow)]
    psbl_qty_calc_unpr: Option<Text<'a>>,
    #[serde(borrow)]
    nrcvb_buy_amt: Option<Text<'a>>,
    #[serde(borrow)]
    nrcvb_buy_qty: Option<Text<'a>>,
    #[serde(borrow)]
    max_buy_amt: Option<Text<'a>>,
    #[serde(borrow)]
    max_buy_qty: Option<Text<'a>>,
}

impl Wire<'_> {
    fn into_buying_power(self, symbol: Symbol) -> Result<BuyingPower> {
        let Some(Object::Present(output)) = self.output else {
            return Err(Error::new(
                ErrorKind::Decode,
                "buying power response: the `output` object is missing",
            ));
        };
        let unit_price: Price = field("psbl_qty_calc_unpr", &output.psbl_qty_calc_unpr)?;
        // A symbol KIS does not know also gets a success response, with the price and the
        // quantities at 0 (KIS-POWER-6).
        if unit_price.as_decimal().is_zero() {
            return Err(Error::new(ErrorKind::NotFound, "no such symbol"));
        }
        Ok(
            BuyingPower::new(symbol, field("nrcvb_buy_amt", &output.nrcvb_buy_amt)?)
                .with_cash(field("ord_psbl_cash", &output.ord_psbl_cash)?)
                .with_quantity(field("nrcvb_buy_qty", &output.nrcvb_buy_qty)?)
                .with_unit_price(unit_price)
                .with_margin_amount(field("max_buy_amt", &output.max_buy_amt)?)
                .with_margin_quantity(field("max_buy_qty", &output.max_buy_qty)?),
        )
    }
}

/// Parses one field into a decimal type. The error carries only the field's name.
fn field<T: FromStr>(name: &'static str, value: &Option<Text<'_>>) -> Result<T> {
    value
        .as_ref()
        .and_then(Text::as_str)
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Decode,
                format!("buying power response: field `{name}` is missing or unreadable"),
            )
        })
}

#[cfg(test)]
mod tests;
