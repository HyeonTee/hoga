# ADR-0014: Use reqwest as the HTTP client, internally only

- Status: Accepted
- Date: 2026-12-17

## Context

hoga has to send HTTP/1.1 requests over rustls on tokio (ADR-0012, [Korea Investment & Securities (KIS)](../brokers/kis.md)). The choice of HTTP client affects two things.

The first is the public API. If the HTTP client's types appear in the public API, that crate's major version ties hoga's major version.

The second is order safety. An HTTP client sometimes resends a request by itself when a connection taken from the pool turns out to be closed. If that happens to an order, it violates ADR-0007. hoga must be able to control the connection pool and the resend behaviour.

## Decision

- reqwest is the HTTP client.
- reqwest is an internal dependency. reqwest types are not exposed in the arguments or return values of the public API, or in the public methods of errors.
- There is no way for users to inject or replace the HTTP client.
- The behaviour that order safety needs (a mutation is sent only once; every mutation opens a new connection) is written down as requirements in the spec and verified by tests against a fake server that counts requests ([`kis-http` spec](../spec/kis-http.md)).
- Queries and mutations have separate reqwest clients. The client for mutations is configured not to keep connections. The connection pool reqwest uses resends a request only when a reused connection turns out to be closed, so a client with no connection to reuse never resends. reqwest's own retry feature is turned off as well.
- If tests show that reqwest cannot meet those requirements, hoga switches to using hyper directly. It is an internal dependency, so the public API does not change.

## Alternatives considered

- **Using hyper directly**: full control over connections and resends, but the connection pool, timeouts and TLS setup have to be assembled by hand. It is kept as the fallback for when reqwest cannot meet the requirements.
- **Abstracting the HTTP client as a trait that users inject**: flexible, but hoga cannot guarantee that an injected client does not resend requests. Order safety would be left to the user's implementation.
- **Letting users pass in a reqwest `Client`**: users can configure proxies and certificates freely, but reqwest becomes a public dependency and hoga cannot control the connection pool settings.

## Consequences

- Transport settings such as proxies and additional certificates have to be opened up by hoga one at a time as builder settings. They are added when there is demand.
- A new major version of reqwest does not affect hoga's public API.
- A fake server for tests is needed. It must be able to count requests and connections.
- hoga is implemented with reqwest 0.13.5 and the tests for the requirements above pass. "It resends only on a reused connection" is behaviour confirmed in the source of the connection pool reqwest uses (hyper-util); it is not a promise in the public documentation. So a test guards that every mutation goes out on a new connection, and that test is checked every time reqwest is upgraded.
