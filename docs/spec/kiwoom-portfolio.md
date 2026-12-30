# Kiwoom portfolio

- Status: Draft
- Related ADRs: ADR-0002, ADR-0003, ADR-0005, ADR-0011
- Related specs: [core-types](core-types.md), [core-portfolio](core-portfolio.md), [kiwoom-http](kiwoom-http.md), [kiwoom-account](kiwoom-account.md), [kiwoom-buying-power](kiwoom-buying-power.md)
- Broker facts: "Buying power and balance" in [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-PORTFOLIO-1, 3~7, 9~15, 17, 20, 22~24 |
| Not implemented | Valuation at NXT prices. Positions bought on credit as separate rows (`qry_tp` `2`). The deposit in detail (`kt00001`). Realized profit and loss |

The numbering follows [kis-portfolio](kis-portfolio.md): a requirement with the same number covers the same subject at both brokers. KIWOOM-PORTFOLIO-2, 8, 16 and 21 are not used: they are about the account number, which is neither sent nor returned here. KIWOOM-PORTFOLIO-23 and 24 have no counterpart there.

## Scope

Covers:

- Querying the balance and the positions of the account the key belongs to

Does not cover:

- Choosing an account. An app key of Kiwoom Securities belongs to one account ([kiwoom-account](kiwoom-account.md)).
- How much can be bought ([kiwoom-buying-power](kiwoom-buying-power.md)).

`Portfolio`, `Balance` and `Position` are the common types of `hoga-core` ([core-portfolio](core-portfolio.md)), which `hoga-kiwoom` re-exports (ADR-0002). `Balance` is filled where the brokers differ: Kiwoom Securities sends no net assets, so `net_assets` is `None`, and it sends the deposit after settlement, which Korea Investment & Securities (KIS) does not. `total_assets` is the estimated assets (추정예탁자산), which are after the costs of selling, where the total valuation of KIS is before them. The two share one field because both answer what the account is worth.

## Public API

```rust
impl<M: Mode> Kiwoom<M> {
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
    pub deposit: Option<Amount>,
    pub purchase_amount: Amount,
    pub valuation: Amount,
    pub profit_loss: Amount,
    pub total_assets: Option<Amount>,     // the estimated assets (추정예탁자산)
    pub settled_deposit: Option<Amount>,  // always Some from Kiwoom
    pub net_assets: Option<Amount>,       // always None from Kiwoom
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
```

A field that is an `Option` in the common type only because another broker does not give it is always `Some` here, unless a requirement below says otherwise.

## Requirements

### Requests

- **KIWOOM-PORTFOLIO-1**: `portfolio()` exists on clients of every mode and takes no account. A read-only client can also see its own account (ADR-0003). It never places an order.
- **KIWOOM-PORTFOLIO-3**: A call sends two kinds of request to `POST /api/dostk/acnt`, one after the other: first the API ID `kt00018` with the body `{"qry_tp": "1", "dmst_stex_tp": "KRX"}`, then the API ID `kt00004` with the body `{"qry_tp": "0", "dmst_stex_tp": "KRX"}`. Neither answer alone holds everything: `kt00018` has no deposit, and `kt00004` has neither the orderable quantity of a position nor the total profit and loss.
- **KIWOOM-PORTFOLIO-4**: Each request is a query in the sense of [kiwoom-http](kiwoom-http.md): it is retried by the configured policy and passes through the rate limiter. If any of them fails, the call fails with that error and returns nothing partial.
- **KIWOOM-PORTFOLIO-5**: While a `kt00018` response offers a next page (KIWOOM-HTTP-36), the next page is requested with the same body (KIWOOM-HTTP-39). `kt00004` is requested once: only values that are not in its list are read from it.
- **KIWOOM-PORTFOLIO-6**: If there is still a next page after 100 `kt00018` requests, the result is a `Decode` error. Requests do not go on forever even if the broker never signals the end.
- **KIWOOM-PORTFOLIO-9**: If a response offers as its next page the key the request was sent with, the result is a `Decode` error at once. Asking again from the same position would return the same page until the cap of KIWOOM-PORTFOLIO-6.
- **KIWOOM-PORTFOLIO-7**: The future returned by `portfolio` is `Send`. Dropping it partway does not corrupt the client's state.

### Response

- **KIWOOM-PORTFOLIO-10**: The balance is read from the top level of the two responses. With several `kt00018` pages, the values of the first page are used.

  | `Balance` field | Response | Field | Sign |
  |---|---|---|---|
  | `deposit` | `kt00004` | `entr` | may be negative |
  | `settled_deposit` | `kt00004` | `d2_entra` | may be negative; always `Some` |
  | `purchase_amount` | `kt00018` | `tot_pur_amt` | none |
  | `valuation` | `kt00018` | `tot_evlt_amt` | none |
  | `profit_loss` | `kt00018` | `tot_evlt_pl` | may be negative |
  | `total_assets` | `kt00018` | `prsm_dpst_aset_amt` | may be negative |

- **KIWOOM-PORTFOLIO-11**: The positions are the `acnt_evlt_remn_indv_tot` arrays of all `kt00018` pages joined in the order received. If the array is missing, `null` or empty, there are no positions. An element that is not an object is a `Decode` error.

  | `Position` field | Field | Type |
  |---|---|---|
  | `symbol` | `stk_cd` | `Symbol` (Korean market, KIWOOM-PORTFOLIO-23) |
  | `name` | `stk_nm` | `String` |
  | `quantity` | `rmnd_qty` | `Quantity` |
  | `orderable_quantity` | `trde_able_qty` | `Quantity` |
  | `average_price` | `pur_pric` | `Price` |
  | `purchase_amount` | `pur_amt` | `Amount` |
  | `price` | `cur_prc` | `Price` |
  | `valuation` | `evlt_amt` | `Amount` |
  | `profit_loss` | `evltv_prft` | `Amount`, may be negative |
  | `profit_loss_rate` | `prft_rt` | `Percent`, may be negative |

- **KIWOOM-PORTFOLIO-23**: `stk_cd` is the six-character symbol code behind a one-letter prefix (`A005930`). The prefix, an uppercase letter, is dropped. A value of any other shape, or one whose code is not a code of the Korean market, is a `Decode` error: hoga does not guess where the code starts.
- **KIWOOM-PORTFOLIO-24**: Numbers come padded with zeros on the left, and a negative one has `-` in place of the first zero (`-00000000001699`). A `-` on a field the tables mark as carrying no sign is a `Decode` error.
- **KIWOOM-PORTFOLIO-12**: If a field in the tables above is missing, is not a string, or cannot be parsed as its type, the result is a `Decode` error. The error names the response and the field, and carries no value. A partially filled result is not returned.
- **KIWOOM-PORTFOLIO-13**: Numbers are converted to decimal types without passing through floating point (ADR-0005).
- **KIWOOM-PORTFOLIO-14**: An entry with a held quantity of 0 is returned as is. Filtering is the caller's choice. On the paper server a symbol sold in full left the list at once, so none was seen.
- **KIWOOM-PORTFOLIO-15**: Fields not in the tables and unknown fields are ignored, whatever their shape. That includes the positions listed by `kt00004`. Added fields do not cause a failure.
- **KIWOOM-PORTFOLIO-17**: The symbol name is stored as received, with leading and trailing whitespace trimmed.

### Types

- **KIWOOM-PORTFOLIO-20**: `Portfolio`, `Balance` and `Position` are `Clone`, `Debug`, `PartialEq`, `Eq` and `Serialize`, and are `#[non_exhaustive]`. A portfolio holds no account number, so it can be serialized (CORE-PORTFOLIO-6).
- **KIWOOM-PORTFOLIO-22**: hoga does not write the contents of a response or of `Portfolio` to `tracing` (ADR-0011).

Requirements verified by code review: KIWOOM-PORTFOLIO-13

## What the values mean

Measured on the paper server on 2026-12-23, after one share was bought at 185,250 with a deposit of 10,000,000:

- `deposit` stayed 10,000,000: it does not change until the purchase is settled two business days later. `settled_deposit` was 9,814,110, the deposit less the purchase and its fee.
- `profit_loss` of a position and `total_assets` are after the costs of selling. Kiwoom Securities takes off the fee already paid, the fee a sale would cost and the tax on it, so a position bought a moment ago shows a loss.
- `valuation` is the quantity times the price, with nothing taken off.
- `profit_loss` of the balance differed from the sum over the positions by 2 won. hoga passes both on and does not check how the fields relate.

The two responses are two requests, so a fill that happens in between can make `deposit` and `settled_deposit` disagree with the rest.

## Open questions

- Whether `kt00018` ever needs a second page, and how many positions a page holds. One position was the most the measured account held.
- The live server. Every measurement was on the paper server.
- Whether the fees and the tax in `profit_loss` are the same on the live server, where the fee depends on the account.
