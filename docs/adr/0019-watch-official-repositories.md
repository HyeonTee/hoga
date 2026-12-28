# ADR-0019: Watch the brokers' official repositories for changes to what hoga relies on

- Status: Accepted
- Date: 2026-12-28

## Context

A broker changes its API without telling hoga. A renamed response field or a new required request field breaks the programs that use hoga, and the first sign would be a user's failed query or order.

Both implemented brokers publish an official repository that follows their API: Korea Investment & Securities keeps one example directory per API, and Kiwoom Securities keeps one API contract file in JSON ([kis.md](../brokers/kis.md), [kiwoom.md](../brokers/kiwoom.md)). The facts in `docs/brokers/` marked `Official` were read from these repositories at a known commit. Both repositories do change: in November 2026 the KIS repository corrected response fields four times.

Most commits there do not concern hoga: other products, example programs, dependency updates. A notice for each of them would soon be ignored.

## Decision

- **Each broker's official repository is compared with a baseline.** `tools/spec_watch.json` records, for each broker, the repository, the commit the broker facts were last read against (the baseline), and the parts hoga relies on. `tools/watch_specs.py` compares those parts between the baseline and the newest commit.
- **Only what hoga relies on is watched.** For KIS: the example directory of each API hoga calls, the authentication module, the configuration file, and the descriptions of the symbol master files. For Kiwoom: the entries of the contract file for the API IDs and realtime types hoga uses, its list of error codes, the runtime's core and realtime code, and `.env.example`. A broker's API that hoga starts to call is added to the list in the same commit.
- **A contract file is compared entry by entry.** A change is reported with the API ID and the names of the fields added, removed or changed, so that an edit elsewhere in the file is not reported.
- **A change opens a GitHub issue.** One open issue per broker, labelled `spec-watch`, lists what changed and links the comparison in the broker's repository. A later change while the issue is open is added as a comment. Nothing is reported twice for the same commit.
- **A person closes the loop.** Whoever handles the issue reads the change, updates the broker facts and whatever specs and code rely on them, moves the baseline to the commit that was read, and closes the issue. The baseline never moves by itself.
- **It runs every weekday before the market opens**, in its own workflow (`.github/workflows/spec-watch.yml`), with permission to write issues and nothing else. A run fails only when the comparison could not be made.
- **Nothing of the brokers' files is stored.** The watch list holds commit IDs, paths and API IDs. The files are read during a run and discarded (ADR-0013).

## Alternatives considered

- **Report every commit of the repositories**: simplest, but most commits are irrelevant, and a notice that is usually irrelevant stops being read.
- **Watch the notice boards of the developer portals too**: they may announce a change the repository does not show. They are pages for people, their structure changes, and reading them reliably may need a login. Left out until a missed change shows the need.
- **Fail the scheduled job instead of opening an issue**: needs no permission, but it fails every day until the baseline moves, says nothing about what was done, and looks the same as a broken check.
- **Run weekly with the other scheduled checks**: a broker's change can break queries and orders the day it takes effect, so a week is long. The run takes seconds.
- **Move the baseline automatically when nothing watched changed**: keeps comparisons short, but it would let a workflow push commits. The comparison is cheap however far apart the commits are.

## Consequences

- A change to a watched part is known within a working day, with the API and fields named for Kiwoom and the directory named for KIS.
- The watch shows what the repositories say, not what the servers do. A change a broker makes without updating its repository is not seen; the paper-server checks planned next cover that side.
- The watch list is one more thing to keep right. A path that is missing at the baseline fails the run, so a typo is noticed; an API hoga calls that is missing from the list is not.
- GitHub turns scheduled workflows off after 60 days without activity in the repository. They have to be turned on again by hand.
- A broker that publishes its API another way, such as an OpenAPI document, needs its own kind of comparison, to be decided when that broker is implemented.
