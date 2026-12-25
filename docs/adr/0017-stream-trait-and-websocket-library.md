# ADR-0017: Expose realtime data as `futures_core::Stream`, and keep the WebSocket library internal

- Status: Accepted
- Date: 2026-12-22

## Context

Realtime data is a sequence of values that arrive over time. Rust's standard library has no stable trait for that yet. The trait the ecosystem shares is `Stream`, defined in `futures-core` and re-exported by `futures`, `futures-util` and `tokio-stream`. Combinators (`map`, `filter`, `select`, `take_until`) and adapters across the ecosystem are written against it.

Exposing a third-party type in the public API ties hoga's major version to that crate's, so it needs a reason (the quality bar in `CLAUDE.md`).

The realtime connection also needs a WebSocket client. As with the HTTP client (ADR-0014), what matters is whether its types leak into the public API and whether hoga controls the connection.

## Decision

- `Subscription<T>` implements `futures_core::Stream`. `Subscription<T>` is defined in `hoga-core` and re-exported by the broker crates (ADR-0002), so `futures-core` is a public dependency of `hoga-core` and, through it, of the broker crates.
- `Subscription<T>` also has an inherent `async fn next()`, so that reading a subscription needs no extension trait and no extra dependency in the user's `Cargo.toml`.
- No other type from the `futures` family appears in the public API. `futures-util` is an internal dependency.
- `tokio-tungstenite` is the WebSocket client, as an internal dependency. Its types do not appear in the public API or in errors. It is built without its TLS features: the only realtime address KIS offers is plaintext (ADR-0012), and the TCP connection is opened by hoga and handed to it.
- When the standard library stabilises its own trait for asynchronous iteration, hoga implements that as well.

## Alternatives considered

- **Only an inherent `next()`**: no public dependency, but a subscription could not be passed to anything in the ecosystem that takes a stream, and every user who needs a combinator would write the same wrapper.
- **Returning `tokio::sync::mpsc::Receiver` or `broadcast::Receiver`**: it exposes tokio's types instead, fixes the buffering behaviour to what those channels do, and leaves no place to report gaps or to unsubscribe on drop.
- **A callback per record**: simple to call, but back-pressure, cancellation and combining several subscriptions all become the user's problem, and the callback runs on hoga's connection task.
- **Depending on `futures` or `tokio-stream` for the trait**: both re-export the same trait from `futures-core` and pull in more code. `futures-core` is the smallest crate that defines it.
- **Writing the WebSocket protocol by hand**: no dependency, but framing, masking, fragmentation and close handling are easy to get subtly wrong, and `tungstenite` is the implementation the ecosystem maintains.

## Consequences

- `futures-core` 0.3 becomes part of hoga's public API. It has been at 0.3 since 2019 and exists to keep the trait stable; a 0.4 would be a breaking change for hoga.
- Users can read a subscription with `while let Some(update) = subscription.next().await` and nothing else, or bring `StreamExt` from the crate of their choice.
- Replacing the WebSocket library later does not change the public API.
