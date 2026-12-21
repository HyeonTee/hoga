# ADR-0006: Default to paper trading, and express live order permission in the type

- Status: Accepted
- Date: 2026-12-17

## Context

A bug in a program that uses hoga leads to the loss of real money. The most common accident is code that was meant as a test placing orders on a live account: someone copies and runs an example, picks the wrong configuration file, or has environment variables mixed up. Reading only quotes from the live environment, on the other hand, is common and low risk.

The danger is not the live environment but live orders. So the safeguard belongs on order permission, not on the environment. ADR-0003 decided to express an unsupported feature as "not implementing the trait", and the same technique works for live order permission.

## Decision

A client carries its mode as a type parameter.

| Mode | Environment | Queries and realtime | `Trading` |
|---|---|---|---|
| `Paper` | Paper trading | Implemented | Implemented |
| `LiveReadOnly` | Live | Implemented | Not implemented |
| `LiveTrading` | Live | Implemented | Implemented |

"Queries" include querying your own order history and fill history (ADR-0003).

- Code that places, amends or cancels an order through a `Kis<LiveReadOnly>` does not compile.
- The builder starts in the `Paper` state. Calling `.live()` makes it `LiveReadOnly`, and only calling `.allow_live_orders()` from there makes it `LiveTrading`. `.allow_live_orders()` exists only on a builder in the `LiveReadOnly` state.
- The builder is the only way to raise permission. There is no conversion from a built client to `LiveTrading`.
- One conversion that lowers permission is provided. `Kis<LiveTrading>::read_only()` returns a `Kis<LiveReadOnly>`. The two values share the connection, the token and the rate limiter. Its purpose is to hand a read-only client to code that needs no order permission (collecting quotes, display), so that the type narrows the range of code able to place orders.
- `Paper` has no such conversion. Paper trading orders are not something to protect.
- The mode types are the three hoga defines, and users cannot add more.
- The builder of a broker that offers no paper trading starts with the mode undetermined, and has no `build()` until `.live()` is called. It never silently falls through to live.
- hoga does not read the mode from environment variables or configuration files. To choose the mode by configuration, the user branches in their own code.
- Paper and live credentials use different environment variable names (for example `HOGA_KIS_PAPER_APP_KEY` and `HOGA_KIS_LIVE_APP_KEY`). `credentials_from_env()` reads only the variables that belong to the builder's mode.
- Credentials also carry the environment in their type. A paper key is made with `Credentials::paper` and a live key with `Credentials::live`, and the builder accepts only credentials whose environment matches its mode. Code that puts a paper key into a live client does not compile. There is no general constructor that leaves the environment unchosen.
- A mode states its environment (`Mode::Environment`) and its order permission (`Mode::Orders`) once, as associated types. "Is it live?", "can it place orders?" and whether `OrdersAllowed` is implemented all derive from these two, so they cannot disagree.
- The endpoint can be changed, but `build()` rejects the official endpoint of an environment other than the mode's.
- Building a `LiveTrading` client writes a warning-level record to `tracing`.
- Finer features that paper trading does not offer are not expressed in types; they surface as `Unsupported` (ADR-0003).

A program that chooses the mode by configuration branches in one place, as below. Strategy code takes `T: Trading`, so it does not know the mode.

```rust
match config.mode {
    Mode::Paper => {
        let kis = Kis::builder()
            .credentials_from_env()?
            .token_cache_dir(".hoga")?
            .build().await?;
        run(kis).await
    }
    Mode::Live => {
        let kis = Kis::builder().live().allow_live_orders()
            .credentials_from_env()?
            .token_cache_dir(".hoga")?
            .build().await?;
        run(kis).await
    }
}
```

## Alternatives considered

- **A run-time switch (`allow_live_orders(true)`) and an error**: one type, which is simple, but code that places an order through a client that was not allowed to compiles and is only refused at run time. The most dangerous feature alone would be left to a run-time check, which is at odds with ADR-0003.
- **Distinguishing only the environment in the type (`Kis<Paper>`, `Kis<Live>`)**: two modes, which is simple, but a client built to read live quotes can also place orders.
- **Requiring a confirmation argument on every order**: the strictest, but every order call becomes tedious and people end up bypassing it with a wrapper function.
- **Allowing it through an environment variable**: convenient in operation, but one variable left behind in a shell opens up live orders.
- **Credentials as a single type that does not know the environment**: simple, but putting a paper key into a live client shows up only as the broker's authentication error. Putting a live key into paper trading shows up only after a request has gone to the live server.

## Consequences

- Running the README examples as they are sends no live orders.
- Code that can place live orders has `LiveTrading` in its type, so code review can find it.
- A program that both places orders and queries on live still builds the client only once. It does not need to build a separate read-only client and have a token issued twice.
- The run-time error "live orders are not allowed" no longer exists.
- One more type parameter makes the documentation and compiler error messages more complicated. Examples and error guidance make up for it.
- Choosing the mode by configuration needs a branch like the one above or the companion traits for `dyn` (ADR-0003).
- This safeguard prevents mistakes. It does not stop malicious code.
