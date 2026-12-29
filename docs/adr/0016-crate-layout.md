# ADR-0016: Split the crates into hoga-core, per-broker crates and hoga

- Status: Accepted
- Date: 2026-12-17

## Context

Foundation types are built in `hoga-core` first (ADR-0002). That means several crates, so we have to decide what users write in `Cargo.toml` and which path they import types from. If users had to match the versions of `hoga-core` and a broker crate themselves, a mismatch would give them "different types with the same name" errors.

## Decision

| Crate | Contents | First release |
|---|---|---|
| `hoga-core` | Foundation types (ADR-0002). From v0.2, the common traits and response types, and the realtime subscription with its writing end | v0.1 |
| `hoga-transport` | What broker implementations share below the public API: the HTTP transport, token issue and refresh, and the test server | v0.2 |
| `hoga-kis`, `hoga-kiwoom`, … | Per-broker implementations | Per broker |
| `hoga` | A thin crate that re-exports the broker crates and `hoga-core` | v0.2 |
| `hoga-test` | A fake broker that runs in memory and implements every common trait, for users' tests | v0.2 |

- Broker crates depend only on `hoga-core` and `hoga-transport`, and do not know about each other.
- A broker crate re-exports the public types from `hoga-core` that users use. A user of a single broker crate does not list `hoga-core` in `Cargo.toml`. External crates that appear in the public API (`rust_decimal`, `jiff`) are also re-exported by `hoga-core` and passed on by the broker crates, so users do not have to match the versions hoga uses themselves.
- Things used only to implement a broker crate (the registry of shared state, the markers attached to errors) are gathered in the `hoga_core::broker` module. Broker crates do not re-export this module, so implementation items do not get mixed into users' autocompletion and documentation.
- `hoga` selects brokers by feature flag (`features = ["kis", "kiwoom"]`). No broker is enabled by default. `hoga` contains no logic of its own.
- `hoga-test` depends only on `hoga-core`. It is a crate of its own, listed under `[dev-dependencies]`, and `hoga` has no feature for it: a feature of `hoga` could be switched on by any crate in a build and would then be compiled into the program itself.
- v0.1 has no common traits, so `hoga` is not released. v0.1 users depend on `hoga-kis` directly.
- The crates in the workspace are released together under the same version number.
- The code that `hoga-kis` and `hoga-kiwoom` turned out to share below the public API lives in `hoga-transport`. It is published because the broker crates depend on it, and a third-party broker implementation may use it, but it is not part of what users program against: broker crates and `hoga` do not re-export it, and it may break compatibility in any release. Its types do not appear in the public API of a broker crate.
- Of a realtime connection, `hoga-transport` holds only the loop that keeps it alive: serving, noticing a loss, reconnecting with a growing wait, and ending (`docs/spec/transport-realtime.md`). Opening the socket, the broker's messages and the bookkeeping of subscriptions stay in each broker crate, because the brokers differ there: KIS and Kiwoom add and remove items, and Toss replaces the whole subscription. The loop sees the socket only as a stream of frames, so `hoga-transport` gains no WebSocket dependency.
- `hoga-core` stays free of HTTP, TLS and WebSocket dependencies. What a common trait returns (for example the subscription type) lives in `hoga-core`; `hoga-transport` holds only what drives it.
- Other implementation details are not split out into public crates. If a split becomes necessary, this ADR is amended.

## Alternatives considered

- **Publishing only `hoga` and treating the rest as internal**: users have nothing to choose, which is simple, but users of a single broker must still go through `hoga`, and v0.1 would release a `hoga` with nothing in it.
- **Publishing only the broker crates and not creating `hoga`**: one crate fewer, but users of several brokers have to match versions across crates.
- **The shared implementation code as a module of `hoga-core`**: one crate fewer, but `hoga-core` would bring an HTTP client, TLS and a WebSocket library to every user, and changes to internals would be bound to its SemVer.
- **Keeping the shared code copied in each broker crate**: no new crate, but every fix has to be made once per broker.
- **The fake broker behind a feature of `hoga`**: one line less in `Cargo.toml`, but features are unified across a build, so test code could end up in a release build without anyone asking for it.
- **All brokers as modules in a single crate**: versioning is the easiest, but the compiler cannot prevent dependencies between brokers, and third parties cannot add a broker in the same way.

## Consequences

- From v0.2, most users depend on `hoga` alone. Users who want fewer dependencies depend on a broker crate directly.
- A third-party broker implementation only needs to depend on `hoga-core`. It may also use `hoga-transport`, accepting that it can change in any release.
- Because `hoga-transport` may break in any release, `hoga-kis` and `hoga-kiwoom` require its exact version (`=x.y.z`), and the crates are always released together under one version number. The 0.2.0 broker crates were published with a caret requirement, so `hoga-transport` only gains items within 0.2.x and removes or changes none.
- Breaking compatibility in `hoga-core` raises the major version of every broker crate with it.
- One more crate is published and released with the others.
- The names `hoga`, `hoga-core` and `hoga-kis` were reserved on crates.io on 2026-12-17 by publishing empty `0.0.0` versions. The real first release is `0.1.0`. The names of other broker crates are reserved when work on that broker starts.
