//! The positions of an account and what can be sold (`docs/spec/toss-portfolio.md`).
//!
//! A test named `toss_portfolio_N` refers to requirement `TOSS-PORTFOLIO-N` of the spec.

use hoga_core::{Balance, LiveMode, Portfolio, Position, Quantity, Result, Symbol};
use serde::Deserialize;
use serde_json::Value;

use crate::account::TossAccount;
use crate::http::{ApiGroup, Path, Request};
use crate::wire::{Fields, korean_code};

const HOLDINGS_PATH: &str = "/api/v1/holdings";
const SELLABLE_PATH: &str = "/api/v1/sellable-quantity";
const HOLDINGS: Fields = Fields("holdings");
const SELLABLE: Fields = Fields("sellable quantity");

impl<M: LiveMode> TossAccount<M> {
    /// The Korean stock positions of the account and their totals.
    ///
    /// Positions on other markets are left out, and the totals are the sums Toss Securities
    /// gives for Korean positions in won, so the two agree.
    ///
    /// What Toss Securities does not give is `None`: the deposit, the total assets, the
    /// settled deposit and the net assets of the [`Balance`], and
    /// [`Position::orderable_quantity`]. Ask [`buying_power`](Self::buying_power) for the
    /// cash that can be spent and [`sellable_quantity`](Self::sellable_quantity) for what
    /// can be sold. Profit and loss are before selling costs.
    ///
    /// ```no_run
    /// use hoga_toss::{AccountSeq, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let account = toss.account(AccountSeq::new(1)?);
    /// let portfolio = account.portfolio().await?;
    /// println!("valued at {}", portfolio.balance.valuation);
    /// for position in &portfolio.positions {
    ///     println!("{} x {}", position.name, position.quantity);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::NotFound`](hoga_core::ErrorKind::NotFound): the sequence is not an
    ///   account of this client.
    /// - [`ErrorKind::Decode`](hoga_core::ErrorKind::Decode): the response does not have the
    ///   expected shape. The error names the field and holds no value.
    /// - Any other reason a request failed. Transport failures and rate limits are reported
    ///   after the configured policy has retried.
    pub async fn portfolio(&self) -> Result<Portfolio> {
        let request = Request::get(Path::fixed(HOLDINGS_PATH), ApiGroup::Asset, Vec::new());
        let raw = self.query(request).await?;
        let wire = raw.result::<WireHoldings>()?;

        let balance = Balance::new(
            HOLDINGS.amount(
                "totalPurchaseAmount.krw",
                at(wire.total_purchase_amount.as_ref(), &["krw"]),
            )?,
            HOLDINGS.amount(
                "marketValue.amount.krw",
                at(wire.market_value.as_ref(), &["amount", "krw"]),
            )?,
            HOLDINGS.amount(
                "profitLoss.amount.krw",
                at(wire.profit_loss.as_ref(), &["amount", "krw"]),
            )?,
        );
        let mut positions = Vec::new();
        for item in &wire.items {
            if let Some(position) = item.read()? {
                positions.push(position);
            }
        }
        Ok(Portfolio::new(balance, positions))
    }

    /// How many shares of a symbol the account can sell now.
    ///
    /// ```no_run
    /// use hoga_toss::{AccountSeq, Symbol, Toss};
    ///
    /// # async fn example(toss: &Toss) -> hoga_toss::Result<()> {
    /// let account = toss.account(AccountSeq::new(1)?);
    /// let sellable = account.sellable_quantity(Symbol::kr("005930")?).await?;
    /// println!("{sellable} shares can be sold");
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::Unsupported`](hoga_core::ErrorKind::Unsupported): the symbol is not on
    ///   the Korean market. No request is sent.
    /// - [`ErrorKind::Decode`](hoga_core::ErrorKind::Decode): the response does not have the
    ///   expected shape.
    /// - Any other reason a request failed.
    pub async fn sellable_quantity(&self, symbol: Symbol) -> Result<Quantity> {
        let code = korean_code(&symbol)?;
        let request = Request::get(
            Path::fixed(SELLABLE_PATH),
            ApiGroup::OrderInfo,
            vec![("symbol", code.to_owned())],
        );
        let raw = self.query(request).await?;
        let wire = raw.result::<WireSellable>()?;
        SELLABLE.shares("sellableQuantity", wire.sellable_quantity.as_ref())
    }
}

/// Walks down the keys of an object.
fn at<'a>(value: Option<&'a Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().try_fold(value?, |value, key| value.get(key))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireHoldings {
    #[serde(default)]
    total_purchase_amount: Option<Value>,
    #[serde(default)]
    market_value: Option<Value>,
    #[serde(default)]
    profit_loss: Option<Value>,
    items: Vec<WireItem>,
}

/// One position, read leniently so that a wrong value is reported by field.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireItem {
    #[serde(default)]
    symbol: Option<Value>,
    #[serde(default)]
    name: Option<Value>,
    #[serde(default)]
    market_country: Option<Value>,
    #[serde(default)]
    currency: Option<Value>,
    #[serde(default)]
    quantity: Option<Value>,
    #[serde(default)]
    last_price: Option<Value>,
    #[serde(default)]
    average_purchase_price: Option<Value>,
    #[serde(default)]
    market_value: Option<Value>,
    #[serde(default)]
    profit_loss: Option<Value>,
}

impl WireItem {
    /// The position, or `None` for one that is not on the Korean market (TOSS-PORTFOLIO-3,
    /// 10).
    fn read(&self) -> Result<Option<Position>> {
        match self.market_country.as_ref().and_then(Value::as_str) {
            Some("KR") => {}
            Some(_) => return Ok(None),
            None => return Err(HOLDINGS.unreadable("marketCountry")),
        }
        HOLDINGS.expect_won(self.currency.as_ref())?;
        let symbol = self
            .symbol
            .as_ref()
            .and_then(Value::as_str)
            .and_then(|code| Symbol::kr(code).ok())
            .ok_or_else(|| HOLDINGS.unreadable("symbol"))?;
        let name = self
            .name
            .as_ref()
            .and_then(Value::as_str)
            .ok_or_else(|| HOLDINGS.unreadable("name"))?
            .trim()
            .to_owned();
        let market_value = self.market_value.as_ref();
        let profit_loss = self.profit_loss.as_ref();
        Ok(Some(Position::new(
            symbol,
            name,
            HOLDINGS.shares("quantity", self.quantity.as_ref())?,
            HOLDINGS.price("averagePurchasePrice", self.average_purchase_price.as_ref())?,
            HOLDINGS.amount(
                "marketValue.purchaseAmount",
                at(market_value, &["purchaseAmount"]),
            )?,
            HOLDINGS.price("lastPrice", self.last_price.as_ref())?,
            HOLDINGS.amount("marketValue.amount", at(market_value, &["amount"]))?,
            HOLDINGS.amount("profitLoss.amount", at(profit_loss, &["amount"]))?,
            HOLDINGS.ratio("profitLoss.rate", at(profit_loss, &["rate"]))?,
        )))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireSellable {
    #[serde(default)]
    sellable_quantity: Option<Value>,
}

#[cfg(test)]
mod tests;
