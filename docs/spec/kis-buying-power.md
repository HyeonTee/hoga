# KIS buying power

- Status: Draft
- Related ADRs: ADR-0002, ADR-0005, ADR-0010, ADR-0011
- Related specs: [core-types](core-types.md), [kis-http](kis-http.md), [kis-client](kis-client.md), [kis-order](kis-order.md), [kis-portfolio](kis-portfolio.md)
- Broker facts: "Buying power query" in [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-POWER-1~8 |
| Not implemented | Selling power (the orderable quantity of a position is in [kis-portfolio](kis-portfolio.md)), the amounts that include CMA or overseas balances |

## Scope

Covers:

- Querying how much of one domestic stock an account at Korea Investment & Securities (KIS) can buy with a limit order at a given price or with a market order

Does not cover:

- Checking an order against the answer. hoga does not refuse an order that is larger than the buying power; KIS does.
- The quantity that can be sold. It is `Position::orderable_quantity`.
- Overseas stocks, derivatives, and the query variants that include CMA or overseas balances.

`BuyingPower` is the common type of `hoga-core` ([core-portfolio](core-portfolio.md)), which `hoga-kis` re-exports (ADR-0002).

## Public API

```rust
impl<M: Mode> KisAccount<M> {
    pub async fn buying_power(&self, symbol: Symbol, order_type: OrderType) -> Result<BuyingPower>;
}

// Defined in hoga-core (core-portfolio) and re-exported.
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
```

The call takes a symbol and an `OrderType` rather than an `Order`, so that an input with no meaning here, such as a sell order or an order quantity, cannot be written.

A field that is an `Option` in the common type only because another broker does not give it is always `Some` here, unless a requirement below says otherwise.

## Requirements

- **KIS-POWER-1**: `buying_power()` exists on the account ([kis-account](kis-account.md)) of a client of every mode. It is a query: it never places an order.
- **KIS-POWER-2**: A limit price of 0 returns an `InvalidRequest` error without sending anything; a symbol that is not on the Korean market returns `Unsupported` the same way. KIS answers a limit price of 0 with a quantity at a price of its own choosing, which would mislead. The account number was checked when the handle was made (KIS-ACCOUNT-2).
- **KIS-POWER-3**: The request is `GET /uapi/domestic-stock/v1/trading/inquire-psbl-order` with the `tr_id` `VTTC8908R` on a paper client and `TTTC8908R` on a live one. The query is `CANO`, `ACNT_PRDT_CD`, `PDNO` (the symbol code), `ORD_UNPR`, `ORD_DVSN`, `CMA_EVLU_AMT_ICLD_YN` (`N`) and `OVRS_ICLD_YN` (`N`). A limit order sends `ORD_DVSN` `00` and its price without trailing zeros; a market order sends `01` and a price of `0`.
- **KIS-POWER-4**: The request is a query in the sense of [kis-http](kis-http.md): it is retried by the configured policy and passes through the rate limiter.
- **KIS-POWER-5**: The answer is read from the `output` object.

  | `BuyingPower` | Field |
  |---|---|
  | `cash` | `ord_psbl_cash` |
  | `amount` | `nrcvb_buy_amt` |
  | `quantity` | `nrcvb_buy_qty` |
  | `unit_price` | `psbl_qty_calc_unpr` |
  | `margin_amount` | `max_buy_amt` |
  | `margin_quantity` | `max_buy_qty` |

  `symbol` is the symbol asked about. A missing `output`, or a field that is missing or is not a number, is a `Decode` error that names the field and not its value. The values are passed on as sent; hoga does not check how they relate.
- **KIS-POWER-6**: KIS answers a symbol it does not know with success and a `psbl_qty_calc_unpr` of 0. That is a `NotFound` error.
- **KIS-POWER-7**: The account number does not appear in `tracing` or errors (ADR-0011).
- **KIS-POWER-8**: `BuyingPower` is `Clone`, `Debug`, `PartialEq`, `Eq` and `#[non_exhaustive]`. The future is `Send`, and dropping it midway leaves the client usable.

## Errors

| Situation | Classification |
|---|---|
| Account number not 10 digits; limit price 0; account KIS does not accept | `InvalidRequest` |
| Symbol not on the Korean market | `Unsupported` |
| Symbol KIS does not know | `NotFound` |
| Response without the expected shape | `Decode` |

## Edge cases

- **Market orders**: KIS works the quantity out at the upper price limit, so `quantity` is what can be bought in the worst case, and `unit_price` shows that price.
- **Margin buying**: `margin_amount` and `margin_quantity` were about five times the plain values on the paper account. They are kept under names of their own so that they are not used by accident.
- **`amount` and `cash`**: `amount` was slightly larger than `cash` on the paper account, and differed slightly between a stock and an ETF. hoga passes both on without interpreting them.

## Verification

A fake server in the tests returns the response measured on the paper server, reduced to its shape. Against the real paper server, the `buying_power` example is used.

## Open questions

- The response outside market hours and for a halted symbol.
- Whether the live server answers with the same fields.
