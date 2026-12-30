# Toss balance and positions

- Status: Draft
- Related ADRs: ADR-0003, ADR-0005, ADR-0010, ADR-0011, ADR-0022
- Related specs: [core-portfolio](core-portfolio.md), [toss-account](toss-account.md), [toss-http](toss-http.md)
- Broker facts: [docs/brokers/toss.md](../brokers/toss.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | TOSS-PORTFOLIO-1~14 |
| Not implemented | TOSS-PORTFOLIO-15 |

The numbering is this spec's own.

## Scope

Covers the Korean stock positions of an account and the totals Toss Securities gives for them. It does not cover US positions, the deposit and the total assets (Toss Securities has no query for them), the quantity of a position that can be sold (a separate query per symbol, `sellable_quantity`), or the transaction history.

## Public API

```rust
impl<M: LiveMode> TossAccount<M> {
    /// The Korean stock positions of the account and their totals.
    pub async fn portfolio(&self) -> Result<Portfolio>;
    /// How many shares of a symbol the account can sell now.
    pub async fn sellable_quantity(&self, symbol: Symbol) -> Result<Quantity>;
}
```

## Requirements

- **TOSS-PORTFOLIO-1**: Both methods are available in both modes. Their futures are `Send`.
- **TOSS-PORTFOLIO-2**: `portfolio` sends `GET /api/v1/holdings` without a `symbol` parameter, as a query in the group `ASSET`, on the account of the handle (TOSS-HTTP-66). The response is one page.
- **TOSS-PORTFOLIO-3**: The positions are the elements of `items` whose `marketCountry` is `KR`, in the order received. Elements of another country are left out (ADR-0022). An element whose `marketCountry` is missing or is not a string is a `Decode` error.

  | `Position` field | Response field | Type |
  |---|---|---|
  | `symbol` | `symbol` | `Symbol` (Korean market) |
  | `name` | `name` | `String`, trimmed |
  | `quantity` | `quantity` | `Quantity` |
  | `orderable_quantity` | | `None` |
  | `average_price` | `averagePurchasePrice` | `Price` |
  | `purchase_amount` | `marketValue.purchaseAmount` | `Amount` |
  | `price` | `lastPrice` | `Price` |
  | `valuation` | `marketValue.amount` | `Amount` |
  | `profit_loss` | `profitLoss.amount` | `Amount` |
  | `profit_loss_rate` | `profitLoss.rate` times 100 | `Percent` |

- **TOSS-PORTFOLIO-4**: The balance is read from the totals of the response, which are sums over Korean positions in won.

  | `Balance` field | Response field |
  |---|---|
  | `deposit` | `None` |
  | `purchase_amount` | `totalPurchaseAmount.krw` |
  | `valuation` | `marketValue.amount.krw` |
  | `profit_loss` | `profitLoss.amount.krw` |
  | `total_assets` | `None` |
  | `settled_deposit`, `net_assets` | `None` |

- **TOSS-PORTFOLIO-5**: The profit and loss are the amounts before selling costs (`amount`), not the ones after (`amountAfterCost`). `Position::profit_loss` documents that this depends on the broker.
- **TOSS-PORTFOLIO-6**: A rate of the response is a ratio (`0.1077` is 10.77%). It is multiplied by 100 in decimal arithmetic to give the `Percent` (`10.77`).
- **TOSS-PORTFOLIO-7**: If a field in the tables is missing, is not a string, or cannot be parsed as its type, the result is a `Decode` error. The error carries only the field's name, not its value. A partially filled result is not returned. A `KR` element whose `currency` is not `KRW` is a `Decode` error too.
- **TOSS-PORTFOLIO-8**: Numbers are converted to decimal types without passing through floating point (ADR-0005). Amounts and rates may be negative; prices and quantities may not. A quantity of a Korean position must be a whole number.
- **TOSS-PORTFOLIO-9**: An account without positions returns totals of zero and no positions, not an error.
- **TOSS-PORTFOLIO-10**: Fields not in the tables and unknown fields are ignored. An unknown `marketCountry` is left out like `US`.
- **TOSS-PORTFOLIO-11**: `sellable_quantity` sends `GET /api/v1/sellable-quantity?symbol=<code>` as a query in the group `ORDER_INFO`, on the account of the handle, and returns `sellableQuantity`. A symbol that is not on the Korean market is an `Unsupported` error without a request.
- **TOSS-PORTFOLIO-12**: A `sellableQuantity` that is missing or is not a whole number that is not negative is a `Decode` error.
- **TOSS-PORTFOLIO-13**: Nothing of the responses appears in a log line or an error (ADR-0011).
- **TOSS-PORTFOLIO-14**: When the broker responds with an error, the classification from [toss-http](toss-http.md) is returned as is.
- **TOSS-PORTFOLIO-15**: The implementation of `Account::portfolio` calls `portfolio`.

## Errors

| Situation | Classification |
|---|---|
| A field that cannot be read | `Decode` |
| The sequence is not an account of this client | `NotFound` |
| Anything else | Classification from [toss-http](toss-http.md) |

## Edge cases

- **An account that also holds US stocks**: The totals in won cover Korean positions only, so they agree with the positions returned. The overall rates of the response convert US positions to won and are not read.
- **No deposit**: A program that needs the cash it can spend asks `buying_power` ([toss-buying-power](toss-buying-power.md)).
- **Sellable quantity of every position**: It takes one request per symbol in a group limited to 3 a second, so `portfolio` does not ask it.

## Verification

A fake server tests the shape of the requests and the decoding of the responses. The figures in the tests are made up.

## Open questions

- Whether a position sold in full stays in `items` with a quantity of zero, as at KIS.
- Whether `quantity` includes shares bought today that have not settled.
