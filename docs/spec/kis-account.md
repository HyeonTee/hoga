# KIS account handle

- Status: Draft
- Related ADRs: ADR-0002, ADR-0003, ADR-0006, ADR-0011
- Related specs: [core-types](core-types.md), [kis-client](kis-client.md), [kis-portfolio](kis-portfolio.md), [kis-buying-power](kis-buying-power.md), [kis-order](kis-order.md)
- Broker facts: "Balance query" in [docs/brokers/kis.md](../brokers/kis.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIS-ACCOUNT-1~5 |
| Not implemented | Listing the accounts of a key. Korea Investment & Securities (KIS) has no query for it |

## Scope

Covers:

- Binding a client to one account, and what the bound value is

Does not cover:

- What is done through it. The balance and positions ([kis-portfolio](kis-portfolio.md)), buying power ([kis-buying-power](kis-buying-power.md)) and orders ([kis-order](kis-order.md)) each have their own spec.

One key of KIS can act on several accounts, and every account request names the account. The methods that act on an account are therefore on a value bound to one account, `KisAccount`, and not on `Kis`. They take no account argument, as the account methods of the other brokers do not ([kiwoom-account](kiwoom-account.md)), which is what lets one set of traits cover them (ADR-0003). The account number is checked once, when the value is made, and not at every call.

## Public API

```rust
impl<M: Mode> Kis<M> {
    pub fn account(&self, id: AccountId) -> Result<KisAccount<M>>;
}

pub struct KisAccount<M: Mode = Paper> { /* the client and the account */ }

impl<M: Mode> KisAccount<M> {
    pub const fn id(&self) -> &AccountId;
    pub const fn client(&self) -> &Kis<M>;
}

impl<M: Mode> Clone for KisAccount<M>;
impl<M: Mode> Debug for KisAccount<M>;
```

## Requirements

- **KIS-ACCOUNT-1**: `account` exists on clients of every mode, and the value it returns has the mode of the client. What that value may do follows from the mode: a read-only client's account can be queried and cannot place orders (KIS-ORDER-10).
- **KIS-ACCOUNT-2**: The account number must be 10 digits (the 8-digit account number and the 2-digit product code). Otherwise `account` returns an `InvalidRequest` error. hoga does not fill in the product code on the caller's behalf. The error does not contain the account number.
- **KIS-ACCOUNT-3**: `account` sends nothing. Whether the account belongs to the key shows at the first request, which KIS rejects (`InvalidRequest`, KIS-PORTFOLIO-2).
- **KIS-ACCOUNT-4**: A `KisAccount` shares the connections, the token and the rate limiter of the client it came from. It is `Clone`, `Send` and `Sync`, and does not borrow from the client, so it can be moved into a task. `client()` gives the client back for what does not depend on an account.
- **KIS-ACCOUNT-5**: The `Debug` output of a `KisAccount` shows only the last four digits of the account number (CORE-TYPE-42) and the name of the mode.

## Errors

| Situation | `ErrorKind` |
|---|---|
| The account number is not 10 digits | `InvalidRequest` |

## Edge cases

- **Several accounts**: call `account` once for each. The values share one client, so they share its rate limit.
- **An account of another key**: accepted here, rejected by KIS at the first request.

## Verification

Tests named `kis_account_N_…` in `crates/hoga-kis/src/account/tests.rs`, against a fake server on loopback. The account numbers are made up.
