# ADR-0021: Offer raw calls for the APIs hoga has no method for, with serde at the boundary

- Status: Accepted
- Date: 2026-12-29

## Context

A broker has hundreds of APIs (Kiwoom's contract file lists 337), and hoga wraps the few the common interface needs. Its orders are limit and market orders, a price amend and a full cancel. A program that needs anything else, such as a ranking query, a credit order or a reservation order, had no way through hoga and would have to build its own client beside it, with its own token, which the brokers limit ([kis.md](../brokers/kis.md), [kiwoom.md](../brokers/kiwoom.md)).

The README promises that broker-specific features can be called through the broker's module with hoga still handling authentication, rate limiting and error classification. The internal HTTP layer of each broker crate already separates describing a request from sending it.

Two rules constrain how this can be opened up: an order is never sent twice (ADR-0007), and nothing secret reaches logs or `Debug` output (ADR-0011). ADR-0014 keeps third-party types out of the public API unless an ADR justifies them.

## Decision

- **Each broker crate offers raw calls**: `raw_query` and `raw_mutation` on its client, taking a `RawQuery` or a `RawMutation` and returning a `RawResponse`. The caller supplies what the broker's documentation says (path, `tr_id` or API ID, parameters or body) and reads the response; hoga supplies the token, the broker's headers, the rate limiter, retries and error classification, through the same code as its own calls.
- **Queries and mutations stay different types.** `raw_query` may be sent more than once and exists in every mode. `raw_mutation` is sent exactly once, exists only in the modes that may order (ADR-0006), and its errors say whether the request was definitely not placed. The types cannot be passed to each other's method.
- **For Kiwoom the caller chooses, and hoga refuses what it knows.** Every Kiwoom API is a `POST`, so nothing in the request tells an order from a query. `raw_query` refuses the API IDs known to place, amend or cancel an order or request a currency exchange. For KIS and Toss Securities the method decides: `raw_query` sends `GET`, and their APIs that change something are not `GET`.
- **Paths, `tr_id`s, API IDs and parameter names are `&'static str`.** They are logged and, for Kiwoom, select the rate limiter. A literal cannot hold an account number, and nothing needs to be allocated or interned for them.
- **Bodies cross the boundary through serde's traits.** A request body is `&impl Serialize`; a response is read with `decode::<T: Deserialize>()`, which may borrow from the response, or as text. The `serde` traits become part of hoga's public API. No concrete type of `serde` or `serde_json` appears in it.
- **Requests and responses do not show what they carry.** `Debug` prints the path and the identifier, never parameter values or bodies.
- **The shapes are per broker.** A KIS query has query parameters and a `tr_cont` header; a Kiwoom query has a JSON body and a next key. A Toss Securities call names the group it is limited in instead of an API ID, can have values in its path, and is made on the client or on an account handle, whichever the API asks for; its mutations are on the account handle only, since each needs an account. There is no common raw trait: a raw call is by nature broker-specific.

## Alternatives considered

- **Text only at the boundary**: no third-party trait in the public API, but every caller serializes and parses by hand, and nearly all would use serde to do it.
- **`serde_json::Value`**: quick to use without defining types, but it puts a concrete type of a specific crate in the public API and loses checking of field names. A caller who wants it can ask `decode::<serde_json::Value>()`.
- **Queries only**: nothing that can be sent twice by mistake, but the caller who needs an order hoga does not offer stays blocked, which is the case most worth solving.
- **One method that takes any request**: the retry rule would depend on a flag, and a wrong flag resends an order. Two types make the choice visible at the call site and checkable by the compiler for the mode.
- **Owned strings for paths and identifiers**: lets a caller build them at run time, which is rarely needed, and makes it possible to format an account number into a logged field.
- **Expose `hoga-transport`'s transport**: it has no stability promise (ADR-0016) and would let callers bypass the broker's headers and judgement.

## Consequences

- A program is no longer blocked by what hoga does not wrap, and it keeps one token and one rate limiter per key.
- The public API depends on `serde` 1.x traits. A `serde` 2 would be a breaking change for hoga.
- For Kiwoom, sending an order API unknown to this version through `raw_query` would let it be retried. The documentation says so, the known IDs are refused, and the list must follow Kiwoom's contract file (the repository watch covers it).
- hoga does not validate what a raw call carries. Broker behaviours hoga hides in its own methods, such as Kiwoom answering an unknown symbol with empty fields, are the caller's to handle.
- An API that proves widely needed through raw calls is a candidate for a proper method.
