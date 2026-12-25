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
    pub deposit: Amount,
    pub purchase_amount: Amount,
    pub valuation: Amount,
    pub profit_loss: Amount,
    pub total_assets: Amount,
    pub settled_deposit: Option<Amount>,
    pub net_assets: Option<Amount>,
}

impl Balance {
    pub const fn new(deposit, purchase_amount, valuation, profit_loss, total_assets) -> Self;
    pub const fn with_settled_deposit(self, settled_deposit: Amount) -> Self;
    pub const fn with_net_assets(self, net_assets: Amount) -> Self;
}

#[non_exhaustive]
pub struct Position {
    pub symbol: Symbol,
    pub name: String,
    pub quantity: Quantity,
    pub orderable_quantity: Quantity,
    pub average_price: Price,
    pub purchase_amount: Amount,
    pub price: Price,
    pub valuation: Amount,
    pub profit_loss: Amount,
    pub profit_loss_rate: Percent,
}

impl Position {
    pub const fn new(symbol, name, quantity, orderable_quantity, average_price,
                     purchase_amount, price, valuation, profit_loss, profit_loss_rate) -> Self;
}

#[non_exhaustive]
pub struct BuyingPower {
    pub symbol: Symbol,
    pub cash: Amount,
    pub amount: Amount,
    pub quantity: Quantity,
    pub unit_price: Price,
    pub margin_amount: Amount,
    pub margin_quantity: Quantity,
}

impl BuyingPower {
    pub const fn new(symbol, cash, amount, quantity, unit_price, margin_amount,
                     margin_quantity) -> Self;
}
```

None of these types holds an account number. The account a query acts on is known to the caller: it is the argument of the call, or the account of the key.

## Requirements

- **CORE-PORTFOLIO-1**: `Balance::new` puts each argument in the field of the same position, and a `Balance` serializes as a map of its field names in declaration order.
- **CORE-PORTFOLIO-2**: `Balance::settled_deposit` and `Balance::net_assets` are `None` after `new` and are set by `with_settled_deposit` and `with_net_assets`. `None` serializes as `null`.
- **CORE-PORTFOLIO-3**: `Position::new` puts each argument in the field of the same position, and a `Position` serializes as a map of its field names in declaration order.
- **CORE-PORTFOLIO-4**: `Portfolio::new` puts each argument in the field of the same position. `positions` keep the order they were given in.
- **CORE-PORTFOLIO-5**: `BuyingPower::new` puts each argument in the field of the same position, and a `BuyingPower` serializes as a map of its field names in declaration order.
- **CORE-PORTFOLIO-6**: Every type here is `Clone`, `Debug`, `PartialEq`, `Eq` and `Serialize`, and is `Send` and `Sync`. They hold no account number, so serializing one cannot leak it (ADR-0011).

## Edge cases

- **Totals defined differently**: Korea Investment & Securities (KIS) gives `profit_loss` and `total_assets` before the costs of selling; Kiwoom Securities gives them after the fees and the tax a sale would cost. Each shares one field because both answer the same question, and the documentation of the field says that the definition is the broker's ([kis-portfolio](kis-portfolio.md), [kiwoom-portfolio](kiwoom-portfolio.md)).
- **Values one broker lacks**: KIS sends net assets and no deposit after settlement; Kiwoom Securities sends the deposit after settlement and no net assets.
- **A position with a quantity of 0**: KIS keeps showing a symbol sold out that day. The common type passes it on; filtering is the caller's choice.
- **Arguments of the same type**: `Balance::new` takes five amounts in a row. The tests give every argument a different value, so two written in the wrong order fail CORE-PORTFOLIO-1.

## Verification

Each requirement is checked by a test named `core_portfolio_N_…` in `crates/hoga-core/src/portfolio/tests.rs`.
