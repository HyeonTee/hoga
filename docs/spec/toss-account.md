# Toss accounts

- Status: Draft
- Related ADRs: ADR-0002, ADR-0003, ADR-0010, ADR-0011, ADR-0022
- Related specs: [core-types](core-types.md), [toss-http](toss-http.md), [toss-client](toss-client.md)
- Broker facts: [docs/brokers/toss.md](../brokers/toss.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | TOSS-ACCOUNT-1~12 |

## Scope

Covers:

- Listing the accounts a client can use
- The account handle `TossAccount<M>`, which the account, order and realtime order features hang on

Does not cover:

- Anything held in the account. Balance, positions, buying power and orders each have their own spec.

A client of Toss Securities can reach several accounts. Each call on an account names it by a number the broker assigns, the account sequence (`accountSeq`), sent in a header (TOSS-HTTP-66). The sequence is not the account number: it is a small integer that only means something together with the client. A program lists its accounts once, keeps the sequence, and builds the handle from it on later runs without a request (ADR-0022).

## Public API

```rust
/// The number Toss Securities uses to name an account in a request. Not the account number.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct AccountSeq(/* private */);

impl AccountSeq {
    /// A sequence read from configuration. It must be positive.
    pub fn new(seq: i64) -> Result<Self>;
    pub fn get(self) -> i64;
}

/// One account of the list.
#[non_exhaustive]
pub struct AccountEntry {
    pub seq: AccountSeq,
    /// The account number. Its `Debug` and `Display` output is redacted.
    pub number: AccountId,
    pub kind: AccountKind,
}

#[non_exhaustive]
pub enum AccountKind {
    /// A general trading account (`BROKERAGE`), the only kind the API lists today.
    Brokerage,
    /// A kind this version does not know.
    Other(String),
}

impl<M: LiveMode> Toss<M> {
    /// The accounts this client can use.
    pub async fn accounts(&self) -> Result<Vec<AccountEntry>>;
    /// The handle of an account. Sends no request.
    pub fn account(&self, seq: AccountSeq) -> TossAccount<M>;
}

/// An account of a client. Cloning is cheap; it shares everything with the client.
#[derive(Clone)]
pub struct TossAccount<M: LiveMode> { /* private */ }

impl<M: LiveMode> TossAccount<M> {
    pub fn seq(&self) -> AccountSeq;
}

impl TossAccount<LiveTrading> {
    pub fn read_only(&self) -> TossAccount<LiveReadOnly>;
}
```

## Requirements

### Listing

- **TOSS-ACCOUNT-1**: `accounts` is available in both modes. Its future is `Send`.
- **TOSS-ACCOUNT-2**: The request is `GET /api/v1/accounts`, sent as a query in the group `ACCOUNT`, without the account header.
- **TOSS-ACCOUNT-3**: Each element of `result` becomes an `AccountEntry`, in the order of the response: `accountSeq` is the sequence, `accountNo` the number and `accountType` the kind. An empty array is an empty list, not an error.
- **TOSS-ACCOUNT-4**: `accountType` `BROKERAGE` is `AccountKind::Brokerage`. Any other string is `AccountKind::Other` holding it; the broker says its enumerations may grow.
- **TOSS-ACCOUNT-5**: If `result` is not an array, or an element has no `accountSeq` that `AccountSeq::new` accepts or no `accountNo` that `AccountId::new` accepts, or no `accountType` that is a string, the result is a `Decode` error that names the field and does not contain its value.
- **TOSS-ACCOUNT-6**: The account number appears in no error or log line, and `Debug` output shows its last four digits only, as `AccountId` does everywhere (ADR-0011). The sequence does not appear in logs or errors either; the `Debug` output of `AccountSeq`, `AccountEntry` and `TossAccount` shows it redacted.

### The handle

- **TOSS-ACCOUNT-7**: `AccountSeq::new` returns an `InvalidRequest` error for zero and for a negative number.
- **TOSS-ACCOUNT-8**: `Toss::account` sends no request and cannot fail. A sequence the client cannot use is reported by the first call on the handle, as the broker's `account-not-found` (`NotFound`).
- **TOSS-ACCOUNT-9**: The handle shares the connections, the token and the rate limiters with the client it came from, and keeps them alive.
- **TOSS-ACCOUNT-10**: Every request made through a handle carries its sequence in the account header (TOSS-HTTP-66). There is no way to make a request on an account without a handle.
- **TOSS-ACCOUNT-11**: The order methods exist only on `TossAccount<M: OrdersAllowed>` (TOSS-CLIENT-6). `TossAccount<LiveTrading>::read_only()` returns the same account without them and sends no request.
- **TOSS-ACCOUNT-12**: `TossAccount<M>` is `Send`, `Sync` and `Clone`.

## Errors

| Situation | Classification |
|---|---|
| A sequence that is not positive | `InvalidRequest` (`AccountSeq::new`) |
| The list cannot be read | `Decode` |
| The sequence is not an account of this client | `NotFound` (`account-not-found`), on the first call on the handle |
| Anything else | Classification from [toss-http](toss-http.md) |

## Edge cases

- **One request a second**: The group `ACCOUNT` allows one call a second, so a program should list its accounts once and keep the sequence.
- **Only general trading accounts**: The API lists `BROKERAGE` accounts only, and accounts of children cannot be used.
- **A sequence from another client**: The sequence means something only together with the client that listed it. Whether the same account has the same sequence under another client ID is not documented.

## Verification

A fake server tests the shape of the request and the decoding of the response. The account numbers in the tests are made up.

## Open questions

- Whether the sequence of an account is stable over time and across client IDs. To be measured with a live key.
- Whether `AccountSeq` and `AccountEntry` are the right names; they follow the broker's `accountSeq`.
