//! Buying power query (`docs/spec/kis-buying-power.md`).

use std::str::FromStr;

use hoga_core::{
    AccountId, Amount, Error, ErrorKind, Market, Mode, Price, Quantity, Result, Symbol,
};
use serde::Deserialize;

use crate::client::Kis;
use crate::environment::Site;
use crate::http::{Query, Request};
use crate::order::{OrderType, plain};
use crate::portfolio::split;
use crate::wire::{Object, Text};

const PATH: &str = "/uapi/domestic-stock/v1/trading/inquire-psbl-order";

/// How much of a symbol an account can buy now.
///
/// The values are exactly what Korea Investment & Securities (KIS) sent. `amount` and `quantity`
/// use only the money the account has. `margin_amount` and `margin_quantity` are larger because
/// they also use margin buying (미수): the part not covered by cash must be paid by the
/// settlement date, or KIS sells the shares. Use them only if that is what you mean to do.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct BuyingPower {
    /// The symbol that was asked about.
    pub symbol: Symbol,
    /// The cash that can be used for orders.
    pub cash: Amount,
    /// The amount that can be bought without margin buying.
    pub amount: Amount,
    /// The quantity that can be bought without margin buying, at `unit_price`.
    pub quantity: Quantity,
    /// The price per share the quantities were worked out with. For a limit order it is the
    /// price asked about. For a market order KIS uses the upper price limit, so the quantity
    /// is what can be bought in the worst case.
    pub unit_price: Price,
    /// The largest amount that can be bought with margin buying.
    pub margin_amount: Amount,
    /// The largest quantity that can be bought with margin buying, at `unit_price`.
    pub margin_quantity: Quantity,
}

impl<M: Mode> Kis<M> {
    /// Queries how much of a symbol an account can buy with an order of the given type.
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
    /// let account = AccountId::new("12345678-01")?;
    /// let power = kis
    ///     .buying_power(&account, Symbol::kr("005930")?, OrderType::Market)
    ///     .await?;
    /// println!("can buy {} shares at up to {}", power.quantity, power.unit_price);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`]: the account number is not 10 digits or the limit price
    ///   is 0 (no request is sent), or KIS does not accept the account number.
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market (no request is
    ///   sent).
    /// - [`ErrorKind::NotFound`]: KIS does not know the symbol.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape.
    /// - Any other reason the request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn buying_power(
        &self,
        account: &AccountId,
        symbol: Symbol,
        order_type: OrderType,
    ) -> Result<BuyingPower> {
        let tr_id = tr_id(Site::of::<M::Environment>());
        let request = request(tr_id, account, symbol, order_type)?;
        let raw = self.query(request).await?;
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
    account: &AccountId,
    symbol: Symbol,
    order_type: OrderType,
) -> Result<Request<Query>> {
    let (number, product) = split(account)?;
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
        Ok(BuyingPower {
            symbol,
            cash: field("ord_psbl_cash", &output.ord_psbl_cash)?,
            amount: field("nrcvb_buy_amt", &output.nrcvb_buy_amt)?,
            quantity: field("nrcvb_buy_qty", &output.nrcvb_buy_qty)?,
            unit_price,
            margin_amount: field("max_buy_amt", &output.max_buy_amt)?,
            margin_quantity: field("max_buy_qty", &output.max_buy_qty)?,
        })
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
