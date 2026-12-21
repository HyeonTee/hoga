# ADR-0001: Record decisions and specs in the repository

- Status: Accepted
- Date: 2026-12-17

## Context

hoga is built spec first: the spec is written, then the implementation. We need to decide where specs, decision records and facts about broker APIs live. To keep the code repository tidy, we also considered keeping the documents in a separate repository or only locally.

## Decision

The documents live in the same repository as the code.

- Decisions go in `docs/adr/`, specs in `docs/spec/`, broker facts in `docs/brokers/`, and terminology in `CONTEXT.md`.
- A change that alters behaviour updates the relevant spec in the same commit (or the same PR).
- Public behaviour that has no spec is not implemented.
- An ADR must match the implementation. When a decision changes, the ADR is edited directly, in the same commit as the implementation. An ADR holds only the decision currently in force.
- The original files of a broker's official specification, unmasked real responses and personal notes are not committed to the repository.

## Alternatives considered

- **A separate documentation repository**: there is no way to trace which version of the spec the code followed, and spec and code change separately and drift apart.
- **Keeping them only locally**: contributors cannot see the reasons for decisions, so the same discussions repeat.
- **Recording them in a wiki or in issues**: they are not reviewed together with the code and are not tied to a version.
- **Never editing an accepted ADR and superseding it with a new one**: the documents trace how a decision changed, but finding the decision currently in force means reading several documents in sequence. The history of changes is traced through git instead.

## Consequences

- The difference between spec and code is visible in a single review.
- `docs/` at the workspace root is not included in the crate packages published to crates.io, so the published artifacts do not grow.
- Every behaviour change carries the cost of updating the documents. We accept that cost.
