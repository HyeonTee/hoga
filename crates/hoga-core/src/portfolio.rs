//! What an account holds and what it can buy, in the same shape whatever the broker (the
//! `core-portfolio` spec).
//!
//! A broker crate builds these values with `new`, which takes what every broker supplies, and
//! adds what only some brokers supply with the `with_*` methods. A field that is `None` means
//! the broker does not give that value, not that the value is zero.
//!
//! None of these values holds an account number, so all of them can be serialized (ADR-0011).

use crate::{Amount, Percent, Price, Quantity, Symbol};

#[cfg(test)]
mod tests;

/// The balance and positions of one account.
///
/// A broker may need more than one request to fill this, so a fill that happens in between can
/// make the parts disagree. The broker crate's documentation of the query says when.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Portfolio {
    /// Cash and valuation.
    pub balance: Balance,
    /// The positions, in the order the broker gave them. A broker may include a symbol sold
    /// out during the day with a quantity of 0.
    pub positions: Vec<Position>,
}

impl Portfolio {
    /// Creates a portfolio. The arguments are in the order of the fields.
    #[must_use]
    pub const fn new(balance: Balance, positions: Vec<Position>) -> Self {
        Self { balance, positions }
    }
}

/// The cash and valuation of an account.
///
/// The values are exactly what the broker sent. hoga does not check how the fields relate to
/// one another.
///
/// Brokers do not define every total the same way: one takes off the fees and the tax that
/// selling the positions would cost, another does not. The broker crate's documentation of the
/// query says which. Do not compare these totals across brokers to the last won.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Balance {
    /// Deposit. `None` when the broker's balance does not carry it.
    pub deposit: Option<Amount>,
    /// Total purchase amount of the positions.
    pub purchase_amount: Amount,
    /// Total valuation of the positions.
    pub valuation: Amount,
    /// Total unrealized profit and loss of the positions. Negative for a loss. Whether selling
    /// costs are taken off depends on the broker.
    pub profit_loss: Amount,
    /// What the account is worth: cash and positions valued together. Whether selling costs
    /// are taken off depends on the broker. `None` when the broker's balance does not carry
    /// it.
    pub total_assets: Option<Amount>,
    /// The deposit as it will be once today's trades are settled. `None` when the broker's
    /// balance does not carry it.
    pub settled_deposit: Option<Amount>,
    /// Net assets. `None` when the broker's balance does not carry it.
    pub net_assets: Option<Amount>,
}

impl Balance {
    /// Creates a balance from what every broker supplies. The arguments are in the order of
    /// the fields.
    #[must_use]
    pub const fn new(purchase_amount: Amount, valuation: Amount, profit_loss: Amount) -> Self {
        Self {
            deposit: None,
            purchase_amount,
            valuation,
            profit_loss,
            total_assets: None,
            settled_deposit: None,
            net_assets: None,
        }
    }

    /// Sets the deposit.
    #[must_use]
    pub const fn with_deposit(mut self, deposit: Amount) -> Self {
        self.deposit = Some(deposit);
        self
    }

    /// Sets what the account is worth.
    #[must_use]
    pub const fn with_total_assets(mut self, total_assets: Amount) -> Self {
        self.total_assets = Some(total_assets);
        self
    }

    /// Sets the deposit as it will be once today's trades are settled.
    #[must_use]
    pub const fn with_settled_deposit(mut self, settled_deposit: Amount) -> Self {
        self.settled_deposit = Some(settled_deposit);
        self
    }

    /// Sets the net assets.
    #[must_use]
    pub const fn with_net_assets(mut self, net_assets: Amount) -> Self {
        self.net_assets = Some(net_assets);
        self
    }
}

/// One position.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Position {
    /// The symbol.
    pub symbol: Symbol,
    /// The symbol's name.
    pub name: String,
    /// The quantity held.
    pub quantity: Quantity,
    /// The quantity that can be ordered (sold) now. `None` when the broker's positions do not
    /// carry it.
    pub orderable_quantity: Option<Quantity>,
    /// The average purchase price.
    pub average_price: Price,
    /// The purchase amount.
    pub purchase_amount: Amount,
    /// The last price.
    pub price: Price,
    /// The valuation.
    pub valuation: Amount,
    /// The unrealized profit and loss. Negative for a loss. Whether selling costs are taken
    /// off depends on the broker.
    pub profit_loss: Amount,
    /// The unrealized profit and loss rate. `3.91` means 3.91%.
    pub profit_loss_rate: Percent,
}

impl Position {
    /// Creates a position from what every broker supplies. The arguments are in the order of
    /// the fields.
    #[expect(
        clippy::too_many_arguments,
        reason = "one argument per required field; a broker crate calls this in one place"
    )]
    #[must_use]
    pub const fn new(
        symbol: Symbol,
        name: String,
        quantity: Quantity,
        average_price: Price,
        purchase_amount: Amount,
        price: Price,
        valuation: Amount,
        profit_loss: Amount,
        profit_loss_rate: Percent,
    ) -> Self {
        Self {
            symbol,
            name,
            quantity,
            orderable_quantity: None,
            average_price,
            purchase_amount,
            price,
            valuation,
            profit_loss,
            profit_loss_rate,
        }
    }

    /// Sets the quantity that can be ordered now.
    #[must_use]
    pub const fn with_orderable_quantity(mut self, orderable_quantity: Quantity) -> Self {
        self.orderable_quantity = Some(orderable_quantity);
        self
    }
}

/// How much of a symbol an account can buy now.
///
/// The values are what the broker sent. `amount` and `quantity` use only the money the account
/// has. `margin_amount` and `margin_quantity` are larger because they also use margin buying
/// (미수): the part not covered by cash must be paid by the settlement date, or the broker sells
/// the shares. Use them only if that is what you mean to do.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct BuyingPower {
    /// The symbol that was asked about.
    pub symbol: Symbol,
    /// The cash that can be used for orders. `None` when the broker's answer does not carry
    /// it.
    pub cash: Option<Amount>,
    /// The amount that can be bought without margin buying.
    pub amount: Amount,
    /// The quantity that can be bought without margin buying, at `unit_price`. `None` when
    /// the broker's answer does not carry it; hoga does not work it out from the amount.
    pub quantity: Option<Quantity>,
    /// The price per share the quantities were worked out with. For a limit order it is the
    /// price asked about. For a market order it is the upper price limit, so the quantity is
    /// what can be bought in the worst case. `None` when the broker gives no quantities.
    pub unit_price: Option<Price>,
    /// The largest amount that can be bought with margin buying. `None` when the broker's
    /// answer does not carry it.
    pub margin_amount: Option<Amount>,
    /// The largest quantity that can be bought with margin buying, at `unit_price`. `None`
    /// when the broker's answer does not carry it.
    pub margin_quantity: Option<Quantity>,
}

impl BuyingPower {
    /// Creates a buying power from what every broker supplies: the symbol asked about and the
    /// amount that can be bought without margin buying.
    #[must_use]
    pub const fn new(symbol: Symbol, amount: Amount) -> Self {
        Self {
            symbol,
            cash: None,
            amount,
            quantity: None,
            unit_price: None,
            margin_amount: None,
            margin_quantity: None,
        }
    }

    /// Sets the cash that can be used for orders.
    #[must_use]
    pub const fn with_cash(mut self, cash: Amount) -> Self {
        self.cash = Some(cash);
        self
    }

    /// Sets the quantity that can be bought without margin buying.
    #[must_use]
    pub const fn with_quantity(mut self, quantity: Quantity) -> Self {
        self.quantity = Some(quantity);
        self
    }

    /// Sets the price per share the quantities were worked out with.
    #[must_use]
    pub const fn with_unit_price(mut self, unit_price: Price) -> Self {
        self.unit_price = Some(unit_price);
        self
    }

    /// Sets the largest amount that can be bought with margin buying.
    #[must_use]
    pub const fn with_margin_amount(mut self, margin_amount: Amount) -> Self {
        self.margin_amount = Some(margin_amount);
        self
    }

    /// Sets the largest quantity that can be bought with margin buying.
    #[must_use]
    pub const fn with_margin_quantity(mut self, margin_quantity: Quantity) -> Self {
        self.margin_quantity = Some(margin_quantity);
        self
    }
}
