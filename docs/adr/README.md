# Architecture decision records (ADR)

This directory records decisions that are hard to reverse, or that will later prompt the question "why was it done this way?".

## Rules

1. The file name is `NNNN-short-english-summary.md`, numbered in order. Numbers are never reused.
2. A new ADR starts as a copy of [`template.md`](template.md).
3. An accepted ADR must match the implementation. When a decision changes, edit that ADR directly and change the implementation and the spec in the same commit. An ADR holds only the decision currently in force; the reason for the change goes in the commit message.
4. Only when a decision is dropped entirely and moved to another ADR does the old ADR's status change to `Superseded (ADR-NNNN)`.
5. An "Open questions" entry is deleted once it is answered, and the answer is written in that ADR's decision or in a spec.
6. When you add an ADR, add it to the index below too.

## Status

- `Proposed`: under discussion; it does not have to be followed yet.
- `Accepted`: it must be followed.
- `Superseded (ADR-NNNN)`: no longer in force.
- `Withdrawn`: retracted without a replacement.

## Index

| Number | Title | Status |
|---|---|---|
| [0001](0001-record-decisions-in-repo.md) | Record decisions and specs in the repository | Accepted |
| [0002](0002-extract-abstraction-from-implementations.md) | Build foundation types first, and extract common traits from two implementations | Accepted |
| [0003](0003-capability-traits.md) | Split the common interface into capability traits | Accepted |
| [0004](0004-separate-symbol-and-venue.md) | Separate symbol and venue | Accepted |
| [0005](0005-decimal-types-for-money.md) | Represent price, quantity and amount as decimal newtypes | Accepted |
| [0006](0006-paper-default-explicit-live-orders.md) | Default to paper trading, and express live order permission in the type | Accepted |
| [0007](0007-never-resend-orders.md) | Never resend orders, and distinguish an unknown outcome from a rejection | Accepted |
| [0008](0008-token-cache.md) | Cache tokens, and require the user to choose how they are stored | Accepted |
| [0009](0009-rate-limiter.md) | Build in a rate limiter and share it per key within a process | Accepted |
| [0010](0010-error-model.md) | Errors carry both a common kind and the broker's original | Accepted |
| [0011](0011-secret-handling.md) | Hide secrets and account numbers with types | Accepted |
| [0012](0012-tokio-and-rustls.md) | Support tokio only, and use rustls for TLS by default | Accepted |
| [0013](0013-dual-license.md) | Release under MIT OR Apache-2.0 | Accepted |
| [0014](0014-reqwest-as-internal-http-client.md) | Use reqwest as the HTTP client, internally only | Accepted |
| [0015](0015-jiff-for-date-and-time.md) | Represent dates and times with jiff types | Accepted |
| [0016](0016-crate-layout.md) | Split the crates into hoga-core, per-broker crates and hoga | Accepted |
| [0017](0017-stream-trait-and-websocket-library.md) | Expose realtime data as `futures_core::Stream`, and keep the WebSocket library internal | Accepted |
| [0018](0018-symbol-list-from-master-files.md) | Read the symbol list from the published files, behind a default feature | Accepted |
| [0019](0019-watch-official-repositories.md) | Watch the brokers' official repositories for changes to what hoga relies on | Accepted |
| [0020](0020-check-paper-servers-every-day.md) | Check the paper trading servers every weekday from one machine | Accepted |
| [0021](0021-raw-calls.md) | Offer raw calls for the APIs hoga has no method for, with serde at the boundary | Accepted |
| [0022](0022-toss-securities-scope.md) | Support Toss Securities for Korean stocks, and let the common types say what a broker does not give | Accepted |
