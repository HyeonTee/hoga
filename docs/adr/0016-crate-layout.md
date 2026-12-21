# ADR-0016: Split the crates into hoga-core, per-broker crates and hoga

- Status: Accepted
- Date: 2026-12-17

## Context

Foundation types are built in `hoga-core` first (ADR-0002). That means several crates, so we have to decide what users write in `Cargo.toml` and which path they import types from. If users had to match the versions of `hoga-core` and a broker crate themselves, a mismatch would give them "different types with the same name" errors.

## Decision

| Crate | Contents | First release |
|---|---|---|
| `hoga-core` | Foundation types (ADR-0002). From v0.2, the common traits and response types | v0.1 |
| `hoga-kis`, `hoga-kiwoom`, … | Per-broker implementations | Per broker |
| `hoga` | A thin crate that re-exports the broker crates and `hoga-core` | v0.2 |

- Broker crates depend only on `hoga-core` and do not know about each other.
- A broker crate re-exports the public types from `hoga-core` that users use. A user of a single broker crate does not list `hoga-core` in `Cargo.toml`. External crates that appear in the public API (`rust_decimal`, `jiff`) are also re-exported by `hoga-core` and passed on by the broker crates, so users do not have to match the versions hoga uses themselves.
- Things used only to implement a broker crate (the registry of shared state, the markers attached to errors) are gathered in the `hoga_core::broker` module. Broker crates do not re-export this module, so implementation items do not get mixed into users' autocompletion and documentation.
- `hoga` selects brokers by feature flag (`features = ["kis", "kiwoom"]`). No broker is enabled by default. `hoga` contains no logic of its own.
- v0.1 has no common traits, so `hoga` is not released. v0.1 users depend on `hoga-kis` directly.
- The crates in the workspace are released together under the same version number.
- Implementation details that users do not use directly are not split out into public crates. If a split becomes necessary, this ADR is amended.
- The HTTP transport layer that is currently inside `hoga-kis` (connection management, the query/mutation distinction, retries, the body size limit) is largely independent of the broker. When the second broker is implemented, the overlapping parts are identified, and it is decided then whether to move them up into a `hoga-core` module or split them into an internal crate (the same approach as ADR-0002).

## Alternatives considered

- **Publishing only `hoga` and treating the rest as internal**: users have nothing to choose, which is simple, but users of a single broker must still go through `hoga`, and v0.1 would release a `hoga` with nothing in it.
- **Publishing only the broker crates and not creating `hoga`**: one crate fewer, but users of several brokers have to match versions across crates.
- **All brokers as modules in a single crate**: versioning is the easiest, but the compiler cannot prevent dependencies between brokers, and third parties cannot add a broker in the same way.

## Consequences

- From v0.2, most users depend on `hoga` alone. Users who want fewer dependencies depend on a broker crate directly.
- A third-party broker implementation only needs to depend on `hoga-core`.
- Breaking compatibility in `hoga-core` raises the major version of every broker crate with it.
- The names `hoga`, `hoga-core` and `hoga-kis` were reserved on crates.io on 2026-12-17 by publishing empty `0.0.0` versions. The real first release is `0.1.0`. The names of other broker crates are reserved when work on that broker starts.
