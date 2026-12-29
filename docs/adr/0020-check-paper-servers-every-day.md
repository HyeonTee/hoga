# ADR-0020: Check the paper trading servers every weekday from one machine

- Status: Accepted
- Date: 2026-12-29

## Context

CI uses fake servers only (it holds no keys), so nothing notices when a broker's server starts to answer differently from what hoga reads. Watching the official repositories (ADR-0019) shows what a broker documents, not what its server does. The checks against the real servers so far were made by hand, once per feature.

Facts that bear on where such a check can run ([kiwoom.md](../brokers/kiwoom.md), [kis.md](../brokers/kis.md)):

- Kiwoom authenticates only from registered IP addresses, and a key has one valid token at a time: a token issued elsewhere replaces the one another program is using, and a token is refused from an IP address other than the one it was issued to.
- KIS has no such limit, but it sends the customer a notification for every token issued.
- A paper order appears in the account. The Kiwoom paper account available is also used by another program.

## Decision

- **A program in this repository runs the check.** `tools/server-check` (the unpublished crate `hoga-server-check`) builds a paper trading client for one broker and calls every query of the common interface once through the traits, the same code for both brokers: quote, order book, daily and minute candles, symbol list, portfolio, buying power, today's orders. It then connects to realtime data, subscribes to trades, order books and order updates, and waits up to 20 seconds for a trade and an order book.
- **It sends no order.** Placing, amending and cancelling are not checked. A change to those APIs is left to the repository watch and to checks made by hand.
- **A check passes when the answer was read and is plausible**: a price above zero, at least one daily candle in 30 days, more than 1,000 symbols, levels on both sides of the order book, at least one trade and one order book in realtime. What an account holds is never part of a result.
- **A closed market is not a failure.** The paper servers have no query for market days. When today has no minute candle and no trade arrives, the market is taken as closed, and the checks that need an open market are reported as skipped.
- **It runs on one machine the maintainer controls**, every weekday at 09:10 Korean time, registered with launchd by `tools/server-check/install.sh`. The keys stay in that machine's `.env`. Where another program on the machine uses the same Kiwoom key, the check is given that program's token directory, so both use one token.
- **A failure opens a GitHub issue.** `tools/server-check/run.sh` runs a failed check once more two minutes later. If it fails again, it opens an issue labelled `server-check` for that broker, or comments on the one already open, with the list of checks and the kind and message of each error. The next run that passes closes the issue. The issue is public, so the report holds nothing about the account.

## Alternatives considered

- **Run in GitHub Actions with the keys as secrets**: visible to everyone and independent of one machine. Kiwoom cannot be checked that way (registered IP addresses, one token per key), every run would issue a KIS token and notify the customer, and the keys and an account number would leave the machine.
- **KIS in GitHub Actions and Kiwoom on the machine**: two places to maintain for the same job.
- **Include a paper order that cannot fill, amended and then cancelled**: it checks the most important APIs every day, but it lets orders go out with nobody asking, and in the Kiwoom account it would mix with another program's orders. Left out until a separate paper account exists and the need is shown.
- **Weekly**: a server change breaks programs the day it happens.
- **Report only on the machine**: easy to miss, and leaves no history.

## Consequences

- A change in how a paper server answers a query or sends realtime data is known the same morning, for both brokers.
- The check stops when the machine is off or asleep at 09:10 and the regular session ends before it wakes; nothing reports that it did not run. The log in `~/Library/Logs/hoga-server-check` shows which days ran.
- It checks the paper servers. The live servers can differ (one such difference is recorded in kiwoom.md), and they are not checked.
- The binary is built from the working tree by hand. It has to be built again after hoga changes for the check to cover the new code.
- The Kiwoom paper key expires with the paper trading period (three months at most). The check fails from that day until a new key is in `.env`.
- Order APIs are covered only by the repository watch.
