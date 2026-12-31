//! The amount an account can buy with (`docs/spec/toss-buying-power.md`).
//!
//! A test named `toss_buying_N` refers to requirement `TOSS-BUYING-N` of the spec.

use hoga_core::{BuyingPower, Error, ErrorKind, LiveMode, OrderType, Result, Symbol};
use serde::Deserialize;
use serde_json::Value;

use crate::account::TossAccount;
use crate::http::{ApiGroup, Path, Request};
use crate::wire::{Fields, korean_code};

const PATH: &str = "/api/v1/buying-power";
const FIELDS: Fields = Fields("buying power");

impl<M: LiveMode> TossAccount<M> {
    /// The amount of won the account can buy with, without margin.
    ///
    /// Toss Securities answers with one figure for the account. It is not worked out for the
    /// symbol or the price: the arguments are those every broker takes, they are checked,
    /// and the symbol comes back in the result. [`BuyingPower::amount`] is that figure;
    /// `cash`, `quantity`, `unit_price`, `margin_amount` and `margin_quantity` are `None`.
    /// hoga does not divide the amount by a price to make up a quantity, because fees and
    /// the tick are the broker's to apply.
    ///
    /// The figure is not a guarantee: an order can still be refused for lack of buying
    /// power.
    ///
    /// ```no_run
    /// use hoga_toss::{AccountSeq, OrderType, Symbol, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let account = toss.account(AccountSeq::new(1)?);
    /// let power = account
    ///     .buying_power(Symbol::kr("005930")?, OrderType::Market)
    ///     .await?;
    /// println!("can buy for {} won", power.amount);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`]: the symbol is not on the Korean market, or the order
    ///   type is one this version does not know. No request is sent.
    /// - [`ErrorKind::InvalidRequest`]: the limit price is 0. No request is sent.
    /// - [`ErrorKind::Decode`]: the response does not have the expected shape.
    /// - Any other reason a request failed.
    pub async fn buying_power(&self, symbol: Symbol, order_type: OrderType) -> Result<BuyingPower> {
        korean_code(&symbol)?;
        // A `#[non_exhaustive]` enum from another crate, so the `_` arm is required.
        match order_type {
            OrderType::Limit(price) if price.as_decimal().is_zero() => {
                return Err(Error::new(
                    ErrorKind::InvalidRequest,
                    "the limit price must be greater than 0",
                ));
            }
            OrderType::Limit(_) | OrderType::Market => {}
            _ => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "this version of hoga-toss does not know the order type",
                ));
            }
        }
        let request = Request::get(
            Path::fixed(PATH),
            ApiGroup::OrderInfo,
            vec![("currency", "KRW".to_owned())],
        );
        let raw = self.query(request).await?;
        let wire = raw.result::<Wire>()?;
        FIELDS.expect_won(wire.currency.as_ref())?;
        let amount = FIELDS.amount("cashBuyingPower", wire.cash_buying_power.as_ref())?;
        let figure = amount.as_decimal();
        if figure.is_sign_negative() && !figure.is_zero() || !figure.is_integer() {
            return Err(FIELDS.unreadable("cashBuyingPower"));
        }
        Ok(BuyingPower::new(symbol, amount))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Wire {
    #[serde(default)]
    currency: Option<Value>,
    #[serde(default)]
    cash_buying_power: Option<Value>,
}

#[cfg(test)]
mod tests;
