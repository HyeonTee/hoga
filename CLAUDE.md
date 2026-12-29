# Working on hoga

An async Rust SDK that puts Korean brokerage Open APIs behind one interface. Goals and scope are in `README.md`.

## Documents

- Map of the docs: `docs/README.md`
- Decisions and their reasons: `docs/adr/` (index in `docs/adr/README.md`)
- Feature specs: `docs/spec/`
- Facts about broker APIs: `docs/brokers/`
- Glossary: `CONTEXT.md`

## Workflow

1. Before adding or changing public behaviour, write or update the spec in `docs/spec/`.
2. Write tests that point at the spec's requirement IDs (for example `KIS-AUTH-3`).
3. Implement.
4. Put the spec, the tests and the implementation in the same commit.

## Checks

All of these must pass before a commit.

```
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
python3 tools/check_spec_tests.py --strict
```

A test named `kis_auth_N_…` points at requirement `KIS-AUTH-N`. Every requirement marked "Implemented" needs such a test. Where the point is that something must not compile, use a `compile_fail` example in a doc comment that cites the ID. Where a test cannot show it, list the ID on the spec's "Requirements verified by code review" line. CI (`.github/workflows/ci.yml`) runs the same checks plus `cargo deny check` and a secret scan.

## Quality bar

The aim is to be good enough to become the standard Rust SDK for brokers.

- **Architecture**: Keep crate boundaries and dependency directions. Broker crates do not know about each other. Exposing a third-party type in the public API needs an ADR that justifies it.
- **Robustness**: Library code does not use `unwrap`, `expect`, `panic!`, or indexing that can go out of bounds. Broker responses are validated, not trusted. Unknown values become an error or `Other`, never a panic.
- **Performance**: Avoid needless allocation and cloning on the request path. Measure before changing the realtime path. Never trade correctness or safety for speed.
- **Security**: No `unsafe` (`#![forbid(unsafe_code)]`). Before adding a dependency, check that it is needed, maintained and suitably licensed.
- **Flexibility**: Public enums and structs are `#[non_exhaustive]` by default so that items can be added later. Points where behaviour should vary are opened through traits or builder settings.
- **Idiomatic Rust**: Following the rules is not enough; use what Rust is good at. The test is whether the compiler now prevents what a runtime check or a note in the docs used to.
  - **Make invalid states unrepresentable.** Values that cannot coexist go in one enum, not several `Option`s. Values with different meanings get separate newtypes. Validate once at construction; after that the type guarantees validity.
  - **Enforce order and preconditions with types.** A builder missing a required setting does not compile at `build()` (typestate). An unsupported capability is expressed by not implementing the trait.
  - **Manage resources through ownership.** Connections, subscriptions and background tasks are cleaned up when the value is dropped (`Drop`). Do not rely on a cleanup function that must be called separately.
  - **Consume what may be used only once.** If something must not be reused, take `self` so that reuse does not compile.
  - **Let the compiler catch omissions.** No `_` arm when matching on an internal enum. Return values that must not be ignored get `#[must_use]`.
  - **Leave concurrency safety to the types.** Design shared state within the rules of `Send` and `Sync`, and never hold a lock across an `await`. An async function must leave state intact if it is cancelled midway.
  - **Pay nothing for abstraction.** Default to static dispatch, and do not clone where a borrow will do. Use dynamic dispatch and allocation deliberately, where they are needed.
  - **The basics are assumed.** Follow the Rust API Guidelines, pass `cargo fmt` and `cargo clippy -- -D warnings`, and give every public item documentation and an example (`#![deny(missing_docs)]`).

## Rules

- Follow the accepted ADRs. ADRs and the implementation must always agree.
- If a decision has to change, agree it with the user first, then change the ADR, the spec and the implementation in the same commit. Never leave an ADR as it is while the implementation does something else.
- Do not write guesses as facts about a broker's API. Record each fact in `docs/brokers/` with its confidence level and source.
- Use the terms in `CONTEXT.md`. Add a new term there before using it.
- Never write code that resends an order, amend or cancel request (ADR-0007).
- Never leave secrets or account numbers in logs, errors or test data (ADR-0011).
- Never commit real account numbers, keys, tokens or unmasked responses.
- Write documentation, comments and messages in English. Korean appears only as data (text a broker sent, and the Korean terms in the glossary), in `README.ko.md`, the Korean summary of the README, and in `docs/ko/`, the Korean getting-started guide. The English documents are the reference; the Korean ones are not translations of the specs, ADRs or API documentation. A change to what the README says about usage or scope updates `README.ko.md` in the same commit, and a change to usage the guide covers updates `docs/ko/guide.md` in the same commit.
