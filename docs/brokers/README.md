# Broker facts

This directory records how broker Open APIs actually behave. Specs and ADRs rely on these facts, so how a fact was verified matters as much as its value.

## Rules

1. Every fact carries a confidence level and the date it was verified.
2. Sources are recorded as links. The broker's original documents are not copied.
3. When the official documentation and the actual behaviour differ, record both and mark the difference.
4. Never record real account numbers, keys, tokens or balances.
5. Values that can change, such as limits, are the basis for hoga's defaults. When such a value changes, update the related code with it.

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
