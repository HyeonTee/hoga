# hoga documentation

hoga is developed spec first (spec driven development): the spec is written before the implementation. The documents are split by kind.

| Location | Contents | How it changes |
|---|---|---|
| [`../README.md`](../README.md) | Goals and scope | Only when the direction changes |
| [`adr/`](adr/README.md) | Decisions, their reasons, and rejected alternatives | When a decision changes, in the same commit as the implementation |
| [`spec/`](spec/README.md) | Behaviour specs, one per feature | Written before the implementation, and updated in the same commit when behaviour changes |
| [`brokers/`](brokers/README.md) | Verified facts about broker APIs | Added to with every verification |
| [`../CONTEXT.md`](../CONTEXT.md) | Glossary | Whenever a term appears |
| [`ko/guide.md`](ko/guide.md) | Getting-started guide in Korean | When the usage it covers changes, in the same commit |

## Where to write what

- "Why is it done this way?" goes in an ADR.
- "How must it behave?" goes in a spec. A spec does not explain the reasons again; it links to the ADR number.
- "This is how the broker API actually behaves" goes in `brokers/`. Specs and ADRs refer to these facts by link.

## What is not committed to the repository

- The original files of a broker's official specification. Only links are kept.
- Real responses that have not been masked. They contain account numbers, balances and tokens.
- Personal notes. They go in `notes/`, which is listed in `.gitignore`.
