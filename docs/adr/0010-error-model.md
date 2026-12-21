# ADR-0010: Errors carry both a common kind and the broker's original

- Status: Accepted
- Date: 2026-12-17

## Context

Every broker has its own scheme of error codes. For strategy code to work regardless of broker, it must be able to ask "is this an authentication failure, a rate limit, or an order rejection?" in a common way. At the same time, investigating a problem needs the original code and message the broker gave. And brokers add error codes without notice, so the behaviour on meeting an unknown code must be defined.

## Decision

- There is one public error type, `hoga::Error`, a struct that hides its internals. The [`core-error` spec](../spec/core-error.md) is the reference for its behaviour.
- `Error::kind()` returns the common kind, `ErrorKind`. `ErrorKind` is a `#[non_exhaustive]` enum.
- If the error is one the broker responded with, `Error::broker()` gives the original (broker name, error code, message, HTTP status). The original is kept unprocessed. The same code means different things at different brokers, so the broker name is kept with it.
- If a response was received, `Error::http_status()` gives the status code even when the broker sent no error that could be classified (a gateway's 502 and the like).
- Callers can ask whether a transport failure was a timeout (`is_timeout`) or a failure to establish a connection (`is_connect`). This exposes the detail without adding more kinds.
- `Error::is_retryable()` asks whether the error is one where sending the same request again is worth trying. It is determined by the kind alone and is true for `RateLimited` and `Transport`. The implementation is a `match` that lists every kind, so when a kind is added the code does not compile until this judgement is updated.
- Markers that only broker implementations attach (order not accepted, HTTP status, transport failure detail) are attached through `hoga_core::broker::ErrorExt`. The methods on the `Error` that users see are only the ones that ask.
- `Error::order_definitely_not_placed()` asks whether an order, amend or cancel was definitely not accepted (ADR-0007). It is a different question from `is_retryable()`. An order rejected for insufficient balance is not worth sending again, but it was definitely not accepted.
- An unknown broker error code is classified as `ErrorKind::Other` and the original is kept. hoga does not panic and does not guess another kind for it.
- The `Display` and `Debug` output of an error contains no secrets (ADR-0011).
- A `Decode` error does not carry the response body. It carries only the request path and the location of the field that could not be interpreted, because the body contains account numbers and balances.

The initial kinds are as follows. The exact list is settled in the spec during implementation.

| Kind | Meaning |
|---|---|
| `Auth` | The credentials are wrong, or permission is missing |
| `RateLimited` | The broker rejected the request for the rate limit |
| `InvalidRequest` | The request is invalid (hoga's own pre-check, or a rejection by the broker) |
| `NotFound` | The request is well formed but the thing it refers to does not exist (no such symbol, no such order number) |
| `OrderRejected` | The broker rejected the order (insufficient balance, price limit and so on) |
| `OrderOutcomeUnknown` | The order was sent but its outcome is unknown |
| `MarketClosed` | Outside market hours |
| `Unsupported` | A feature this broker or environment does not support (ADR-0003) |
| `Configuration` | The configuration is wrong and the request cannot be sent (empty credentials, unsafe file permissions and so on) |
| `Storage` | The token store could not be read or written |
| `Transport` | A transport failure: connection, TLS, timeout and so on |
| `Decode` | The response could not be interpreted |
| `Other` | A broker error that fits none of the above |

Realtime streams distinguish errors from events.

- Reconnection, resubscription and possibly missed data are events, not errors. The stream continues.
- An `Err` stream item is used only when recovery is impossible and the stream ends.

## Alternatives considered

- **An enum with every variant public**: pattern matching is convenient, but every field added to a variant breaks compatibility, and the error types of internally used libraries leak into the public API.
- **A different error type per broker (an associated type on the trait)**: per-broker detail can be expressed in types, but strategy code that spans several brokers cannot handle errors in a common way.
- **An opaque error in the style of `anyhow`**: easy to implement, but users of the library cannot branch on the error.
- **Converting broker codes fully into common codes and discarding the original**: clean, but when the classification is wrong there is no way to investigate.

## Consequences

- Adding a kind does not break compatibility. Users must have a `_` arm in their `match`.
- A table that maps each broker's error codes to kinds has to be maintained. The table lives in `docs/brokers/`, together with its evidence.
- The classification can be wrong. The original is kept, so users can check it and report it.

## Open questions

- How far to divide the detailed reasons for `OrderRejected` (insufficient balance, price limit exceeded, trading halt and so on) into common kinds. After two brokers are implemented, only the ones that overlap move up.
