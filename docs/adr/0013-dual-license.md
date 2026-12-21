# ADR-0013: Release under MIT OR Apache-2.0

- Status: Accepted
- Date: 2026-12-17

## Context

hoga is a library that is used by being included in other programs. Once contributions start arriving, a license is hard to change without the consent of every contributor, so it has to be decided before the first code goes in.

## Decision

- Every crate is released under `MIT OR Apache-2.0`. Users choose either one and follow it.
- `LICENSE-MIT` and `LICENSE-APACHE` are at the repository root, and each crate's `Cargo.toml` states `license = "MIT OR Apache-2.0"`.
- Unless agreed otherwise, contributions are taken to be provided under the same terms. This sentence goes in the contributing guide.
- Specification files and example code provided by a broker are subject to that broker's terms, so they are not copied into the repository. Where types are generated from a specification, the redistribution terms of the source used for generation are checked first.

## Alternatives considered

- **MIT only**: the simplest, but it has no explicit patent clause.
- **Apache-2.0 only**: it has a patent clause, but cannot be used together with GPLv2 projects.
- **A copyleft license**: it can force improvements to be shared, but it makes people reluctant to include hoga in automated trading programs.

## Consequences

- It matches the convention of the Rust ecosystem, so hoga is easy to accept as a dependency.
- Because it is a dual license, the licenses of the crates hoga depends on have to be checked for compatibility with both. CI checks dependency licenses.
