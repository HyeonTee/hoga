# ADR-0009: Build in a rate limiter and share it per key within a process

- Status: Accepted
- Date: 2026-12-17

## Context

Brokers limit the number of calls per key, and the limit depends on the broker and the environment (paper, live) ([Korea Investment & Securities (KIS)](../brokers/kis.md)). Going over the limit gets requests rejected, and doing it repeatedly can get the key blocked temporarily. If users implement the limiting themselves, each has to find out every broker's limits, and when two clients are built with the same key, two rate limiters that do not know about each other add up to more than the limit.

## Decision

- Every request passes through the rate limiter built into hoga. That includes direct calls to broker-specific features.
- hoga holds the default limits per broker and environment, and the evidence for them is recorded in `docs/brokers/`.
- There is one rate limiter per combination of broker, environment, key and endpoint. **Clients built with the same combination in the same process share one rate limiter, even when they are built separately.** A process-wide registry exists for this.
- Where a broker counts calls separately for each API, as Kiwoom Securities does ([Kiwoom](../brokers/kiwoom.md)), there is one rate limiter per API within that combination, and each is shared the same way. A request then waits only for earlier requests to the same API. The default limit is the same for every API of a broker and environment until measurements show that they differ.
- The registry key uses a hash of the app key, not the app key itself. The endpoint is part of the key so that tests that change the endpoint to reach a fake server do not mix with the state for the real server.
- The registry also shares the token issuance state of the same combination (ADR-0008). Even when two clients with the same key try to have a token issued at the same time, only one request goes out.
- The registry holds the state through weak references. Once every client that uses a combination is dropped, the state is dropped too, and the registry entry removes itself when the state is dropped. There is no cleanup function to call.
- The registry and its key type (`SharedKey`) are used only when implementing a broker crate, so they live in the `hoga_core::broker` module, and broker crates do not re-export them.
- A client that uses the same combination with a different app secret is not built (a `Configuration` error from `build()`), because a failed issuance on one side would block issuance on the other.
- The rate limiter spaces requests out evenly. It does not send a full limit's worth at once and then rest. The broker counts by the time it processes each request, and the processing delay is not constant, so bunched requests get rejected even within the limit.
- When the limit is reached, the default behaviour is to wait. It can be configured to return an error at once without waiting. This setting is per client.
- Among waiting requests, order, amend, cancel and token issuance go out ahead of queries. Within the same class, the request that came first goes out first. Token issuance waits its turn even when the client is configured to return an error at once, because no request can go out without a token.
- When a wait occurs, it is surfaced through `tracing` and metrics. Nothing slows down silently. Metrics will be implemented once the way to export them is decided; until then waits are surfaced through `tracing` and the wait duration the rate limiter returns.
- Users can lower the limit. Raising it above the default is also allowed, but leaves a warning.
- If clients built with the same combination give different limits, the slowest of them is used by all. The intent is to err on the side of being slow rather than exceeding the limit.
- For tests, an isolated state that bypasses the global registry can be injected, or the rate limiter can be turned off. A limiter injected this way is used for every API as one limiter.
- There is no coordination between processes. If several processes use the same key, the user must divide the limit between them in each process's configuration.
- If the broker still rejects a request for the rate limit after it has passed through the rate limiter, the error is classified as `RateLimited`. Queries are retried after an interval, according to configuration, and orders are not resent (ADR-0007).
- The per-session subscription limit of a realtime connection is outside this ADR. The realtime spec covers it.

## Alternatives considered

- **No built-in rate limiter**: hoga gets simpler, but the knowledge of each broker's limits is pushed onto users.
- **An independent rate limiter per client**: clean, with no global state, but two clients with the same key exceed the limit. Sharing is chosen so that the safe side is the default.
- **Users share a rate limiter handle themselves**: sharing without global state is possible, but forgetting to do it exceeds the limit, and nothing reveals that it was forgotten.
- **A distributed rate limiter across processes**: it needs external storage and is beyond the scope of a library.

## Consequences

- There is process-wide state. An injection path must be provided so that tests do not affect each other.
- When a broker changes its limits, hoga's defaults become wrong. Users can override them in configuration, so they do not have to wait for a new version.
- If orders keep arriving, queries can wait a long time. The wait time of queries is surfaced through metrics as well.
- A turn is taken by the request at the head of the queue when it wakes. If the task awaiting that request does not run for a long time, the requests behind it are delayed too. A dropped request leaves the queue immediately, so this delay occurs only when the runtime is busy and execution is backed up.

## Open questions

- How the limit is counted in the live environment. The paper measurements are in [KIS](../brokers/kis.md), and they have to be repeated with a live key.
- Kiwoom Securities also publishes a total limit and a limit per group of APIs (error codes `1701` and `1702`). They have not been observed and are not modelled; if they turn out to bind, a second limiter in front of the per-API ones is needed.
- Different default limits for different APIs of one broker. Kiwoom's guide lists a limit per API, but only two APIs have been measured.
