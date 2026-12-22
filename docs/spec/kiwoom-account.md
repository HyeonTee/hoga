# Kiwoom account of a key

- Status: Draft
- Related ADRs: ADR-0002, ADR-0003, ADR-0010, ADR-0011
- Related specs: [core-types](core-types.md), [kiwoom-http](kiwoom-http.md), [kiwoom-client](kiwoom-client.md)
- Broker facts: "Accounts" in [docs/brokers/kiwoom.md](../brokers/kiwoom.md)

## Requirement status

| Status | Requirements |
|---|---|
| Implemented | KIWOOM-ACCOUNT-1~6 |
| Not implemented | Balance and positions, buying power, order history. Each gets its own spec |

## Scope

Covers:

- Asking Kiwoom Securities which account the client's key belongs to

Does not cover:

- Anything held in the account. Balance, positions, buying power and orders each have their own spec.

An app key of Kiwoom Securities is issued for one account. No request names an account; the server acts on the account of the key. The account methods of `Kiwoom<M>` therefore take no account argument, unlike those of `hoga-kis`, where one key can reach several accounts. A caller cannot pass the wrong account, and cannot learn from the method signatures which account is used. This query answers that.

## Public API

```rust
impl<M: Mode> Kiwoom<M> {
    /// The account this client's key belongs to.
    pub async fn account(&self) -> Result<AccountId>;
}
```

`AccountId` is the type of `hoga-core` ([core-types](core-types.md)). Its `Debug` and `Display` output is redacted.

## Requirements

- **KIWOOM-ACCOUNT-1**: `account` is available in every mode. Its future is `Send`.
- **KIWOOM-ACCOUNT-2**: The request is `POST /api/dostk/acnt` with the API ID `ka00001` and an empty JSON object as the body, and it is sent as a query. Retry, rate limit and token handling follow [kiwoom-http](kiwoom-http.md).
- **KIWOOM-ACCOUNT-3**: The response's `acctNo` is returned as an `AccountId`, whole. The paper server sent 10 digits: the 8-digit number shown on Kiwoom's site followed by 2 more.
- **KIWOOM-ACCOUNT-4**: If `acctNo` is missing, is not a string, or is not accepted by `AccountId::new`, the result is a `Decode` error.
- **KIWOOM-ACCOUNT-5**: The account number appears in no error, log line or `Debug` output (ADR-0011). The error of KIWOOM-ACCOUNT-4 names the field and does not contain its value.
- **KIWOOM-ACCOUNT-6**: When the broker responds with an error, the classification from [kiwoom-http](kiwoom-http.md) is returned as is.

## Errors

| Situation | Classification |
|---|---|
| `acctNo` missing or not an account number | `Decode` |
| Anything else | Classification from [kiwoom-http](kiwoom-http.md) |

## Edge cases

- **Each call sends a request**: The result is not cached. The account of a key does not change, so a caller that needs it often keeps the value.
- **Length of the number**: hoga does not require 10 digits. Any value `AccountId` accepts (8 to 20 digits) is returned, so a change in the suffix does not break the query.
- **A key registered for several accounts**: The portal registers one account per key. What `acctNo` holds if that ever changes is not known.

## Verification

A fake server tests the shape of the request and the decoding of the response. The account numbers in the tests are made up.

## Open questions

- Whether the live server answers in the same shape, and what the two trailing digits mean for other account types.
