# Toss buying power

- Status: Draft
- Related ADRs: ADR-0003, ADR-0005, ADR-0010, ADR-0011, ADR-0022
- Related specs: [core-portfolio](core-portfolio.md), [toss-account](toss-account.md), [toss-http](toss-http.md)
- Broker facts: [docs/brokers/toss.md](../brokers/toss.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | TOSS-BUYING-1~8 |
| Not implemented | TOSS-BUYING-9 |

The numbering is this spec's own.

## Scope

Covers the amount of won an account can buy with. Toss Securities answers with one figure, the cash-based buying power without margin; it is not worked out for a symbol or a price. Dollars are not covered (ADR-0022).

## Public API

```rust
impl<M: LiveMode> TossAccount<M> {
    /// The amount of won the account can buy with, without margin.
    pub async fn buying_power(&self, symbol: Symbol, order_type: OrderType) -> Result<BuyingPower>;
}
```

The arguments are those of the common interface. Toss Securities does not use them; they are checked and the symbol is returned in the result.

## Requirements

- **TOSS-BUYING-1**: `buying_power` is available in both modes. Its future is `Send`.
- **TOSS-BUYING-2**: A symbol that is not on the Korean market, an order type this version does not know, or a limit price that is not greater than zero is an error without a request: `Unsupported` for the first two and `InvalidRequest` for the third.
- **TOSS-BUYING-3**: The request is `GET /api/v1/buying-power?currency=KRW`, sent as a query in the group `ORDER_INFO`, on the account of the handle (TOSS-HTTP-66).
- **TOSS-BUYING-4**: `BuyingPower::amount` is `cashBuyingPower`. `symbol` is the symbol asked about.
- **TOSS-BUYING-5**: `cash`, `quantity`, `unit_price`, `margin_amount` and `margin_quantity` are `None` (ADR-0022). hoga does not divide the amount by a price to make up a quantity: fees and the tick are the broker's to apply.
- **TOSS-BUYING-6**: A `cashBuyingPower` that is missing, is not a string in decimal notation, is negative or is not a whole number of won, or a `currency` other than `KRW`, is a `Decode` error that names the field and holds no value.
- **TOSS-BUYING-7**: Nothing of the response appears in a log line or an error (ADR-0011).
- **TOSS-BUYING-8**: When the broker responds with an error, the classification from [toss-http](toss-http.md) is returned as is.
- **TOSS-BUYING-9**: The implementation of `Account::buying_power` calls `buying_power`.

## Errors

| Situation | Classification |
|---|---|
| A symbol or order type outside the scope | `Unsupported`, nothing sent |
| A limit price that is not positive | `InvalidRequest`, nothing sent |
| A figure that cannot be read | `Decode` |
| Anything else | Classification from [toss-http](toss-http.md) |

## Edge cases

- **The first ten minutes of the session**: The group is limited to 3 calls a second then, and hoga uses that interval all day (TOSS-HTTP-57).
- **Not a guarantee**: The broker recommends asking just before an order. An order can still be refused with `insufficient-buying-power`.

## Verification

A fake server tests the shape of the request and the decoding of the response.

## Open questions

- Whether the figure already leaves room for the buying fee.
