# Toss Securities

- Developer documentation: <https://developers.tossinvest.com>
- OpenAPI spec: <https://openapi.tossinvest.com/openapi-docs/latest/openapi.json>

Toss Securities is targeted for v0.3. The facts below were collected early to judge the scope of support and must be verified again before implementation. See the [README](README.md) for what the confidence levels mean.

| Fact | Value | Confidence | Verified on | Source |
|---|---|---|---|---|
| General availability | 2026-08-13, for all customers | Secondary | 2026-12-17 | [Asia Economy](https://view.asiae.co.kr/en/article/2026081310375054345) |
| Coverage | One API provides market data, symbol information, accounts and orders for Korean and US stocks | Secondary | 2026-12-17 | [Asia Economy](https://view.asiae.co.kr/en/article/2026081310375054345) |
| Machine-readable spec | An OpenAPI JSON file is published | Secondary | 2026-12-17 | The spec link above (contents not read yet) |
| Authentication | OAuth2 client credentials; allowed IP addresses must be registered | Secondary | 2026-12-17 | [AlgoLab](https://algolab.co.kr/blog/toss-securities-open-api-guide-2026) |
| How the account is specified | An `X-Tossinvest-Account` header on account, order and conditional order calls, in addition to the token | Official | 2026-12-23 | [Official overview](https://openapi.tossinvest.com/openapi-docs/overview.md) |
| Realtime (WebSocket) | Offered at `wss://openapi-ws.tossinvest.com/ws/v1`: trades, order books, and events of the caller's own orders and conditional orders | Official | 2026-12-23 | [Official overview](https://openapi.tossinvest.com/openapi-docs/overview.md) |
| Realtime connection | The access token goes in an `Authorization: Bearer` header; the same allowed IP addresses apply. At most two connections per account, and a third closes the oldest | Official | 2026-12-23 | [Official overview](https://openapi.tossinvest.com/openapi-docs/overview.md) |
| Realtime subscriptions | Declarative: the client sends one JSON array that is the whole current subscription, and a new array replaces the old one. At most 100 subscribed items per connection and 5 declarations a second | Official | 2026-12-23 | [Official overview](https://openapi.tossinvest.com/openapi-docs/overview.md) |
| Realtime keepalive | The server closes a connection it has heard nothing from for 180 seconds, whatever it has sent itself. A `PING` every 60 seconds is recommended. The connection is closed when the token expires | Official | 2026-12-23 | [Official overview](https://openapi.tossinvest.com/openapi-docs/overview.md) |
| Rate limits | Per client and API group, in requests per second. The current limit is in the response header `X-RateLimit-Limit`, and the numbers may change without notice | Official | 2026-12-23 | [Official overview](https://openapi.tossinvest.com/openapi-docs/overview.md) |
| Whether paper trading is offered | | Unverified | | |
| Terms for redistributing the spec file and generating code from it | | Unverified | | |

## Impact on hoga

- Realtime is offered, so `hoga-toss` can implement `Realtime` (ADR-0003). Subscriptions replace one another as a whole here, where KIS and Kiwoom add and remove items, so the client has to keep the full set and resend it.
- The token expiring closes the realtime connection, so the connection has to be reopened with a new token before that.
- The rate limiter can read the current limit from a response header instead of a fixed table.
- If there is no paper trading, the builder has no `Paper` mode and `.live()` must be called (ADR-0006).
- Because an OpenAPI spec exists, Toss Securities is the first candidate for applying design principle 5 in the README (generate types from the official spec). The redistribution terms are checked first (ADR-0013).
