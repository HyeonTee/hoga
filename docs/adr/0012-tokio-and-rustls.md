# ADR-0012: Support tokio only, and use rustls for TLS by default

- Status: Accepted
- Date: 2026-12-17

## Context

hoga needs HTTP requests, WebSocket connections, timers (token refresh, rate limiter, reconnect intervals) and background tasks (reconnection, resubscription). All of these depend on an async runtime. Supporting several runtimes means abstracting every one of these parts and testing the abstraction on each runtime.

The TLS implementation affects building and deployment. Depending on the system's OpenSSL often causes problems with cross-compilation, static linking and container deployment.

## Decision

- tokio is the only supported async runtime.
- The public API exposes tokio types as little as possible. Streams are `futures_core::Stream`, durations are `std::time::Duration`, and times are `jiff` types (ADR-0015).
- No synchronous (blocking) API is provided.
- hoga does not create a runtime itself. It runs on the user's runtime.
- Background tasks end when their client or stream is dropped. No task may be left running. The one exception is the task that receives the response to an order that has already started sending, and it ends within the request timeout (ADR-0007).
- TLS uses rustls by default. hoga does not depend on the system TLS library.
- Unencrypted connections are not used by default. If a broker offers its realtime connection only in plaintext (`ws://`), only a client for which the user explicitly allowed plaintext connections on the builder can use that connection. For KIS the permission is given on the realtime builder (`kis.realtime().allow_plaintext()`), and `connect()` does not exist without it ([`kis-realtime` spec](../spec/kis-realtime.md), KIS-RT-2). It is asked for where the plaintext connection is made rather than on the client builder, so a client that never uses realtime is never asked, and the line that accepts the risk sits next to the code that takes it.
- rustls uses `ring` as its cryptography implementation. The criterion is whichever needs fewer tools to build.
- The built-in list of trusted certificates is used by default. Using the operating system's certificate store is offered as an optional feature, for environments that need their own certificates, such as a corporate proxy. This optional feature will be built before the v0.1 release.
- The minimum supported Rust version (MSRV) will be set at the v0.1 release, stated in `Cargo.toml` and checked in CI. Raising the MSRV is treated as a minor version change.

## Alternatives considered

- **Runtime-neutral**: it would admit more users, but timers, task spawning and even WebSocket would have to be abstracted, and there would be more combinations to test. Rust's networking ecosystem is in practice centred on tokio, so the cost is large for what is gained.
- **Providing a synchronous API as well**: convenient for simple scripts, but realtime streams are hard to express synchronously and the surface to maintain doubles. Users who need it can create a runtime in their own code and wrap hoga.
- **System TLS (native-tls) as the default**: it follows the operating system's certificate policy, but depends on the build environment. If there is demand, adding it as an optional feature will be considered.

## Consequences

- With a broker that offers only a plaintext realtime connection, using realtime features takes one more line. In return, the user knows that the connection key and order updates travel unencrypted, and chooses that.
- Projects on other runtimes cannot use hoga.
- The public API has no tokio types, so if another runtime is supported later it can be added without breaking the public API.
- Cross-compilation and statically linked builds become simpler.

## Open questions

- From 0.23.48, rustls marks the `ring` implementation as deprecated. The reason given is that it does not support post-quantum key exchange. `aws-lc-rs`, which rustls recommends, needs a C compiler to build, which conflicts with the criterion by which `ring` was chosen (whichever needs fewer tools to build). For now hoga uses `ring` and explicitly accepts the deprecation warning in code. This has to be decided again before rustls actually removes `ring`.
