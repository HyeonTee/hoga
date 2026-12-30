# Kiwoom buying power

- Status: Draft
- Related ADRs: ADR-0002, ADR-0003, ADR-0005, ADR-0010, ADR-0011
- Related specs: [core-types](core-types.md), [kiwoom-http](kiwoom-http.md), [kiwoom-quote](kiwoom-quote.md), [kiwoom-account](kiwoom-account.md)
- Broker facts: "Buying power" in [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-POWER-1~10 |
| Not implemented | The values for the other margin rates, the margin rates themselves, reusable amounts |

The numbering follows [kis-buying-power](kis-buying-power.md): a requirement with the same number covers the same subject at both brokers. KIWOOM-POWER-9 and 10 have no counterpart there.

## Scope

Covers:

- How much of one domestic stock symbol the account of the key can buy now, with and without margin buying, at Kiwoom Securities

Does not cover:

- Checking an order against the answer. hoga does not refuse an order that is larger than the buying power; the broker does.
- The quantity that can be sold. It belongs to the position.
- The amounts and quantities at margin rates other than the applied one, which the response also carries.
- Overseas stocks, gold and credit orders.

`BuyingPower` is the common type of `hoga-core` ([core-portfolio](core-portfolio.md)), which `hoga-kiwoom` re-exports. Following ADR-0002, `OrderType` lives in `hoga-kiwoom` for now, with the same shape as that of `hoga-kis`.

## Public API

```rust
impl<M: Mode> Kiwoom<M> {
    pub async fn buying_power(&self, symbol: Symbol, order_type: OrderType) -> Result<BuyingPower>;
}

#[non_exhaustive]
pub enum OrderType { Limit(Price), Market }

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

There is no account argument: the key selects the account ([kiwoom-account](kiwoom-account.md)). The call takes a symbol and an `OrderType` rather than an order, so that an input with no meaning here, such as a sell order or an order quantity, cannot be written.

A field that is an `Option` in the common type only because another broker does not give it is always `Some` here, unless a requirement below says otherwise.

## Requirements

- **KIWOOM-POWER-1**: `buying_power()` exists on clients of every mode. It is a query: it never places an order. The future is `Send`, and dropping it midway leaves the client usable.
- **KIWOOM-POWER-2**: A limit price of 0 returns an `InvalidRequest` error without sending anything; a symbol that is not on the Korean market returns `Unsupported` the same way. Kiwoom answers a price of 0 with quantities of 0, which would read as "nothing can be bought".
- **KIWOOM-POWER-3**: The request is `POST /api/dostk/acnt` with the API ID `kt00011`. The body is a JSON object with `stk_cd` (the symbol code, without a venue suffix) and `uv` (the price per share, without trailing zeros after the decimal point). For a limit order `uv` is the limit price; for a market order it is the price of KIWOOM-POWER-9.
- **KIWOOM-POWER-4**: The request is a query in the sense of [kiwoom-http](kiwoom-http.md): it is retried by the configured policy and passes through the rate limiter.
- **KIWOOM-POWER-5**: The answer is read from the top level of the response.

  | `BuyingPower` | Field |
  |---|---|
  | `cash` | `ord_alowa` |
  | `amount` | `min_ord_alow_amt` |
  | `quantity` | `min_ord_alowq` |
  | `margin_amount` | `profa_Nord_alow_amt` of KIWOOM-POWER-10 |
  | `margin_quantity` | `profa_Nord_alowq` of KIWOOM-POWER-10 |

  `symbol` is the symbol asked about and `unit_price` is the price that was sent as `uv`. The numbers arrive padded with zeros on the left (`000009965000`). A field that is missing, is not a string, is not a number or carries a sign is a `Decode` error that names the field and not its value. No other field is read, and a missing or differently shaped one has no effect. The values are passed on as sent; hoga does not check how they relate.
- **KIWOOM-POWER-10**: The response carries an amount and a quantity for each margin rate (20, 30, 40, 50, 60 and 100 percent) and says in `aplc_rt` which rate applies to this symbol and account (`20%`). `margin_amount` and `margin_quantity` are the values of that rate. An `aplc_rt` that is missing or is not one of those six rates is a `Decode` error.
- **KIWOOM-POWER-6**: When Kiwoom rejects the request and the cause is not one hoga classifies (the error would be `Other`), hoga asks for the KRX quote of the symbol (KIWOOM-QUOTE-3). If that says the symbol does not exist (KIWOOM-QUOTE-14), the result is a `NotFound` error; otherwise, or if that request fails, the rejection is returned as it was. Kiwoom's paper server rejects an unknown symbol with a message that says only that the query failed. A rejection with a classified cause, a transport failure and a `Decode` error send no such request.
- **KIWOOM-POWER-9**: Kiwoom works a quantity out only for a price. For `OrderType::Market`, hoga first asks for the KRX quote of the symbol (KIWOOM-QUOTE-3) and sends its upper price limit as `uv`, so the quantity is what can be bought in the worst case. If the quote fails, that error is returned and the buying power request is not sent. An upper price limit of 0 is a `Decode` error.
- **KIWOOM-POWER-7**: hoga does not write the contents of the answer to `tracing` (ADR-0011). The request carries no account number.
- **KIWOOM-POWER-8**: `BuyingPower` is `Clone`, `Debug`, `PartialEq`, `Eq` and `#[non_exhaustive]`. `OrderType` adds `Copy` and `Hash` to those.

## Errors

| Situation | Classification |
|---|---|
| Limit price 0 | `InvalidRequest` |
| Symbol not on the Korean market | `Unsupported` |
| Symbol Kiwoom does not know | `NotFound` |
| Response without the expected shape | `Decode` |
| Anything else | Classification from [kiwoom-http](kiwoom-http.md) |

## Edge cases

- **Market orders**: `unit_price` shows the upper price limit the quantities were worked out with. That Kiwoom itself holds margin for a market order at the upper price limit has not been measured; hoga uses it because it is the worst case.
- **Two requests for a market order**: The quote and the buying power are read at slightly different times. The upper price limit does not change during a trading day.
- **Margin buying**: On the paper account, with a margin rate of 20%, `margin_amount` was five times the deposit. The values are kept under names of their own so that they are not used by accident.
- **`amount` and `cash`**: Both were 9,965,000 on a paper account with a deposit of 10,000,000: Kiwoom appears to set aside fees. hoga passes both on without interpreting them.
- **A margin rate of 100%**: `margin_amount` is then the value for 100%, which on the paper account was the deposit itself and slightly more than `amount`.
- **Prices off the tick size or beyond the price limits**: The paper server answered them like any other price (Measured 2026-12-22). The live server refused a limit price below the lower price limit (Measured 2026-12-26) and answered the others. hoga does not check the price: the refusal is an `Other` error that carries Kiwoom's code and message (KIWOOM-POWER-6).
- **Venue**: The query takes no venue. A code with a venue suffix (`005930_NX`) was rejected.

## Verification

A fake server in the tests returns the response measured on the paper server. Against the real paper server, the `buying_power` example is used.

## Open questions

- The response on the live server, where the rejection for an unknown symbol may differ.
- The response outside market hours, for a halted symbol, and with positions and unsettled trades in the account.
- Whether Kiwoom holds margin for a market order at the upper price limit.
- `kt00010`, the other buying power query, failed on the paper server for every input.
