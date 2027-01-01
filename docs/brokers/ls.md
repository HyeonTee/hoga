# LS Securities

- Developer portal: <https://openapi.ls-sec.co.kr>
- API guide: <https://openapi.ls-sec.co.kr/apiservice>

LS Securities (formerly eBest Investment & Securities) is targeted for v0.4. Nothing here has been measured against its servers yet: the facts come from the official portal, and what only other projects report is marked `Secondary`. See the [README](README.md) for what the confidence levels mean.

"Guide file" below is `ls-openapi-tr-guides.json`, version `20261223093328424`, which the portal offers for download on its [getting started page](https://openapi.ls-sec.co.kr/howto-use). It lists every API with its path, fields and calls per second. The file is not copied into this repository.

## Connection and authentication

| Fact | Value | Confidence | Verified on | Source |
|---|---|---|---|---|
| REST address | `https://openapi.ls-sec.co.kr:8080` | Official | 2026-12-31 | Guide file |
| Realtime address | `wss://openapi.ls-sec.co.kr:9443/websocket` for live and `wss://openapi.ls-sec.co.kr:29443/websocket` for paper trading | Official | 2026-12-31 | Guide file |
| Paper trading | Offered. It is applied for separately and has its own app key and secret | Official | 2026-12-31 | [Usage guide](https://openapi.ls-sec.co.kr/about-openapi) |
| **Paper and live share the REST address** | The guide file gives a separate paper address only for the WebSocket. The getting started page says the token decides whether a call is live or paper, and warns that an order sent with a live token is a real order | Official | 2026-12-31 | Guide file, [Getting started](https://openapi.ls-sec.co.kr/howto-use) |
| Telling paper from live | The `ebest` package calls `FOCCQ33600` after login and takes the key for a paper one when `rsp_msg` contains `모의투자` | Secondary | 2026-12-31 | [python-packages](https://github.com/teranum/python-packages/blob/master/ebest/src/ebest/OpenApi.py) |
| Getting keys | An LS Securities brokerage account is needed. On the broker's website, under 고객센터 > 매매시스템 > API > 사용등록/해지: xingAPI first, then OPEN API, then optionally paper trading | Official | 2026-12-31 | [Usage guide](https://openapi.ls-sec.co.kr/about-openapi) |
| Token | `POST /oauth2/token` with a form body of `grant_type=client_credentials`, `appkey`, `appsecretkey` and `scope=oob`. The answer has `access_token`, `scope`, `token_type` and the lifetime in seconds | Official | 2026-12-31 | Guide file |
| Name of the lifetime field | The field table says `expire_in`; the sample answers say `expires_in`, with the value 86400 | Official (contradictory) | 2026-12-31 | Guide file, [API guide](https://openapi.ls-sec.co.kr/apiservice) |
| When a token really expires | One blog says the official guide put it at 07:00 on the following day. No such statement was found on the portal pages read | Secondary | 2026-12-31 | [AlgoLab](https://algolab.co.kr/blog/ls-securities-openapi-rest-order-2026) |
| Whether a new token invalidates the previous one | | Unverified | | |
| Revoking a token | `POST /oauth2/revoke` with `appkey`, `appsecretkey`, `token_type_hint` and `token` | Official | 2026-12-31 | Guide file |
| Account | Bound to the app key. No request of the stock APIs below takes an account number | Official (by absence) | 2026-12-31 | Guide file |

## Requests and answers

| Fact | Value | Confidence | Verified on | Source |
|---|---|---|---|---|
| Shape of a call | Always `POST` with a JSON body. The path names a group (`/stock/market-data`, `/stock/chart`, `/stock/etc`, `/stock/accno`, `/stock/order`) and the header `tr_cd` names the API. The input sits in a member named after it, such as `t1102InBlock` or `CSPAT00601InBlock1` | Official | 2026-12-31 | Guide file |
| Headers | `authorization: Bearer …`, `tr_cd`, `tr_cont` (`Y` or `N`), `tr_cont_key`, and `mac_address`, which only corporate customers must fill in | Official | 2026-12-31 | Guide file |
| Continuing a query | The answer carries `tr_cont` and `tr_cont_key` in its headers. Several APIs also have `cts_…` fields to copy from the answer into the next request | Official | 2026-12-31 | Guide file, [FAQ](https://openapi.ls-sec.co.kr/community-faq) |
| Result code | `rsp_cd` and `rsp_msg` in the body. The guide's quote example accepts only `00000`, but its order samples show `00040` for an accepted buy and `00156` for an accepted cancel, and `03181` for a price below the lower limit | Official | 2026-12-31 | [Getting started](https://openapi.ls-sec.co.kr/howto-use), [API guide](https://openapi.ls-sec.co.kr/apiservice) |
| Range of success codes | One project treats `00000` to `00999` as success. It reports `00136` for an answered `CSPAQ12200` and `00200` for an empty `CSPAQ13700` | Secondary | 2026-12-31 | [krsec](https://github.com/smallfish06/krsec/blob/HEAD/internal/ls/client.go) |
| A refused order | In the sample of `03181` the output blocks are still present, with an order number of 0 | Official | 2026-12-31 | [API guide](https://openapi.ls-sec.co.kr/apiservice) |
| Gateway errors | `IGW00121` for an invalid token, reported with HTTP 500, and `IGW00201` for too many calls. The portal pages and the guide file list no error codes | Secondary | 2026-12-31 | [stellaria](https://github.com/minhyuk27/stellaria/blob/HEAD/core/ls.py) |
| Types of numbers | The field table declares numbers as `Number` in most queries but as `String` in others, for example the candles of `t8451` and `t8452`. In the order samples `OrdPrc` is a string (`"35000.00"`) although the table says `Number` | Official | 2026-12-31 | Guide file, [API guide](https://openapi.ls-sec.co.kr/apiservice) |

## Limits

| Fact | Value | Confidence | Verified on | Source |
|---|---|---|---|---|
| Calls per second | Stated per API. 10: `t1101`, `t1102`, `t8450`, `CSPAT00601`. 5: `t8407`. 3: `CSPAT00701`, `CSPAT00801`. 2: `t0424`, `t0425`, `t8430`, `t8436`, `t9945`. 1: every chart API, and every account API whose name starts with `C` or `F` | Official | 2026-12-31 | Guide file |
| Whom the limit counts against | App key, account or address | Unverified | | |
| Limits may tighten | Since 2026-12-28 the terms allow the broker to limit calls without a separate notice when a surge of traffic threatens the service | Official | 2026-12-31 | [Notice of 2026-11-27](https://openapi.ls-sec.co.kr/community-notice) |
| Realtime connections | At most 3 per account (app key) since 2026-10-31; before, any number per account and 20 per IP address | Official | 2026-12-31 | [Notice of 2026-10-16](https://openapi.ls-sec.co.kr/community-notice) |
| Realtime subscriptions | A limit of 200 per connection has been announced, without a date. Trades and the order book of one symbol count as two | Official | 2026-12-31 | [Notices of 2026-09-23 and 2026-10-16](https://openapi.ls-sec.co.kr/community-notice) |
| Rate of subscribing | 100 registrations a second per IP address, across all APIs; after the 100th, registrations are refused for a second | Official | 2026-12-31 | [Notice of 2025-03-17](https://openapi.ls-sec.co.kr/community-notice) |

## Market data

| Fact | Value | Confidence | Verified on | Source |
|---|---|---|---|---|
| Venue | `exchgubun`: `K` for KRX, `N` for NXT, `U` for both combined. Anything else is taken as KRX, so a wrong value is not refused | Official | 2026-12-31 | Guide file |
| Quote | `t1102` takes `shcode` and `exchgubun`. `t8407` takes up to 50 symbols at once, joined without a separator, and has no `exchgubun` | Official | 2026-12-31 | Guide file |
| Order book | `t8450` takes `exchgubun` and answers 10 levels a side with the KRX, NXT and combined quantities in separate fields (no prefix, `nxt_`, `unx_`). `t1101` has no `exchgubun` | Official | 2026-12-31 | Guide file |
| Daily candles | `t8451` with `exchgubun`; `t8410` without. By day, week, month or year, up to 500 rows a call (compression, which would allow 2,000, is not offered here), adjusted or not (`sujung`) | Official | 2026-12-31 | Guide file |
| Minute candles | `t8452` with `exchgubun`; `t8412` without. Any number of minutes (`ncnt`), up to 500 rows a call. Since 2026-10-22 `krx_mmk_gubun=Y` restricts them to the KRX regular session. There is no field to choose adjusted prices | Official | 2026-12-31 | Guide file, [Notice of 2026-10-07](https://openapi.ls-sec.co.kr/community-notice) |
| Symbol list | `t8436` returns a whole market with code, standard code, ETF or ETN, kind of security (`bu12gubun`), SPAC flag, price limits, base price and order unit. `t9945` tells whether a symbol trades on NXT (`nxt_chk`) | Official | 2026-12-31 | Guide file |

## Account and orders

| Fact | Value | Confidence | Verified on | Source |
|---|---|---|---|---|
| Positions | `t0424` (positions, purchase amount, valuation, estimated deposit in two days) or `CSPAQ12300` (positions with account totals) | Official | 2026-12-31 | Guide file |
| Deposit and buying power | `CSPAQ12200` and `CSPAQ22200` for the account. `CSPBQ00200` for one symbol at one price: amount and quantity by margin rate, including cash only (`MgnRat100MnyOrdAbleQty`) | Official | 2026-12-31 | Guide file |
| Orders of the day | `t0425`: all, filled or open, with ordered, filled and open quantity and the original order number. `CSPAQ13700` takes a date | Official | 2026-12-31 | Guide file |
| Placing an order | `CSPAT00601`: symbol, quantity, price, side (`1` sell, `2` buy), order type, credit code, condition (none, IOC, FOK) and venue. The answer has the order number in `CSPAT00601OutBlock2.OrdNo` | Official | 2026-12-31 | Guide file |
| Symbol in an order | Live takes the code with or without the prefix `A`; paper trading needs the prefix. ETNs take `Q` | Official | 2026-12-31 | Guide file |
| Order types | `00` limit, `03` market, `05` conditional limit, `06` best, `07` first priority, `12` mid price, `61` pre-market closing price, `81` after-hours closing price, `82` after-hours single price | Official | 2026-12-31 | Guide file |
| Routing | `MbrNo` is `KRX` or `NXT`; anything else, a blank included, goes to KRX. Smart order routing is not offered | Official | 2026-12-31 | Guide file, [Notice of 2025-03-12](https://openapi.ls-sec.co.kr/community-notice) |
| Amending and cancelling | `CSPAT00701` and `CSPAT00801` take the original order number, the symbol and a quantity. An amend has no venue field. The answer has a new order number (`OrdNo`) and the parent's (`PrntOrdNo`) | Official | 2026-12-31 | Guide file |
| Meaning of the amend quantity | | Unverified | | |
| An ID chosen by the caller | No request field for one | Official (by absence) | 2026-12-31 | Guide file |
| Paper trading hours | Paper orders are filled only from 09:00 to 15:30 | Official | 2026-12-31 | [FAQ](https://openapi.ls-sec.co.kr/community-faq) |
| Advice to resend | For the message that a paper order was not processed, the FAQ advises checking the response code and trying again after an interval. hoga does not do this (ADR-0007) | Official | 2026-12-31 | [FAQ](https://openapi.ls-sec.co.kr/community-faq) |
| Private data in answers | Order and account answers repeat the account number (`AcntNo`) and the holder's name (`AcntNm`) | Official | 2026-12-31 | Guide file |

## Realtime

| Fact | Value | Confidence | Verified on | Source |
|---|---|---|---|---|
| Subscribing | A JSON message with `header` (`token`, `tr_type`) and `body` (`tr_cd`, `tr_key`). `tr_type` is `1` and `2` to add and remove account events, `3` and `4` to add and remove market data | Official | 2026-12-31 | Guide file |
| Trades | `S3_` for KOSPI and `K3_` for KOSDAQ on KRX, `NS3` for NXT, `US3` for both combined, which names the venue of each trade in `exchname` | Official | 2026-12-31 | Guide file |
| Order books | `H1_` and `HA_` on KRX, `NH1` for NXT, `UH1` for both combined. `UH1` prefixes the combined quantities with `unt_`, where the query `t8450` uses `unx_` | Official | 2026-12-31 | Guide file |
| Key of a subscription | Six digits for the KRX streams. The NXT and combined streams take 10 characters padded with spaces; the combined one starts with `U`, as in `U078020` and three spaces | Official | 2026-12-31 | Guide file, [Notice of 2025-03-12](https://openapi.ls-sec.co.kr/community-notice) |
| First letter of an NXT key | | Unverified | | |
| Order events | `SC0` accepted, `SC1` filled, `SC2` amended, `SC3` cancelled, `SC4` refused. They need no key. All carry the account number, and all but `SC0` the holder's name | Official | 2026-12-31 | Guide file |
| Market status | `JIF` sends the opening and closing of each market, NXT included | Official | 2026-12-31 | Guide file |
| Resetting connections | `POST /websocket/session/clear`, once a second, forcibly resets the realtime connections | Official | 2026-12-31 | Guide file |
| Keepalive, the answer to a subscription, and what happens to a connection when its token expires | | Unverified | | |

## The documents themselves

| Fact | Value | Confidence | Verified on | Source |
|---|---|---|---|---|
| Unreliable examples | The order and balance examples on the getting started page use `tr_id`, `CSPAT00101` and `CANO`, none of which the guide file has for these APIs, and send the balance query as a `GET`. The guide file is the one to follow | Official (contradictory) | 2026-12-31 | [Getting started](https://openapi.ls-sec.co.kr/howto-use), guide file |
| Automated reading | The portal reset all four connections tried with `curl`; the pages were read in a browser | Measured (portal) | 2026-12-31 | |
| Official repository | None found on GitHub | Official (by absence) | 2026-12-31 | |
| Terms of use | One set of terms for all API services has applied since 2026-12-28, and changes to the service are announced 7 days ahead instead of 15. The full text was not read, so the terms for redistributing the guide file or generating code from it are not known | Official | 2026-12-31 | [Notice of 2026-11-27](https://openapi.ls-sec.co.kr/community-notice) |

## Impact on hoga

- **A live key given to a paper client is not stopped by the address.** With KIS and Kiwoom a key of the wrong environment fails, because each environment has its own host. Here it would place real orders. The types separate `Credentials::paper` from `Credentials::live` (ADR-0006), but nothing checks that the value is really a paper key. Before orders are implemented, a way to check it against the server has to be found and measured; `FOCCQ33600` is the first candidate. This needs a decision, and probably an ADR.
- The account number is not an input, so the account handle has nothing to be created from. Whether the API still has one is a decision to make.
- There is no smart order routing: `Routing::Krx` and `Routing::Nxt` can be supported and consolidated routing cannot, the opposite of Toss Securities.
- Success cannot be judged by `00000` alone. Reading an accepted order (`00040`) as an error would invite the caller to place it again. The order number has to be read together with the code.
- An unknown venue is silently treated as KRX, so hoga must only ever send the documented values.
- Limits are per API, and all chart queries are at one call a second.
- Subscribing to KRX trades needs to know whether a symbol is on KOSPI or KOSDAQ, as the two have different streams. The combined and NXT streams do not.
- Answers and order events carry the account number and the holder's name, which must stay out of logs and errors (ADR-0011).
- With no official repository and a portal that refuses `curl`, the daily watch (ADR-0019) does not cover LS Securities as it stands. The guide file has a version number to compare by hand.

## To measure with a paper key

1. What `FOCCQ33600` answers for a paper key, and whether another query tells the environment as well.
2. The lifetime of a token, the name of its field, and whether a new token invalidates the previous one.
3. The codes and HTTP statuses for an expired token, too many calls and an unknown symbol.
4. The success codes of a sell and an amend, and the meaning of the amend quantity.
5. Keepalive, the answer to a subscription, the key of an NXT stream, and the order events of one order.
