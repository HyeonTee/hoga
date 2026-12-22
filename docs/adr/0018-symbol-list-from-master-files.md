# ADR-0018: Read the symbol list from the published files, behind a default feature

- Status: Accepted
- Date: 2026-12-22

## Context

A program that trades needs to turn a name into a symbol code and to know what is listed. The KIS Open API has no endpoint that lists every symbol. KIS publishes the list as files on a separate server instead: a zip archive per market holding one CP949 text file of fixed-width rows ("Symbol master files" in `docs/brokers/kis.md`). The official examples read the same files.

Reading them needs two things the rest of the crate does not: a deflate decoder and a CP949 decoder. Every dependency is weighed before it is added (the quality bar in `CLAUDE.md`).

## Decision

- `Kis::symbols` downloads and reads those files. It is a method of the client so that it is found next to the other queries and uses the client's timeouts, TLS settings and retry policy. It sends no key and no token.
- The feature lives behind the Cargo feature `symbols`, which is in the default set. A user who wants the smallest dependency tree turns default features off.
- `miniz_oxide` decodes deflate and `encoding_rs` decodes CP949. Both are internal: none of their types appear in the public API.
- The zip container is read by a small reader in the crate, which accepts only what the files are: one entry, stored or deflated, with its length and CRC-32 checked.
- Only the fields whose positions were verified by measurement are read. The others are added once their positions are verified.

## Alternatives considered

- **The `zip` crate**: it reads every kind of archive, and for that brings in more than ten crates (among them `zopfli`, `zlib-rs`, `nix` and `typed-path`) to open one deflated entry. A reader for this one shape is about a hundred lines, with every offset bounds-checked and tested against truncated and overwritten input.
- **Always-on dependencies**: simplest, but a program that knows its symbol codes would compile two decoders it never calls.
- **A feature that is off by default**: the lightest default, but the first thing a new user looks for would not be there, and documentation examples would not compile without extra setup.
- **A free function that needs no client**: it would work without keys, but it would need its own timeout and TLS settings, and would sit apart from every other query.
- **Shipping a list inside the crate**: it would be stale on the day after a release.

## Consequences

- `hoga-kis` gains two optional dependencies, both pure Rust, and the crates they depend on.
- A change in the files' layout makes `symbols` fail with a `Decode` error and does not affect anything else.
- `symbols` reaches a host other than the Open API servers, which matters to users who restrict outbound connections. The documentation names the host.
