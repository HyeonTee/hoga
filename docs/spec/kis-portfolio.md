# KIS balance and positions

- Status: Draft
- Related ADRs: ADR-0002, ADR-0003, ADR-0005, ADR-0010, ADR-0011
- Related specs: [core-types](core-types.md), [core-portfolio](core-portfolio.md), [kis-http](kis-http.md), [kis-client](kis-client.md)
- Broker facts: "Balance query" in [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-PORTFOLIO-1~9, 10~15, 17, 20, 22 |
| Withdrawn | KIS-PORTFOLIO-16, 21: `Portfolio` no longer holds the account number. These identifiers are not reused |
| Not implemented | Fill history query, KIS-specific details (the remaining response fields) |

## Scope

Covers:

- Querying, in one call, the balance (cash and valuation) and the positions of one domestic stock account at Korea Investment & Securities (KIS)

Does not cover:

- Buying power ([kis-buying-power](kis-buying-power.md)), order history ([kis-order](kis-order.md)), fill history. Each has its own spec.
- The remaining response fields (previous-day and same-day traded amounts, loans, stock lending, margin rate and so on). These are left for a separate KIS-specific query.
- Overseas stocks, futures and options, and the dedicated queries for pension accounts.

KIS returns the balance and the positions together in one response. Querying them separately would send two requests and give the two values different points in time, so they are fetched once and returned as one value.

`Portfolio`, `Balance` and `Position` are the common types of `hoga-core` ([core-portfolio](core-portfolio.md)), which `hoga-kis` re-exports. They were defined here until the second broker showed what the two have in common (ADR-0002).

## Public API

```rust
impl<M: Mode> KisAccount<M> {
    /// The account's balance and positions.
    pub async fn portfolio(&self) -> Result<Portfolio>;
}

// Defined in hoga-core (core-portfolio) and re-exported.
#[non_exhaustive]
pub struct Portfolio {
    pub balance: Balance,
    pub positions: Vec<Position>,
}

#[non_exhaustive]
pub struct Balance {
    pub deposit: Option<Amount>,          // deposit
    pub purchase_amount: Amount,          // total purchase amount of the positions
    pub valuation: Amount,                // total valuation of the positions
    pub profit_loss: Amount,              // total unrealized profit and loss of the positions
    pub total_assets: Option<Amount>,     // total valuation of the account
    pub settled_deposit: Option<Amount>,  // always None from KIS
    pub net_assets: Option<Amount>,       // net assets; always Some from KIS
}

#[non_exhaustive]
pub struct Position {
    pub symbol: Symbol,
    pub name: String,
    pub quantity: Quantity,           // quantity held
    pub orderable_quantity: Option<Quantity>, // orderable quantity
    pub average_price: Price,         // average purchase price
    pub purchase_amount: Amount,      // purchase amount
    pub price: Price,                 // last price
    pub valuation: Amount,            // valuation
    pub profit_loss: Amount,          // unrealized profit and loss
    pub profit_loss_rate: Percent,    // unrealized profit and loss rate
}
```

The account is the one the `KisAccount` is bound to ([kis-account](kis-account.md)). One client handles several accounts tied to the same key, each through its own `KisAccount`.

A field that is an `Option` in the common type only because another broker does not give it is always `Some` here, unless a requirement below says otherwise.

## Requirements

### Request

- **KIS-PORTFOLIO-1**: `portfolio` exists on the account of a client of every mode. A read-only client can also see its own account (ADR-0003).
- **KIS-PORTFOLIO-2**: An account number the broker does not accept (`OPSQ2000`) is an `InvalidRequest` error. That the number is 10 digits was checked when the handle was made; that part of this requirement moved to KIS-ACCOUNT-2 in [kis-account](kis-account.md).
- **KIS-PORTFOLIO-3**: The request is `GET /uapi/domestic-stock/v1/trading/inquire-balance`. `tr_id` is `VTTC8434R` for paper trading and `TTTC8434R` for live, and is determined by the client's mode. The query parameters are as follows.

  | Name | Value | Meaning |
  |---|---|---|
  | `CANO` | First 8 characters of the account number | The 8-digit account number |
  | `ACNT_PRDT_CD` | Last 2 characters of the account number | Product code |
  | `AFHR_FLPR_YN` | `N` | Regular price, not the after-hours single price |
  | `OFL_YN` | Empty | |
  | `INQR_DVSN` | `02` | By symbol |
  | `UNPR_DVSN` | `01` | |
  | `FUND_STTL_ICLD_YN` | `N` | Exclude fund settlement amounts |
  | `FNCG_AMT_AUTO_RDPT_YN` | `N` | |
  | `PRCS_DVSN` | `00` | Include the previous day's trades |
  | `CTX_AREA_FK100`, `CTX_AREA_NK100` | Empty for the first page | Continuation key |

- **KIS-PORTFOLIO-4**: The request is a query. It goes through the rate limiter and is retried according to the configured policy (kis-http). Each page is a separate query.
- **KIS-PORTFOLIO-5**: If the response's `tr_cont` header is `M` or `F`, there is a next page. The next page is requested with the request header `tr_cont` set to `N` and with `ctx_area_fk100` and `ctx_area_nk100` from the response body put into the query parameters exactly as received (KIS-HTTP-39). With any other value, or without the header, it is the last page.
- **KIS-PORTFOLIO-6**: If there is still a next page after 100 pages have been received, the result is a `Decode` error. Requests do not go on forever even if the broker never signals the end. If a response that says there is a next page has no continuation keys, that is also a `Decode` error.
- **KIS-PORTFOLIO-9**: If a response that says there is a next page gives the same continuation keys the request was sent with, the result is a `Decode` error at once. Asking again from the same position would return the same page until the cap of KIS-PORTFOLIO-6.
- **KIS-PORTFOLIO-7**: The future returned by `portfolio` is `Send`. Dropping it partway does not corrupt the client's state.
- **KIS-PORTFOLIO-8**: The account number leaves only in the query string. It does not appear in `tracing` or in errors (KIS-HTTP-60~62).

### Response

- **KIS-PORTFOLIO-10**: The balance is read from the first element of the response's `output2` array. With several pages, the one from the first page whose `output2` has an element is used. If no page has one, the result is a `Decode` error.

  | `Balance` field | Response field | Type |
  |---|---|---|
  | `deposit` | `dnca_tot_amt` | `Amount` |
  | `purchase_amount` | `pchs_amt_smtl_amt` | `Amount` |
  | `valuation` | `evlu_amt_smtl_amt` | `Amount` |
  | `profit_loss` | `evlu_pfls_smtl_amt` | `Amount` |
  | `total_assets` | `tot_evlu_amt` | `Amount` |
  | `net_assets` | `nass_amt` | `Amount`, always `Some` |

  `settled_deposit` is always `None`: this query does not carry it. `profit_loss` and `total_assets` are before the costs of selling.

- **KIS-PORTFOLIO-11**: The positions are the `output1` arrays of all pages joined in the order received. If `output1` is missing or empty, there are no positions.

  | `Position` field | Response field | Type |
  |---|---|---|
  | `symbol` | `pdno` | `Symbol` (Korean market) |
  | `name` | `prdt_name` | `String` |
  | `quantity` | `hldg_qty` | `Quantity` |
  | `orderable_quantity` | `ord_psbl_qty` | `Quantity` |
  | `average_price` | `pchs_avg_pric` | `Price` |
  | `purchase_amount` | `pchs_amt` | `Amount` |
  | `price` | `prpr` | `Price` |
  | `valuation` | `evlu_amt` | `Amount` |
  | `profit_loss` | `evlu_pfls_amt` | `Amount` |
  | `profit_loss_rate` | `evlu_pfls_rt` | `Percent` |

- **KIS-PORTFOLIO-12**: If a field in the tables above is missing, is not a string, or cannot be parsed as its type, the result is a `Decode` error. The error carries only the field's name, not its value. A partially filled result is not returned.
- **KIS-PORTFOLIO-13**: Numbers are converted to decimal types without passing through floating point (ADR-0005).
- **KIS-PORTFOLIO-14**: An entry with a held quantity of 0 is returned as is. KIS keeps showing a symbol that was sold in full that day, with a quantity of 0, for a few more days. Filtering is the caller's choice.
- **KIS-PORTFOLIO-15**: Fields not in the tables and unknown fields are ignored. Added fields do not cause a failure.
- **KIS-PORTFOLIO-16**: Withdrawn. `Portfolio` held the requested account until the type moved to `hoga-core`; the caller already has the account it asked about.
- **KIS-PORTFOLIO-17**: The symbol name is stored as received, with leading and trailing whitespace trimmed.

### Types

- **KIS-PORTFOLIO-20**: `Portfolio`, `Balance` and `Position` are `Clone`, `Debug`, `PartialEq` and `Eq`, and are `#[non_exhaustive]` (CORE-PORTFOLIO-6).
- **KIS-PORTFOLIO-21**: Withdrawn. `Portfolio` holds no account number, so its `Debug` output has none to mask. Amounts and quantities are not masked. Whether to log those values is decided by whoever holds the `Portfolio`.
- **KIS-PORTFOLIO-22**: hoga does not write the contents of `Portfolio` to `tracing` (ADR-0011).

## Errors

| Situation | Classification |
|---|---|
| Account number is not 10 digits | `InvalidRequest` (no request sent) |
| Broker does not accept the account number (`OPSQ2000`) | `InvalidRequest` |
| Required query parameter missing (`OPSQ2001`) | `InvalidRequest` |
| Response shape differs from what is expected, pages never end | `Decode` |
| Anything else | Classification from kis-http and kis-auth |

## Edge cases

- **Point in time across pages**: When the positions exceed one page (20 on paper trading, 50 on live), each page is requested separately. If a fill happens in between, the pages may hold values from different points in time. On paper trading, the 1-second call interval falls between pages.
- **Failure while fetching pages**: If any page fails, the whole query fails. The pages already received are not returned on their own.
- **Product code**: The paper server gives the same response even when the product code is sent as `99`. Whether live does the same is unknown. hoga neither checks nor fills in the product code and sends it as received.
- **Products that are not stocks**: If a held product's symbol code does not fit the format of `Symbol` (digits and uppercase letters, 12 characters or fewer), the result is a `Decode` error. Whether such products actually arrive has not been verified.
- **Unit of the profit and loss rate**: `profit_loss_rate` is a percentage (`Percent`).

## Verification

Verified with a fake server on loopback. The fixture for the balance (`output2`) is a response received from paper trading, reduced to the field names and the form of the values. The fixture for the positions (`output1`) is made up from the field names in the official example, and the form of its values was confirmed to match a response received from paper trading on 2026-12-21 (one position).

## Open questions

- Whether continuation of the balance query works as in the official example. Verifying it needs an account with more than 20 positions. The same style of continuation has been verified on the today's orders query ([broker facts](../brokers/kis.md)).
- How `dnca_tot_amt` (total deposit amount) differs from the amount available for orders. To be verified when the orderable amount query is implemented.
- Whether the response is the same in the live environment. To be verified with a live key.
