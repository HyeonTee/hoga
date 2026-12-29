# Broker facts

This directory records how broker Open APIs actually behave. Specs and ADRs rely on these facts, so how a fact was verified matters as much as its value.

## Rules

1. Every fact carries a confidence level and the date it was verified.
2. Sources are recorded as links. The broker's original documents are not copied.
3. When the official documentation and the actual behaviour differ, record both and mark the difference.
4. Never record real account numbers, keys, tokens or balances.
5. Values that can change, such as limits, are the basis for hoga's defaults. When such a value changes, update the related code with it.

## Keeping the facts current

A broker's official repository can change after a fact was read from it. `tools/watch_specs.py` compares each repository with the commit the facts were last read against and opens an issue labelled `spec-watch` when a part hoga relies on changed (ADR-0019). It runs every weekday morning.

To handle such an issue:

1. Read the change through the comparison link in the issue.
2. Update the broker's document here, and the specs and code that rely on a changed fact. Measure on the paper server where the behaviour matters.
3. Set the broker's `baseline` in `tools/spec_watch.json` to the commit that was read, and close the issue.

When hoga starts to call another API of a broker, add it to the watch list in the same commit.

The servers themselves are checked too: every weekday morning `tools/server-check` sends each query of the common interface to the paper trading servers and listens to realtime data, and a failure opens an issue labelled `server-check` (ADR-0020). When the cause is a change of the server, record the new behaviour here as `Measured` and fix the code that relied on the old one.

## Confidence levels

| Label | Meaning |
|---|---|
| `Measured` | Verified by calling the API directly. The environment (paper trading, live) is recorded with it |
| `Official` | Verified in the broker's official documentation or an official answer |
| `Secondary` | Verified in a blog, a community or another SDK. Must be raised to `Official` or `Measured` before implementation |
| `Unverified` | Still to be found out |

## Index

| Broker | Document | Target version |
|---|---|---|
| Korea Investment & Securities (KIS) | [kis.md](kis.md) | v0.1 |
| Kiwoom Securities | [kiwoom.md](kiwoom.md) | v0.2 |
| Toss Securities | [toss.md](toss.md) | v0.3 |
| LS Securities | Not yet written | v0.4 |
