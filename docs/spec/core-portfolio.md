# Common account types

- Status: Implemented
- Related ADRs: ADR-0002, ADR-0005, ADR-0011
- Related specs: [core-types](core-types.md), [core-market](core-market.md)

## Scope

Covers the types that say what an account holds and what it can buy, in the same shape whatever the broker: `Portfolio`, `Balance`, `Position` and `BuyingPower`. They are defined in `hoga-core`, and every broker crate re-exports them.

How each broker fills them (which response field becomes which value, how many requests it takes) is covered by that broker's spec for the query. Order types are not covered here.

The types follow the rules for a common type in [core-market](core-market.md).

## Public API

```rust
#[non_exhaustive]
pub struct Portfolio {
    pub balance: Balance,
    pub positions: Vec<Position>,        // in the order the broker gave them
}

impl Portfolio {
    pub const fn new(balance: Balance, positions: Vec<Position>) -> Self;
}

#[non_exhaustive]
pub struct Balance {
    pub deposit: Option<Amount>,
    pub purchase_amount: Amount,
    pub valuation: Amount,
    pub profit_loss: Amount,
    pub total_assets: Option<Amount>,
    pub settled_deposit: Option<Amount>,
    pub net_assets: Option<Amount>,
}

impl Balance {
    pub const fn new(purchase_amount, valuation, profit_loss) -> Self;
    pub const fn with_deposit(self, deposit: Amount) -> Self;
    pub const fn with_total_assets(self, total_assets: Amount) -> Self;
    pub const fn with_settled_deposit(self, settled_deposit: Amount) -> Self;
    pub const fn with_net_assets(self, net_assets: Amount) -> Self;
}

#[non_exhaustive]
pub struct Position {
    pub symbol: Symbol,
    pub name: String,
    pub quantity: Quantity,
    pub orderable_quantity: Option<Quantity>,
    pub average_price: Price,
    pub purchase_amount: Amount,
    pub price: Price,
    pub valuation: Amount,
    pub profit_loss: Amount,
    pub profit_loss_rate: Percent,
}

impl Position {
    pub const fn new(symbol, name, quantity, average_price, purchase_amount, price,
                     valuation, profit_loss, profit_loss_rate) -> Self;
    pub const fn with_orderable_quantity(self, orderable_quantity: Quantity) -> Self;
}

#[non_exhaustive]
pub struct BuyingPower {
    pub symbol: Symbol,
    pub cash: Option<Amount>,
    pub amount: Amount,
    pub quantity: Option<Quantity>,
    pub unit_price: Option<Price>,
    pub margin_amount: Option<Amount>,
    pub margin_quantity: Option<Quantity>,
}

impl BuyingPower {
    pub const fn new(symbol, amount) -> Self;
    // One `with_<field>` for each optional field: with_cash, with_quantity, with_unit_price,
    // with_margin_amount, with_margin_quantity.
}
```

None of these types holds an account number. The account a query acts on is known to the caller: it is the argument of the call, or the account of the key.

## Requirements

- **CORE-PORTFOLIO-1**: `Balance::new` puts each argument in the field of the same position, `with_deposit` and `with_total_assets` set the fields of their names, and a `Balance` serializes as a map of its field names in declaration order.
- **CORE-PORTFOLIO-2**: `Balance::settled_deposit` and `Balance::net_assets` are `None` after `new` and are set by `with_settled_deposit` and `with_net_assets`. `None` serializes as `null`.
- **CORE-PORTFOLIO-3**: `Position::new` puts each argument in the field of the same position, `with_orderable_quantity` sets the quantity that can be ordered, and a `Position` serializes as a map of its field names in declaration order.
- **CORE-PORTFOLIO-4**: `Portfolio::new` puts each argument in the field of the same position. `positions` keep the order they were given in.
- **CORE-PORTFOLIO-5**: `BuyingPower::new` takes the symbol and the amount that can be bought without margin buying, each `with_<field>` sets the field of its name, and a `BuyingPower` serializes as a map of its field names in declaration order.
- **CORE-PORTFOLIO-7**: `Balance::deposit` and `total_assets`, `Position::orderable_quantity`, and every field of a `BuyingPower` but the symbol and the amount are `None` until set, because not every broker gives them (ADR-0022). `None` serializes as `null`.
- **CORE-PORTFOLIO-6**: Every type here is `Clone`, `Debug`, `PartialEq`, `Eq` and `Serialize`, and is `Send` and `Sync`. They hold no account number, so serializing one cannot leak it (ADR-0011).

## Edge cases

- **Totals defined differently**: Korea Investment & Securities (KIS) gives `profit_loss` and `total_assets` before the costs of selling; Kiwoom Securities gives them after the fees and the tax a sale would cost. Each shares one field because both answer the same question, and the documentation of the field says that the definition is the broker's ([kis-portfolio](kis-portfolio.md), [kiwoom-portfolio](kiwoom-portfolio.md)).
- **Values one broker lacks**: KIS sends net assets and no deposit after settlement; Kiwoom Securities sends the deposit after settlement and no net assets.
- **A position with a quantity of 0**: KIS keeps showing a symbol sold out that day. The common type passes it on; filtering is the caller's choice.
- **Values of the same type**: a `Balance` holds up to seven amounts. The tests give each a different value, so two set under the wrong name fail CORE-PORTFOLIO-1.
- **A broker that gives one cash figure**: Toss Securities answers the buying power with one amount and its holdings carry no orderable quantity. The other fields are `None` ([toss-buying-power](toss-buying-power.md), [toss-portfolio](toss-portfolio.md)).

## Verification

Each requirement is checked by a test named `core_portfolio_N_…` in `crates/hoga-core/src/portfolio/tests.rs`.
