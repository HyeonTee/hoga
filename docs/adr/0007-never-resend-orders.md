# ADR-0007: Never resend orders, and distinguish an unknown outcome from a rejection

- Status: Accepted
- Date: 2026-12-17

## Context

If no response arrives after an order request is sent (a timeout, a dropped connection), there is no way to know whether the order was accepted. Sending the same request again at that point can place the order twice. Korean broker Open APIs generally have no client-supplied order identifier or deduplication key, so the broker does not filter out duplicates.

The automatic retries of HTTP clients and SDKs are useful for queries and dangerous for orders. And if "rejected" and "unknown" come back as the same error, users treat an order with an unknown outcome as rejected and place it again themselves.

## Decision

**hoga never resends an order, amend or cancel request under any circumstances.**

- Requests are divided into queries and mutations (order, amend, cancel). Only queries are retried, according to configuration.
- hoga does not resend a mutation even when the broker definitely rejected it (including a rate limit rejection and an expired token).
- To reduce orders rejected because of an expired token, the token is refreshed ahead of its expiry (ADR-0008).
- Waiting in the rate limiter before sending is not a resend.

Errors are distinguished three ways (ADR-0010).

| Situation | Error | Meaning |
|---|---|---|
| Failed before the request was sent | An error for the cause | The order did not go out |
| The broker sent a rejection response | `OrderRejected` and others | The order was not accepted |
| Sent, but no definite response arrived | `OrderOutcomeUnknown` | The order may have been accepted |

Which of the three cases applies can be asked without listing error kinds one by one.

- `Error::order_definitely_not_placed()` is true in the first two cases and false for `OrderOutcomeUnknown`. For errors from requests other than order, amend and cancel it has no meaning, so it is false.
- When it is true, the user decides whether to place the order again. hoga does not resend in this case either.
- This value is not inferred from the kind. The transport layer, which knows how far the request got, records it when it creates the error. The way to record it is in `hoga_core::broker::ErrorExt`, which only broker implementations use, and it is never recorded on an `OrderOutcomeUnknown` error.
- Inside the transport layer, the failure of an order is handled as a type that must choose one of "not sent" or "outcome unknown". This type does not convert from a general error by itself, so code that lets an error flow through and forgets the marker does not compile.
- "The broker sent a rejection response ⇒ not accepted" was verified in paper trading. Fourteen rejected orders left no trace in the order history ([Korea Investment & Securities (KIS)](../brokers/kis.md)).

Dropping an order future part-way is handled as follows.

- If it is dropped before sending (while waiting in the rate limiter), the order is not sent.
- If it is dropped after sending has started, a separate task receives the response and records the result in `tracing`. It records the verdict (success, rejected, unknown outcome) and, if the order was accepted, the order number (TRANSPORT-HTTP-49, KIS-ORDER-19). Dropping the future does not cancel the order.

An unknown outcome is handled as follows.

- `OrderOutcomeUnknown` carries the time at which sending the request started (`Error::order_sent_at`). It does not carry the contents of the order (account, symbol, side, quantity, price). The caller that placed the order already has them, and the order types still live in the broker crates (ADR-0002), so they cannot go into the common error.
- hoga provides a function that takes the order that was placed and that time, and finds candidate orders with the same terms in today's order history. The result is a list of candidates (none, one or several), and hoga does not pick one of them as the answer.
- For amend and cancel, the number of the target order stays in the order history, so the lookup uses that number.
- A response that could not be interpreted (its format was not as expected) is also treated as an unknown outcome.

## Alternatives considered

- **Retrying only when the request was "definitely not sent", such as a connection failure**: it looks safe, but every transport layer has to judge the boundary of "definitely" exactly, and a wrong judgement is a duplicate order. The rule can no longer be stated in one sentence.
- **On an expired-token rejection, refreshing and resending just once**: convenient, but it creates an exception. Refreshing ahead of expiry takes its place.
- **hoga reconciles automatically and settles an unknown outcome**: user code gets simpler, but when several orders have the same terms it can pick the wrong one. Reconciliation without an identifier is a guess, so the judgement is left to the user.
- **Dropping the future stops the request on the spot**: this is Rust's default behaviour, but the result of an order dropped after it was sent is recorded nowhere.
- **Always running to completion even when dropped**: an order that was waiting its turn goes out after the user has given up on it.
- **Letting users configure a retry policy for orders too**: flexible, but it makes a dangerous setting available. Users who need it can retry in their own code.

## Consequences

- More orders end in failure during transient outages. We judge that better than duplicate orders.
- Users must handle `OrderOutcomeUnknown` separately. The documentation and examples show how.
- Every order spawns one task (`tokio::spawn`). The cost, measured separately, is about 250ns per request ([`kis-http` spec](../spec/kis-http.md)), negligible next to the round-trip time of one order.
- If a broker comes to support client order identifiers, exact reconciliation can be provided for that broker. The ban on resending stays even then.

## Open questions

- Whether to provide a path that, while realtime order updates are subscribed, confirms through those updates whether an order with an unknown outcome was accepted.
