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
| How the account is specified | An `X-Tossinvest-Account` header on account-level calls | Secondary | 2026-12-17 | [AlgoLab](https://algolab.co.kr/blog/toss-securities-open-api-guide-2026) |
| Whether realtime (WebSocket) is offered | Sources disagree. Some say it is offered, others say only REST is offered | Unverified | 2026-12-17 | [AlgoLab](https://algolab.co.kr/blog/toss-open-api-websocket-realtime-2026) |
| Whether paper trading is offered | | Unverified | | |
| Terms for redistributing the spec file and generating code from it | | Unverified | | |

## Impact on hoga

- Whether realtime is offered is not settled, so whether to implement `Realtime` is decided when v0.3 work starts (ADR-0003).
- If there is no paper trading, the builder has no `Paper` mode and `.live()` must be called (ADR-0006).
- Because an OpenAPI spec exists, Toss Securities is the first candidate for applying design principle 5 in the README (generate types from the official spec). The redistribution terms are checked first (ADR-0013).
