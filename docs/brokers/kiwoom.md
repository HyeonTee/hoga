# Kiwoom Securities

- Developer portal: <https://openapi.kiwoom.com>
- API guide: <https://openapi.kiwoom.com/guide/apiguide>
- Official repository: <https://github.com/Kiwoom-Securities/Kiwoom-REST-API> (Apache-2.0)

See the [README](README.md) for what the confidence levels mean. Values marked `Official` come from the API guide on the portal and from the official repository (latest commit as of 2026-12-03): its API contract file `kiwoom/_data/kiwoom_api_spec.json`, its `.env.example` and its Python runtime under `kiwoom/core/`. Facts read from the runtime's code describe what Kiwoom's own client does, so they are measured on the paper server before hoga relies on them.

Neither the contract file nor any code is copied; only facts are written down (ADR-0013). Kiwoom calls each API a "TR" and identifies it with an API ID such as `ka10001`.

Nothing in this document has been measured on the live server yet.

## Endpoints

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Live REST | `https://api.kiwoom.com` | Official, Measured (live) | 2026-12-26 |
| Paper trading REST | `https://mockapi.kiwoom.com` | Official, Measured (paper) | 2026-12-22 |
| Live WebSocket | `wss://api.kiwoom.com:10000` | Official, Measured (live) | 2026-12-26 |
| Paper trading WebSocket | `wss://mockapi.kiwoom.com:10000` | Official | 2026-12-22 |
| WebSocket path | `/api/dostk/websocket` for every domestic realtime item | Official | 2026-12-22 |
| WebSocket encryption | TLS (`wss://`), unlike KIS | Official | 2026-12-22 |
| Scope of the API | 337 APIs: Korean stocks (KRX and NXT), gold spot, and US stocks | Official | 2026-12-22 |

## Applying and keys

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| What a key belongs to | One account. The portal issues an app key and app secret per registered account, and order requests carry no account number | Official; that no request carried an account number is Measured (paper) | 2026-12-22 |
| Keys for paper trading and live | Issued separately, on separate portal pages | Measured (portal) | 2026-12-22 |
| Paper trading account | Created by applying for "상시모의투자" on the Kiwoom site (stocks: 1, 2 or 3 months; 1,000,000 to 500,000,000 won), then registered on the portal to get a key | Measured (portal) | 2026-12-22 |
| Paper key expiry | The day the paper trading period ends (3 months at most) | Measured (portal) | 2026-12-22 |
| Live key expiry | One year after the application | Measured (portal) | 2026-12-22 |
| Showing the key | Live: the key and secret can be downloaded once, then the download is disabled. Paper: copy buttons | Measured (portal) | 2026-12-22 |
| Allowed IP addresses | Authentication works only from registered IP addresses, up to 10. The address of the PC that registered the account is added automatically | Official (portal text) | 2026-12-22 |
| Inactivity | The portal warns that access may be blocked after 3 months without trades, until the user applies again | Official (portal text) | 2026-12-22 |
| Paper trading order password | Fixed at `0000`. No API request carries it | Official (portal text) | 2026-12-22 |

## Authentication

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Token issuance | `POST /oauth2/token` (`au10001`) with a JSON body: `grant_type` = `client_credentials`, `appkey`, `secretkey`. Note the field name `secretkey` | Official, Measured (paper) | 2026-12-22 |
| Issuance response | `token`, `token_type` (`Bearer`; the guide's example shows `bearer`), `expires_dt` (`YYYYMMDDHHmmss`, Korean time), `return_code`, `return_msg` | Measured (paper) | 2026-12-22 |
| Token lifetime | 24 hours: `expires_dt` was exactly 24 hours after the request, to the second (1 token) | Measured (paper) | 2026-12-22 |
| Token length | 86 characters (1 token) | Measured (paper) | 2026-12-22 |
| Token revocation | `POST /oauth2/revoke` (`au10002`) with `appkey`, `secretkey`, `token` | Official | 2026-12-22 |
| Sending the token | `authorization: Bearer <token>` header | Official, Measured (paper) | 2026-12-22 |
| Token and IP address | Error `8010` exists: the IP that requested the service differs from the IP the token was issued to | Official | 2026-12-22 |
| Token and mode | Errors `8030` and `8031` exist: a live key or token used on paper, or the reverse | Official | 2026-12-22 |
| Issuance limit | The guide lists 5 calls per second for `au10001` | Official | 2026-12-22 |
| Requesting issuance again while a token is valid | 25 minutes after issuance: the same token with the same `expires_dt`. 5 minutes before the expiry: a **new** token, with an `expires_dt` 24 hours after that request. Requests 4 and 7 minutes after that one returned that new token again. Where between the two the answer changes is not known | Measured (paper) | 2026-12-23 |
| The old token after issuance is requested again | While the same token comes back it is still accepted. Once a new token has been issued the old one is refused, although its own `expires_dt` has not passed: a token that worked 16 minutes earlier got `8005` one second after the issuance that returned a new token, 5 minutes before its expiry. It was not called in the seconds just before that issuance | Measured (paper) | 2026-12-23 |
| Two issuance requests in a row | The second, sent immediately after the first, got HTTP 429 with `return_code` as the **string** `"5"` and `허용된 요청 개수를 초과하였습니다[1700:허용된 API 요청 개수를 초과하였습니다. 유량=au10001, API ID={1}]` (the placeholders are the server's) | Measured (paper) | 2026-12-22 |
| Wrong app key or secret | HTTP **200**, `return_code` `3`, `인증에 실패했습니다[8001:App Key와 Secret Key 검증에 실패했습니다]` | Measured (paper) | 2026-12-22 |
| `api-id` header on issuance | Not needed: issuance succeeded without it | Measured (paper) | 2026-12-22 |
| Notification on issuance | | Unverified | |
| Behaviour at the expiry time | The replaced token got HTTP 200, `return_code` `3`, `[8005:Token이 유효하지 않습니다]` 5 seconds before its `expires_dt` and 5 seconds, 30 seconds and 2 minutes after it: the same answer as for any invalid token, with nothing that says it expired. How a token that was never replaced is answered at its expiry was not seen, because the issuance 5 minutes earlier replaced it | Measured (paper) | 2026-12-23 |
| One token per key | Every issuance request after the new token came back returned that same token, so a key had one valid token at a time (3 requests) | Measured (paper) | 2026-12-23 |
| Refresh margin in Kiwoom's own client | Refreshes 600 seconds before expiry by default | Official (runtime code) | 2026-12-22 |

## Requests and responses

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Method and format | Every API is `POST` with a JSON body, `Content-Type: application/json;charset=UTF-8`. Queries are `POST` too | Official, Measured (paper) | 2026-12-22 |
| Selecting the API | The `api-id` header. Several APIs share one URL: buy, sell, amend and cancel all use `/api/dostk/ordr` | Official | 2026-12-22 |
| URL groups seen | `/api/dostk/stkinfo` (symbol information), `/api/dostk/mrkcond` (market data), `/api/dostk/chart`, `/api/dostk/acnt` (account), `/api/dostk/ordr` (orders) | Official | 2026-12-22 |
| Paging | Response headers `cont-yn` (`Y` when more data exists) and `next-key`. The next request sends both back as request headers with the same body | Official, Measured (paper) | 2026-12-22 |
| Response headers | `api-id`, `cont-yn`, `next-key`, `resp-cnt`, `user-data`. `resp-cnt` was `600` on a 600-row page and `0` on single-record responses | Measured (paper) | 2026-12-22 |
| Value types | Every value in a body is a string, except `return_code`, which is a JSON number | Official, Measured (paper) | 2026-12-22 |
| Signed prices | Many prices carry a `+` or `-` prefix that shows the direction against the previous close, not a negative value: `cur_prc` `-178300` with `pred_pre` `-7300`. A price equal to the base price has no sign | Measured (paper) | 2026-12-22 |
| Padded numbers | Account figures are left-padded with zeros to a fixed width (15 or 12 digits), with the sign included in the width | Official; widths Measured (paper) | 2026-12-22 |
| Response time | 0.03 to 0.08 s per query, outside the first connection (11 calls, market hours) | Measured (paper) | 2026-12-22 |

## Error responses

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Success | `return_code` `0` with a `return_msg` | Measured (paper) | 2026-12-22 |
| Failure with HTTP 200 | Business and authentication failures arrive as HTTP 200 with a non-zero `return_code` | Measured (paper) | 2026-12-22 |
| `return_code` is coarse | It is a small category number, and the detailed code is embedded in `return_msg` as `[NNNN:text]`. Seen: `3` with `[8005:…]` (invalid token), `1` with `[1504:…]` (API ID not supported at this URL), `5` with `[1700:…]` (rate limit) | Measured (paper) | 2026-12-22 |
| `return_code` type | Kiwoom's own client accepts both a number and a numeric string, and says the server emits either depending on the endpoint. API responses carried numbers; the 429 of token issuance carried the string `"5"` | Official (runtime code), Measured (paper) | 2026-12-22 |
| Invalid token | HTTP 200, `return_code` `3`, `인증에 실패했습니다[8005:Token이 유효하지 않습니다]` | Measured (paper) | 2026-12-22 |
| Codes that mean "issue a new token" in Kiwoom's client | `8005`, `8031`, `8103`, either as `return_code` or embedded in the message; also HTTP 401 | Official (runtime code) | 2026-12-22 |
| Unknown symbol | **No error.** `ka10001` for `999999` returned HTTP 200, `return_code` `0`, and every field as an empty string. Error `1902` (no symbol information) exists in the list but was not returned | Measured (paper) | 2026-12-22 |
| Empty account result | `return_code` `0` with an empty list and a message such as `모의투자 해당조회내역이 없습니다.` | Measured (paper) | 2026-12-22 |
| Published error codes | 37 codes: `15xx` request validation, `1687` recursive call, `1700` to `1702` rate limits, `19xx` symbol errors, `80xx` keys and tokens, `8040`/`8050` device authentication, `8104` not supported on paper trading, `8200` not supported for corporate customers | Official | 2026-12-22 |

## Rate limits

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Documented limit | The guide lists a limit per API. `au10001` shows 5 calls per second | Official | 2026-12-22 |
| Kinds of limit | Three error codes: `1700` per API, `1701` total, `1702` per group of APIs | Official | 2026-12-22 |
| Limit exceeded | HTTP **429**, `return_code` `5`, `허용된 요청 개수를 초과하였습니다[1700:허용된 API 요청 개수를 초과하였습니다. 유량=1, API ID=ka10001]` | Measured (paper) | 2026-12-22 |
| Paper limit for `ka10001` | The message reports `유량=1`. The third `ka10001` call inside about 0.2 s was rejected. The window length is not known | Measured (paper) | 2026-12-22 |
| Paper limit for `ka10081` | A second call about 0.1 s after the first was rejected with 429 | Measured (paper) | 2026-12-22 |
| Paper limit over time for `ka10001` | Not a clean window. Six calls each, by spacing: 0.2 s and 0.3 s gave 2 accepted, 2 rejected, 2 accepted; 0.5 s and 0.7 s gave 4 accepted, 1 rejected, 1 accepted; 1.0 s gave all 6 accepted. Twelve calls 0.1 to 0.2 s apart: 5 accepted in 2 seconds | Measured (paper) | 2026-12-22 |
| Rejected calls | Do not extend the block: accepted calls appeared between rejected ones in a continuous burst | Measured (paper) | 2026-12-22 |
| Independence of APIs | Four different APIs called back to back all succeeded, so the paper limit is per API | Measured (paper) | 2026-12-22 |
| Headers on a 429 | No `Retry-After` and no limit headers | Measured (paper) | 2026-12-22 |
| Live limits, and the total and group limits | | Unverified | |

## Accounts

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Account number format | 10 digits. The last 2 are Kiwoom's own classification | Official, Measured (paper) | 2026-12-22 |
| Account of a token | `ka00001` (`/api/dostk/acnt`, empty body) returns `acctNo`, the account the token belongs to. For a stock paper account it was the 8-digit number shown on the portal followed by `11` | Measured (paper) | 2026-12-22 |
| Balance | `kt00018` with `qry_tp` (`1` merged, `2` individual) and `dmst_stex_tp` (`KRX` or `NXT`). Totals plus the list `acnt_evlt_remn_indv_tot` | Official; empty account Measured (paper) | 2026-12-22 |
| Symbol code in a position | A one-letter prefix plus the 6-character code: `A` stock, `J` ELW, `Q` ETN | Official | 2026-12-22 |
| Deposit | `kt00001` with `qry_tp` (`3` estimated, `2` normal). Includes `entr` (deposit) and `ord_alow_amt` (orderable amount) | Official | 2026-12-22 |
| Buying power | `kt00010` with symbol, side and price. Returns orderable amount and quantity per margin rate (20, 30, 40, 50, 60, 100 %) | Official | 2026-12-22 |

## Buying power and balance

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Buying power | `kt00011` at `/api/dostk/acnt`, body `stk_cd` and `uv` (price). Flat response: `stk_profa_rt`, `profa_rt`, `aplc_rt` (`20%`), then for each margin rate of 20, 30, 40, 50, 60 and 100 percent `profa_Nord_alow_amt`, `profa_Nord_alowq` and two reuse amounts, then `min_ord_alow_amt`, `min_ord_alowq` (without margin buying), `entr`, `repl_amt`, `uncla`, `ord_pos_repl`, `ord_alowa` | Measured (paper) | 2026-12-22 |
| Number format in account responses | Padded with zeros on the left to a fixed width: `000009965000` (12) in `kt00011` and `kt00004`, 15 in `kt00018` and `kt00001`. A negative quantity in `kt00011` had `-` in place of the first zero (`-00000000279`); negative amounts have not been seen yet. Rates are `0.00` in `kt00004` and `000000000.00` in `kt00018` | Measured (paper) | 2026-12-22 |
| Buying power figures | With a deposit of 10,000,000 and nothing held: `ord_alowa` and `min_ord_alow_amt` 9,965,000; `profa_100ord_alow_amt` 10,000,000; `profa_20ord_alow_amt` 50,000,000. At `uv` 178900 `min_ord_alowq` was 55 and `profa_20ord_alowq` 279 | Measured (paper) | 2026-12-22 |
| Applied margin rate | `aplc_rt` was `20%` for `005930`, `000660` and `035720` and `40%` for the ETF `0000J0`, with `profa_rt` `40%` both times | Measured (paper) | 2026-12-22 |
| Buying power without a price | `uv` missing, empty, `0` or not a number: success, with the amounts filled and every quantity `0`. A negative `uv` gave negative quantities. `178950` (off the tick size), `300000` (above the upper limit), `178900.0` and `000178900` were all answered | Measured (paper) | 2026-12-22 |
| Buying power for an unknown symbol | `999999`, `AAPL` and `005930_NX`: HTTP 200, `return_code` `20`, `return_msg` `[2000](RC7006:모의투자 조회실패)`. The message does not have the `[NNNN:text]` shape. `A005930` was accepted | Measured (paper) | 2026-12-22 |
| `kt00010` | Failed with the same `return_code` `20` message for every input tried, valid ones included | Measured (paper) | 2026-12-22 |
| Balance queries with nothing held | `kt00018` (`qry_tp` `1` or `2`, `dmst_stex_tp` `KRX` or `NXT`, both required; `SOR` is refused with `1517`): totals and an empty `acnt_evlt_remn_indv_tot`, `return_msg` `모의투자 해당조회내역이 없습니다.` with `return_code` `0`. It has no deposit field. `kt00004` has `entr`, `d2_entra`, `aset_evlt_amt` and an empty `stk_acnt_evlt_prst`. `kt00001` has the deposit in detail | Measured (paper) | 2026-12-22 |
| Rows of a balance response | After one share of `005930` was bought at 185,250: `kt00018` had one row in `acnt_evlt_remn_indv_tot` with `stk_cd` `A005930`, `stk_nm`, `rmnd_qty` and `trde_able_qty` `000000000000001`, `pur_pric` and `pur_amt` `000000000185250`, `cur_prc` `000000185200` (12 digits), `evlt_amt`, `evltv_prft` `-00000000001699`, `prft_rt` `-00000000.92`, `pur_cmsn` and `sell_cmsn` `640` each, `tax` `369`, `sum_cmsn` `1280`, `tdy_buyq` `1`, `poss_rt` `000000100.00`, `crd_tp` `00`. `qry_tp` `1` and `2` gave the same row, and so did `KRX` and `NXT` apart from the price moving between calls | Measured (paper) | 2026-12-23 |
| Negative amounts | `-` in place of the first zero, the width unchanged: `-00000000001699`, and `-00000000.92` for a rate | Measured (paper) | 2026-12-23 |
| What the balance figures include | `evlt_amt` in `kt00018` is quantity times price. `evltv_prft` is that less the purchase amount, both fees and the tax (185,200 - 185,250 - 1,280 - 369). `prsm_dpst_aset_amt` (9,998,299) is likewise after the costs of selling. `tot_evlt_pl` (-1,701) differed from the one row by 2 won in one answer and matched it in a later one | Measured (paper) | 2026-12-23 |
| Deposit after a purchase | `entr` stayed 10,000,000 in `kt00004`, `kt00001` and `kt00011`. `d2_entra` became 9,814,110 (less the purchase and its fee of 640), and `d1_entra` stayed 10,000,000. In `kt00001`, `profa_ch` was 37,050 (20% of the purchase), `ord_alow_amt` 9,814,110, `d2_buy_exct_amt` 185,890 and `d2_slby_exct_amt` `-00000000185890` | Measured (paper) | 2026-12-23 |
| `kt00004` after a purchase | `tot_est_amt` 185,200 (quantity times price), `aset_evlt_amt` 9,814,110 (equal to `d2_entra`, without the position), `prsm_dpst_aset_amt` as in `kt00018`. Its row has `avg_prc`, `evlt_amt` 183,551 (after fees and tax, unlike `kt00018`), `pl_amt`, `pl_rt` `-0.9171` (four decimals) and no orderable quantity. `acnt_nm` and `brch_nm` were empty | Measured (paper) | 2026-12-23 |
| Paging of the balance | Every answer had `cont-yn` `N` and an empty `next-key`. The account held one position, so the size of a page is not known | Measured (paper) | 2026-12-23 |

## Venues and orders

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Venue in a symbol code | Market data APIs take the venue as a suffix: `039490` KRX, `039490_NX` NXT, `039490_AL` consolidated (the guide calls it SOR) | Official; `_NX` Measured (paper) | 2026-12-22 |
| Venue in an order | `dmst_stex_tp`: `KRX`, `NXT` or `SOR` | Official | 2026-12-22 |
| Venue in an order query | `stex_tp`: `0` consolidated, `1` KRX, `2` NXT | Official | 2026-12-22 |
| Buy and sell | `kt10000` and `kt10001` at `/api/dostk/ordr`: `dmst_stex_tp`, `stk_cd`, `ord_qty`, `ord_uv` (price, empty for market), `trde_tp`, `cond_uv` | Official | 2026-12-22 |
| Order types (`trde_tp`) | `0` limit, `3` market, `5` conditional limit, `6` best limit, `7` first limit, `10`/`13`/`16` IOC, `20`/`23`/`26` FOK, `28` stop limit, `29` to `31` mid-price, `61` pre-market after-hours, `62` after-hours single price, `81` post-market after-hours | Official | 2026-12-22 |
| Order response | `ord_no` (7 digits) and `dmst_stex_tp`. A market buy of one share on KRX answered in 0.09 s with `ord_no` `0057751`, `dmst_stex_tp` `KRX`, `return_code` `0` and `return_msg` `모의투자 매수주문완료`, with `cont-yn` `N` and an empty `next-key` in the headers | Official, Measured (paper) | 2026-12-23 |
| Amend | `kt10002`: `orig_ord_no`, `stk_cd`, `mdfy_qty` (`0` means all that remains), `mdfy_uv`, `mdfy_cond_uv`. Returns the new `ord_no` and `base_orig_ord_no` | Official | 2026-12-22 |
| Cancel | `kt10003`: `orig_ord_no`, `stk_cd`, `cncl_qty` (`0` means all that remains). Returns the new `ord_no` and `base_orig_ord_no` | Official | 2026-12-22 |
| A client-chosen order identifier | None in the request. An order can only be found afterwards by symbol, side, quantity, price and time | Official | 2026-12-22 |
| Open orders | `ka10075` at `/api/dostk/acnt`. Rows carry `ord_no`, `orig_ord_no` (`0000000` when there is none), `ord_stt` (status text), `ord_qty`, `oso_qty` (open quantity), `io_tp_nm` (side text), `tm` | Official; empty result Measured (paper) | 2026-12-22 |
| Filled orders | `ka10076`. With `ord_no` set, returns fills older than that order | Official | 2026-12-22 |
| Order history with detail | `kt00007` and `kt00009` | Official (names only) | 2026-12-22 |
| Order status and side | Korean text, not codes: status `접수`, `체결`, `확인`, `취소`, `거부`; side such as `+매수`, `-매도`, `매수정정`, `매도취소` | Official | 2026-12-22 |
| Behaviour of orders on the paper server | A market buy at 09:37 was in the balance 3 seconds later, bought at 185,250 while the last price was 185,200. A market sell at 14:18 was filled at 180,800 within 3 seconds. A limit buy at 160,000 with the price near 181,000 stayed open | Measured (paper) | 2026-12-23 |
| Limit order response | A limit buy (`trde_tp` `0`, `ord_uv` `160000`) answered like the market buy: `ord_no`, `dmst_stex_tp` `KRX`, `return_msg` `모의투자 매수주문완료`. A sell answered `모의투자 매도주문완료` | Measured (paper) | 2026-12-23 |
| Amend response | `kt10002` with `mdfy_qty` `1` and a new price, and again with `mdfy_qty` `0` (all that remains): `ord_no` (a new number), `base_orig_ord_no` (the order amended), `mdfy_qty` `000000000001` (12 digits), `dmst_stex_tp`, `return_msg` `모의투자 정정주문완료` | Measured (paper) | 2026-12-23 |
| An amended order | The amendment replaces the order: afterwards `ka10075` listed only the new number, with `ord_stt` `확인`, `io_tp_nm` `+매수정정`, `orig_ord_no` the old number and the new price. The old number was gone from the open orders | Measured (paper) | 2026-12-23 |
| Cancel response | `kt10003` with `cncl_qty` `0` on the amended order: `ord_no` (a new number), `base_orig_ord_no`, `cncl_qty` `000000000001`, `return_msg` `모의투자 취소주문완료`, and no `dmst_stex_tp`. `base_orig_ord_no` was the number of the first order, not of the amended order that was named in the request. Afterwards `ka10075` was empty | Measured (paper) | 2026-12-23 |
| Refused orders | HTTP 200 with `return_code` `20` and no other field but `return_msg`. Buying more than the cash covers: `[2000](RC4025:모의투자 매수증거금이 부족합니다.)`. Selling more than is held: `[2000](800033:모의투자 매도가능수량이 부족합니다.)`. The shape is `[2000](code:text)`, the one the buying power query uses, not `[NNNN:text]`. A refused order got no order number and appeared in no order query | Measured (paper) | 2026-12-23 |
| Open orders (`ka10075`) row | Plain numbers without padding: `ord_no` `0194428`, `stk_cd` `005930` (no prefix), `ord_stt` `접수`, `ord_qty` `1`, `ord_pric` `160000`, `oso_qty` `1`, `cntr_tot_amt` `0`, `orig_ord_no` `0000000`, `io_tp_nm` `+매수`, `trde_tp` `보통`, `tm` `141813`, `cntr_pric` and `cntr_qty` `0`, `cur_prc` `+181000` (signed), `stex_tp` `1`, `stex_tp_txt` `KRX`, `sor_yn` `N`, `stop_pric` `0`. It also carries `acnt_no`, the account number. `cntr_no`, `tsk_tp`, `unit_cntr_pric` were empty | Measured (paper) | 2026-12-23 |
| Fills (`ka10076`) row | One row per filled order, newest first: `ord_no`, `stk_cd` `005930`, `io_tp_nm` `+매수` or `-매도`, `ord_pric` `0` for a market order, `ord_qty`, `cntr_pric` `185250`, `cntr_qty` `1`, `oso_qty` `0`, `tdy_trde_cmsn` `640`, `tdy_trde_tax` `0` (`361` for the sell), `ord_stt` `체결`, `trde_tp` `시장가`, `orig_ord_no` `0000000`, `ord_tm` `093737`, `stex_tp` `1`. Orders that were not filled, the amendment and the cancellation did not appear | Measured (paper) | 2026-12-23 |
| Order history (`kt00007`, `qry_tp` `1`) row | Every accepted order of the day, oldest first, the amendment and the cancellation as rows of their own: `ord_no`, `stk_cd` `A005930` (prefixed), `trde_tp` `시장가` or `보통가`, `crd_tp` `보통매매`, `ord_qty` and `cnfm_qty` `0000000001` (10 digits), `ord_uv` `0000160000` (zeros for a market order and for the cancellation), `acpt_tp` `주문완료`, `ord_tm` `14:18:13` (with colons), `ori_ord` (`0000000` when there is none), `io_tp_nm` `현금매수` or `현금매도`, `cntr_qty`, `cntr_uv` `0000185250`, `ord_remnq`, `comm_ord_tp` `모의투자`, `mdfy_cncl` `일반`, `정정` or `취소`, `cnfm_tm`, `dmst_stex_tp` `KRX`. Once amended, the first order had `ord_remnq` 0. The cancellation row had `ori_ord` set to the amended order it named | Measured (paper) | 2026-12-23 |
| Order history with a date | `ord_dt` `20261223` (that day), empty or left out: the same five rows. The day before: an empty list with `모의투자 해당조회내역이 없습니다.`. `qry_tp` `2` gave the rows newest first. `dmst_stex_tp` `KRX` gave the same rows as `%` | Measured (paper) | 2026-12-23 |
| `kt00009` on the paper server | Empty totals and an empty list with `모의투자 해당조회내역이 없습니다.`, even with orders and fills that day | Measured (paper) | 2026-12-23 |
| Balance after selling everything | The position was gone from `kt00018` and `kt00004` at once: no row with a quantity of 0. `entr` stayed 10,000,000 and `d2_entra` became 9,993,919. In `kt00001`, `d2_sel_exct_amt` was 179,809 (the sale less a fee of 630 and a tax of 361) and `d2_slby_exct_amt` `-00000000006081` | Measured (paper) | 2026-12-23 |

## Quote and order book

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Quote | `ka10001` at `/api/dostk/stkinfo`. One record with `cur_prc`, `pred_pre`, `flu_rt`, `trde_qty`, `open_pric`, `high_pric`, `low_pric`, `upl_pric` (upper limit), `lst_pric` (lower limit), `base_pric`, and company figures | Measured (paper) | 2026-12-22 |
| Quote by venue | `stk_cd` `005930` is KRX, `005930_NX` is NXT and `005930_AL` is consolidated. The response echoes `stk_cd` with the suffix. Volume (`trde_qty`) of the consolidated quote was close to the sum of the other two | Measured (paper) | 2026-12-22 |
| Direction prefix on prices | `cur_prc`, `open_pric`, `high_pric`, `low_pric`, `upl_pric` and `lst_pric` carry `+` or `-` against the previous close, and no prefix when equal to it. `base_pric` had none. `pred_pre` and `flu_rt` are signed values (`+125`, `-4.04`) | Measured (paper) | 2026-12-22 |
| No turnover in the quote | `ka10001` has `trde_qty` but no cumulative turnover | Measured (paper) | 2026-12-22 |
| Symbol not traded on a venue | `0000J0` (an ETF) answered on KRX; `0000J0_NX` came back as a success with every field empty, the same as the nonexistent `999999` and as `AAPL` | Measured (paper) | 2026-12-22 |
| No time in the quote | `ka10001` has no field for the time of the last trade | Measured (paper) | 2026-12-22 |
| Direction code | `pre_sig`: `1` upper limit, `2` up, `3` unchanged, `4` lower limit, `5` down | Official | 2026-12-22 |
| Order book | `ka10004` at `/api/dostk/mrkcond`. Ten levels per side as flat fields, plus `bid_req_base_tm` | Measured (paper) | 2026-12-22 |
| Order book time | `bid_req_base_tm` was `144039`, a time (`HHmmss`). The guide describes it as `YYYYMMDD` | Measured (paper), differs from Official | 2026-12-22 |
| Order book field names | The best level is named differently from the rest: `sel_fpr_bid`/`sel_fpr_req` and `buy_fpr_bid`/`buy_fpr_req`, then `sel_2th_pre_bid` to `sel_10th_pre_bid` | Official | 2026-12-22 |
| Order book by venue | The same `stk_cd` suffixes as the quote (`_NX`, `_AL`). The response has no `stk_cd`, so it does not say which symbol it is for | Measured (paper) | 2026-12-22 |
| Order book prices | Signed with the direction prefix (`-179000`). Quantities and the totals `tot_sel_req`, `tot_buy_req` are unsigned | Measured (paper) | 2026-12-22 |
| Order book fields that share a prefix | `sel_2th_pre_req_pre` to `sel_10th_pre_req_pre` and `sel_1th_pre_req_pre` (changes of the quantities), `tot_sel_req_jub_pre`, `ovt_sel_req`, and the same for `buy` | Measured (paper) | 2026-12-22 |
| Unfilled order book levels | Price `0` and quantity `0`. At 15:38 the NXT and consolidated books of `005930` held 3 levels per side. At about 15:45 the KRX book held none and both totals were `0` | Measured (paper) | 2026-12-22 |
| Order book of an unknown symbol | `999999` and `0000J0_NX` came back as a success with every field an empty string, `bid_req_base_tm` included | Measured (paper) | 2026-12-22 |

## Candles

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| APIs | All at `/api/dostk/chart`: `ka10079` tick, `ka10080` minute, `ka10081` daily, `ka10082` weekly, `ka10083` monthly, `ka10094` yearly | Official | 2026-12-22 |
| Daily request | `stk_cd`, `base_dt` (the newest day wanted), `upd_stkpc_tp` (`1` adjusted prices) | Measured (paper) | 2026-12-22 |
| Daily page | 600 rows, newest first, in `stk_dt_pole_chart_qry`. `cont-yn` `Y` with a `next-key` | Measured (paper) | 2026-12-22 |
| Daily prices | Unsigned in the daily response (`cur_prc` `178400`), although `ka10001` signs the same price | Measured (paper) | 2026-12-22 |
| Minute request | `stk_cd`, `tic_scope` (`1`, `3`, `5`, `10`, `15`, `30`, `45`, `60` minutes), `upd_stkpc_tp`, optional `base_dt` | Official, Measured (paper) | 2026-12-22 |
| Minute page | 900 rows, newest first, in `stk_min_pole_chart_qry`. One page reached back into the previous trading day, so minute data is not limited to today | Measured (paper) | 2026-12-22 |
| Minute prices | Signed (`cur_prc` `-178400`). `cntr_tm` is `YYYYMMDDHHmmss` | Measured (paper) | 2026-12-22 |
| Fields beyond the guide | Rows also carried `upd_stkpc_tp`, `upd_rt` and, for minutes, `acc_trde_qty` | Measured (paper) | 2026-12-22 |
| Second daily page | Sending `cont-yn: Y` and the `next-key` with the same body returned the next 600 rows with no overlap: the first page ended at `20240705`, the second ran from `20240704` to `20220125` and offered a further `next-key` | Measured (paper) | 2026-12-22 |
| Weekly, monthly and yearly requests | The same body as daily. Lists `stk_stk_pole_chart_qry` (300 rows a page), `stk_mth_pole_chart_qry` (240) and `stk_yr_pole_chart_qry` (30). Rows have the daily fields; yearly rows lack `pred_pre` | Measured (paper) | 2026-12-22 |
| Turnover unit | `trde_prica` is in millions of won in the daily response and in won in the weekly, monthly and yearly ones | Measured (paper) | 2026-12-22 |
| Date of a weekly, monthly or yearly row | `dt` is the first trading day of the period: `20261214` for a week, `20261201` for a month, `20260102` for a year. KIS gives the last trading day for months and years | Measured (paper) | 2026-12-22 |
| Weekly row cut off at `base_dt` | The row of the week of 2026-12-14 had a different volume with `base_dt` `20261215` than with `20261218`: it holds the trading up to `base_dt`. Monthly (`base_dt` `20261105`) and yearly (`20250601`) rows held the whole period | Measured (paper) | 2026-12-22 |
| `stk_cd` in a candle response | Echoes the request, suffix included, even for an unknown symbol | Measured (paper) | 2026-12-22 |
| `base_dt` on a day without trading | A weekend returns rows from the trading day before. A future day up to `20261231` was answered like today; `20270104` got the empty row | Measured (paper) | 2026-12-22 |
| No data | One row with every field an empty string, and `cont-yn` `N`. The same for an unknown symbol (`999999`), an untraded venue (`0000J0_NX`) and a `base_dt` before any data (`19700101`), so the three cannot be told apart | Measured (paper) | 2026-12-22 |
| Candles by venue | `_NX` daily rows went back to `20250324` (429 rows, no next page). `_AL` daily rows page with a `next-key` | Measured (paper) | 2026-12-22 |
| Minute `cntr_tm` | The start of the minute. On KRX code `005930`: first `090000`, last regular `151900`, then `153000` (closing auction) and `153500`; 2026-12-18 had 622 rows up to `195900` | Measured (paper) | 2026-12-22 |
| Minute `base_dt` | The newest day wanted. A Saturday or tomorrow falls back to the latest trading day. Paging with the `next-key` continues into earlier days. `20251222`, one year back, returned data | Measured (paper) | 2026-12-22 |
| Daily close against KIS | For KRX `005930` on 2026-12-18 Kiwoom's daily row closed at `177800` and KIS's at `178100`, both on paper servers. The next row gives the reason | Measured (paper) | 2026-12-22 |
| Daily close is not the regular-session close | For recent days the close of a daily row is the close of that day's last minute row (`195900`), not the price of the closing auction at `153000`. KRX `005930` on 2026-12-22: minute row `153000` closed at `178900`, minute row `195900` at `177600`, and the daily row closed at `177600` with a low of `177500`; the exchange's own close for the day was `178900`. On 2026-12-18 the three values were `178100`, `177800` and `177800`. The high and low of the daily row take in the trading after `153000` as well | Measured (paper) | 2026-12-23 |
| How far back the late close reaches | Against the exchange's closes (public data of the Financial Services Commission) over 2020-01-02 to 2026-12-22, 53 symbols: every daily close before 2026-09-14 agreed, and from that day on most differed (61 of 67 trading days for `005930`, by up to 3.4%). Open and volume agreed on every day. A symbol with no trading after the close had no difference. Whether the boundary moves with the date of the query is not known | Measured (paper) | 2026-12-23 |
| What the adjusted price does | Over the same 53 symbols and 89 adjustments, earlier prices are restated by the ratio of the day's base price to the previous close, and for a split or reverse split by the ratio of the listed shares. A symbol that reopens after a halt at a base price set by its own opening trade is restated so that the previous close equals that open | Measured (paper) | 2026-12-23 |
| How far back each query reaches | | Unverified | |

## Symbol list

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| API | `ka10099` at `/api/dostk/stkinfo` with `mrkt_tp`: `0` KOSPI, `10` KOSDAQ, `30` K-OTC, `50` KONEX, `60` ETN, `3` ELW, `5` warrants, `6` REITs, `8` ETF and others | Official; `0`, `10`, `30`, `50`, `60`, `3`, `5`, `6` and `8` Measured (paper) | 2026-12-23 |
| Size and paging | One response per market, with `cont-yn: N` and no `next-key`: 2,503 rows (814 KB) for `0`, 1,840 (626 KB) for `10`, 108 for `50`. Each took about 0.2 s | Measured (paper) | 2026-12-23 |
| Fields | `code`, `name`, `listCount`, `auditInfo`, `regDay`, `lastPrice`, `state`, `marketCode`, `marketName`, `upName`, `upSizeName`, `companyClassName`, `orderWarning`, `nxtEnable`. Field names are camel case here, unlike every other API. Every row of every market had the same set | Official, Measured (paper) | 2026-12-23 |
| A field beyond the guide | Every row also carried `kind`: `A` for shares, ETFs, REITs and funds, `Q` for ETNs, `J` for ELWs and warrants | Measured (paper) | 2026-12-23 |
| What `0` returns | Everything listed on KOSPI, told apart by `marketCode`: `0` shares (909 rows, `marketName` `거래소`), `8` ETF (1,207), `60` ETN (353), `6` REITs (22), `90` and `70` other ETNs, `2` infrastructure funds, `4` mutual funds. The 1,207 ETF rows were the same as the answer for `8`. No ELW or warrant was among them | Measured (paper) | 2026-12-23 |
| What `10` and `50` return | Every row had `marketCode` `10` (`코스닥`) or `50` (`KONEX`). SPACs and foreign companies on KOSDAQ are told apart only by `companyClassName` (`스팩`, `외국기업`) | Measured (paper) | 2026-12-23 |
| Codes | Six characters, digits and uppercase letters (`005930`, `0000D0`, `00104K`). Warrants (`5`) had eight (`0036221D`). No code appeared in two of the lists `0`, `10` and `50` | Measured (paper) | 2026-12-23 |
| Standard code | The response has no ISIN | Measured (paper) | 2026-12-23 |
| Numbers | `listCount` is 16 digits and `lastPrice` 8 digits, both padded with zeros on the left and without a sign (the guide says "including a sign"). `regDay` is `YYYYMMDD`, from `19560303` on | Measured (paper) | 2026-12-23 |
| `lastPrice` | Documented as the previous close. At 01:35 KST on 2026-12-23 it was `00185600` for `005930` and `01247000` for `000660`, equal to `base_pric` of the quote at that time, which was the base price of the session of 2026-12-22. One halted symbol had `00000000`, and its quote had `0` for every price | Measured (paper) | 2026-12-23 |
| `auditInfo` | One label per row: `정상`, `관리종목`, `거래정지`, `투자주의`, `투자경고`, `투자주의환기종목`, `단기과열` | Measured (paper) | 2026-12-23 |
| `state` | Labels joined by `|`: a margin rate (`증거금20%` to `증거금100%`), `담보대출`, `신용가능`, `관리종목`, `거래정지` | Measured (paper) | 2026-12-23 |
| Halted and administrative issue together | Of the rows of `0`, `10` and `50`: 118 had `auditInfo` `관리종목` and `state` with `관리종목`; 93 had `auditInfo` `거래정지` and `state` with `관리종목` but not `거래정지`; 33 had `auditInfo` `거래정지` and `state` with `거래정지`. No row had both labels in `state`, and no other combination appeared | Measured (paper) | 2026-12-23 |
| `orderWarning` | `0` none, `1` ETF caution, `2` liquidation trading, `3` short-term overheated, `4` investment risk, `5` investment warning (the guide has a typo here) | Official | 2026-12-23 |
| `orderWarning` against `auditInfo` | All 15 rows with `단기과열` had `3`. Of the 32 rows with `5`, 25 had `auditInfo` `투자경고` and the others `거래정지`, `관리종목` or `투자주의환기종목`. Rows with `투자주의` had `0`. `2` did not appear | Measured (paper) | 2026-12-23 |
| `nxtEnable` | `Y` or `N` in every row: `Y` for 335 rows of `0` and 260 of `10` | Measured (paper) | 2026-12-23 |
| A market code that does not exist | `99`, `K` and `00` answer HTTP 200 with `return_code` 0 and `list` `null`. An empty or missing `mrkt_tp` answers `return_code` 2 with `[1511:...]` | Measured (paper) | 2026-12-23 |
| One symbol | `ka10100` at the same path takes `stk_cd` and answers with the same fields at the top level | Official, Measured (paper) for `005930` | 2026-12-23 |
| When the list changes to a new trading day, and whether the live server answers the same | | Unverified | |

## Realtime

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Login | After connecting, send `{"trnm":"LOGIN","token":"<access token>"}`. The server answers with a `LOGIN` message whose `return_code` is `0` on success. No separate connection key, unlike KIS | Official (runtime code) | 2026-12-22 |
| Subscribing | `{"trnm":"REG","grp_no":"1","refresh":"1","data":[{"item":["005930"],"type":["0B"]}]}`. `refresh` `1` keeps earlier registrations, `0` replaces them. `REMOVE` unsubscribes | Official | 2026-12-22 |
| Acknowledgement | A message with the request's `trnm`, `return_code` (`0` ok, `1` error) and `return_msg` | Official | 2026-12-22 |
| Data messages | JSON: `trnm` `REAL` and a `data` list of `{type, name, item, values}`, where `values` maps numeric field IDs to strings (`"10"` current price, `"20"` trade time) | Official | 2026-12-22 |
| Keepalive | The server sends `{"trnm":"PING"}`, and the client echoes the same message back. Kiwoom's client turns off WebSocket-level pings | Official (runtime code) | 2026-12-22 |
| Items | `0B` trade, `0D` order book, `0C` best quote, `0A` price, `0H` expected fill, `0s` market open time, `1h` VI, `00` order and fill, `04` balance | Official | 2026-12-22 |
| Order updates (`00`) | Delivered for the account the token belongs to, whatever `item` says. Fields include order number `9203`, status `913`, order quantity `900`, open quantity `902`, original order number `904`, fill price `910`, fill quantity `911`, rejection reason `919`, venue `2134` | Official | 2026-12-22 |
| Encryption of order updates | None beyond TLS. KIS encrypts them with AES | Official | 2026-12-22 |
| Venue in realtime | The same suffix as in queries: `_NX`, `_AL` | Official | 2026-12-22 |
| Handshake | A plain WebSocket upgrade at `/api/dostk/websocket`; the server offers no extension or subprotocol and sends nothing until the client logs in | Measured (paper) | 2026-12-23 |
| Login answer | `{"trnm":"LOGIN","return_code":0,"return_msg":"","sor_yn":"Y"}`; here `return_code` is a JSON number | Measured (paper) | 2026-12-23 |
| Login with a token the server does not accept | `return_code` `805004` and a message that carries `[CODE=8005, MESSAGE=...]`, the REST code for an invalid token. The message says the connection will be closed; it was still open six seconds later | Measured (paper) | 2026-12-23 |
| A request before login | Answered with `return_code` `100013` and ignored; the connection stays open | Measured (paper) | 2026-12-23 |
| Refused requests | The answer repeats the request's `trnm` with a six-digit numeric `return_code` and leaves the connection open: `305005` unknown realtime type, `305007` missing `grp_no`, `105101` empty `data`, `105108` unknown `trnm`, `100001` text that is not JSON (`trnm` is then `""`) | Measured (paper) | 2026-12-23 |
| Symbols the server does not know | `REG` for `999999` or `00593` is acknowledged with `return_code` 0 and then nothing arrives. The acknowledgement does not show that a symbol exists | Measured (paper) | 2026-12-23 |
| Acknowledgements carry no identifier | An acknowledgement has only `trnm`, `return_code` and `return_msg`: nothing ties it to one request, so answers are matched to requests by order | Measured (paper) | 2026-12-23 |
| Unsubscribing | `{"trnm":"REMOVE","grp_no":"1","data":[{"item":[...],"type":[...]}]}` stops exactly the named item and type pairs; `refresh` is not needed. Removing a pair that was never registered is acknowledged with `return_code` 0 | Measured (paper) | 2026-12-23 |
| `refresh` `0` | Drops every earlier registration of the connection's group and keeps only the new one | Measured (paper) | 2026-12-23 |
| Registration limit | 200 items in a group, counted by item whatever the number of types: 100 symbols with two types each left room for exactly 100 more symbols, the 201st was refused with `105118`, and a further type for a registered symbol was accepted. One request may carry all 200. A request that would pass the limit is refused as a whole (`105115` or `105118`), and what was registered before stays | Measured (paper) | 2026-12-23 |
| Request rate | More than five `REG` requests in one second are refused with `105110`; `REMOVE` has the same limit of its own. Requests 250 ms apart were all accepted. A refused request registers or removes nothing | Measured (paper) | 2026-12-23 |
| Several entries in one request | `data` may hold several `{item, type}` entries with different types; one acknowledgement answers the request | Measured (paper) | 2026-12-23 |
| Keepalive timing | The server sends `{"trnm":"PING"}` every 10 seconds, starting 10 seconds after login. A client that echoes none of them receives `{"trnm":"SYSTEM","code":"R10002","message":...}` after 40 seconds, followed by a close frame with code 1000 and reason `Bye` | Measured (paper) | 2026-12-23 |
| One connection for each app key | When a second connection logs in with the same key, the first receives `{"trnm":"SYSTEM","code":"R10001","message":...}` and a close frame (1000, `Bye`). The newer connection wins. A second `LOGIN` on the same connection is answered as a success and changes nothing | Measured (paper) | 2026-12-23 |
| Data message shape | `{"data":[{"values":{...},"type":"0B","name":"주식체결","item":"005930_AL"}],"trnm":"REAL"}`. One message carried one entry in 84% of 1,964 messages and up to five; entries of different types and items share a message. `item` repeats the registered code with its venue suffix | Measured (paper) | 2026-12-23 |
| Trade values (`0B`) | 43 values, the same set in every message. Prices carry a sign for the direction against the previous close (`"10":"+181400"`); trade quantity `15` is signed, `+` for a buy and `-` for a sell; time `20` is `HHmmss` with no date; cumulative volume `13` is in shares and cumulative turnover `14` in millions of won; `9081` names the venue of the trade (`KRX`, `NXT`) | Measured (paper) | 2026-12-23 |
| Trades for a consolidated registration | `005930_AL` delivers the trades of both venues, each with its own venue in `9081`, and cumulative figures summed over both | Measured (paper) | 2026-12-23 |
| Order book values (`0D`) | 139 values, the same set in every message: ten levels on each side (`41`-`50` ask prices, `61`-`70` ask quantities, `51`-`60` bid prices, `71`-`80` bid quantities), totals `121` and `125`, time `21`. Per-venue quantities `6044`-`6087` are filled only for a consolidated registration and are zero otherwise | Measured (paper) | 2026-12-23 |
| Zero written with a space | Several values arrive as `" 0"` and one as `" 50.00"`: a space stands where a sign would be | Measured (paper) | 2026-12-23 |
| Paper server sends market data | Trades and order books arrived for `005930`, `005930_NX` and `005930_AL` at about 13 messages a second around 17:07 KST | Measured (paper) | 2026-12-23 |
| Registering for order updates | `{"item":[""],"type":["00","04"]}` is acknowledged with `return_code` 0, and the updates of every order of the account arrive. It does not count towards the 200 items: it was accepted together with 200 symbols, before and after them, and in one request with symbols. `REMOVE` for the same item and type is acknowledged. Their `item` is the symbol without a venue suffix | Measured (paper) | 2026-12-24 |
| Order update values (`00`) | 34 values, the same set in every message. `9201` account number, `9203` order number, `9001` symbol, `913` status, `900` order quantity, `901` order price (`0` for a market order and a cancel), `902` open quantity, `903` cumulative amount filled, `904` original order number (`0000000` for a new order), `905` kind and side, `906` order type (`보통`, `시장가`), `907` `1` sell or `2` buy, `908` time `HHmmss` with no date, `909` fill number, `910` and `911` price and quantity of the fill, `914` and `915` the same figures in the one fill of each order seen, `938` fee, `939` tax (officially those of the day), `919` rejection reason (`0` when there is none), `2136` whether SOR was used, `2134` venue (`1`) and `2135` its name (`KRX`). `909`, `910`, `911`, `914` and `915` are empty when nothing was filled | Measured (paper) | 2026-12-24 |
| Status and kind of an order update | `913` was `접수` (accepted), `확인` (an amend or a cancel took effect) or `체결` (filled). `905` was `+매수`, `-매도`, `+매수정정` or ` 매수취소`, the last with a leading space | Measured (paper) | 2026-12-24 |
| Updates of a limit order | One entry: `접수` with the whole quantity open | Measured (paper) | 2026-12-24 |
| Updates of an amend | One message with three entries: the amend `접수`, the amend `확인` (both with the number of the amend, the new price and the order it targets in `904`), then the original order again with `902` `0`. That last entry still says `접수` and carries the original's own time in `908`, so only the open quantity shows that the order is gone | Measured (paper) | 2026-12-24 |
| Updates of a cancel | The same three entries: the cancel `접수` with `902` `1`, the cancel `확인` with `902` `0`, then the cancelled order again with its last status (`확인`, as it was an amend), its own time and `902` `0`. `904` of the cancel is the number of the amend it targeted, while the REST answer names the first order in `base_orig_ord_no` | Measured (paper) | 2026-12-24 |
| Updates of a market order | `접수`, then `체결` with `902` `0`, the fill in `910` and `911` and the fee and tax in `938` and `939`. For the buy they came in two messages 0.1 seconds apart, for the sell in one message | Measured (paper) | 2026-12-24 |
| Balance values (`04`, `현물잔고`) | 27 values. They follow each change of a holding: after the buy filled, when the sell was accepted (`933` orderable quantity fell to `0`) and after the sell filled. `930` quantity held, `931` average price, `932` amount bought, `933` orderable quantity, `945` net quantity bought today, `946` `1` sell or `2` buy, `950` profit of the day, `990` realized profit, `991` its rate. The account number is in `9201` | Measured (paper) | 2026-12-24 |
| Statuses of an order update | `913` is one of `접수`, `체결`, `확인`, `취소`, `거부` | Official | 2026-12-24 |
| The update of a rejected order (`919`), of a partial fill and of an order on NXT, and market time (`0s`) messages | Not observed | Unverified | |
| Behaviour when the token expires or is replaced during a connection | | Unverified | |
| Order updates and orders on the live server | | Unverified | |

## Order APIs

Every Kiwoom API is a `POST`, so the request does not tell an order from a query. These are the API IDs of the contract file (commit `9234fda`) that place, amend or cancel an order or request a currency exchange. hoga never sends them as a query, which may be retried (KIWOOM-RAW-8).

| Group | API IDs | Path | Confidence | Verified on |
|---|---|---|---|---|
| Stock orders (buy, sell, amend, cancel) | `kt10000` to `kt10003` | `/api/dostk/ordr` | Official, Measured (paper) | 2026-12-23 |
| Credit orders | `kt10006` to `kt10009` | `/api/dostk/crdordr` | Official | 2026-12-29 |
| Gold spot orders | `kt50000` to `kt50003` | `/api/dostk/ordr` | Official | 2026-12-29 |
| US stock orders | `ust20000` to `ust20003` | `/api/us/ordr` | Official | 2026-12-29 |
| Currency exchange request | `ust31302` | `/api/us/exchange` | Official | 2026-12-29 |

The other IDs that begin with `kt` or `ust` are account queries (`/api/dostk/acnt`, `/api/us/acnt`), the orderable quantity query `ust31490` and the exchange rate queries `ust31300` and `ust31301`.

## Live server

Measured on 2026-12-26 (a Saturday, with the market closed) and, for realtime data, on 2026-12-28 during the regular session, with a live key through `Kiwoom<LiveReadOnly>`, queries and realtime registrations only. No order, amend or cancel was sent. The account held at least one position and had placed no order that day. Every response below was read by the decoders written against the paper server.

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Token and account | A token was issued at `https://api.kiwoom.com` with a live key, and the account query returned one account number of the expected format | Measured (live) | 2026-12-26 |
| Quote and order book | `005930` answered for KRX, NXT (`_NX`) and consolidated (`_AL`). Each order book had 10 levels a side. The consolidated volume was the sum of the other two | Measured (live) | 2026-12-26 |
| Candles | Daily, weekly and monthly candles of `005930` over 40 days: 29, 6 and 1 rows. Yearly: none in that range. Daily NXT candles: 29 rows | Measured (live) | 2026-12-26 |
| Minute candles | `005930` on 2026-12-24: 621 rows for KRX from 09:00 to 19:59 KST, 691 for NXT. None for 2026-12-25, a holiday | Measured (live) | 2026-12-26 |
| Balance | `kt00018` and `kt00004` answered for an account with a position; the position row and the totals were read | Measured (live) | 2026-12-26 |
| Today's orders | `kt00007` answered with no rows | Measured (live) | 2026-12-26 |
| Symbol list | 4,452 symbols, 594 of them tradable on NXT, each with a state | Measured (live) | 2026-12-26 |
| Buying power | Answered for `005930` at 183,900, at 183,950 (off the tick size) and at 235,000 and 235,500 (at and above the upper price limit of the quote) | Measured (live) | 2026-12-26 |
| Buying power below the lower price limit | Refused, unlike on the paper server: HTTP 200, `return_code` `20`, `return_msg` `[2000](571198:매수가격이 하한가보다 낮습니다.)` (the buy price is below the lower price limit). 126,600, the lower limit of the quote at that moment, was refused too; the limit applied may be that of the next session (base 183,900), which would be 128,800 | Measured (live); the reason for 126,600 is an inference | 2026-12-26 |
| Unknown symbol | The quote of `999999` came back with empty fields, as on paper. Buying power for it was refused with `return_code` `20` | Measured (live) | 2026-12-26 |
| Realtime | Connecting to `wss://api.kiwoom.com:10000`, logging in with the token and registering trades, order books and order updates all succeeded. No data arrived in 5 seconds with the market closed | Measured (live) | 2026-12-26 |
| Realtime data | In 20 seconds from 09:37 KST for `005930`: 231 consolidated trades (`_AL`; 106 from KRX and 125 from NXT, each with its venue and a buy or sell side), 96 KRX trades and 69 KRX order books of 10 levels a side. All were read by the decoders written against the paper server, with no error and no gap. No order update arrived, as the account placed no order | Measured (live) | 2026-12-28 |

## Differences from KIS that shape the common interface

| Topic | KIS | Kiwoom |
|---|---|---|
| Key scope | One key covers the customer's accounts; each request names the account | One key per account; requests name no account |
| HTTP method for queries | `GET` with query parameters | `POST` with a JSON body |
| API selection | URL plus `tr_id` header | Shared URL plus `api-id` header |
| Paging | Body fields and the `tr_cont` header | `cont-yn` and `next-key` headers |
| Failure | `rt_cd` with `msg_cd`; HTTP 500 for many errors | Coarse `return_code` with the code inside `return_msg`; HTTP 200, or 429 for rate limits |
| Rate limit | Per key, across APIs | Per API (also total and per group) |
| Unknown symbol | An error | Success with empty fields |
| Price signs | Separate sign field | Sign prefix on the price itself |
| Venue | A market code parameter | A suffix on the symbol code |
| Realtime transport | Plaintext WebSocket, pipe-separated data, AES for order updates | TLS WebSocket, JSON |
| Realtime authentication | Connection key from a REST call, HTS ID for order updates | The access token; order updates follow the token's account |
| Token | 24 hours | 24 hours |

## Impact on hoga

- `Account` cannot be shared as it is: Kiwoom's key already selects the account, and `ka00001` reports which one. The account methods of `hoga-kiwoom` take no account argument, and `Kiwoom::account` returns the account of the key ([kiwoom-account](../spec/kiwoom-account.md)). How the common interface spans both shapes is decided when it is extracted.
- A non-idempotent `POST` is the norm here, so the rule "queries may be retried, orders may not" (ADR-0007) must key on the API, not on the HTTP method.
- An unknown symbol has to be detected by hoga itself (empty `stk_cd` in the response), or callers get a quote full of empty values.
- The sign prefix must be stripped when parsing prices, and must not be read as a negative number.
- The rate limiter needs a bucket per API ID, not one per key.
- The paper server accepted every call only at one call per second per API, so that is the default for paper until the live limits are measured.
- A candle query that comes back empty cannot tell a missing symbol from a range without trading, so `hoga-kiwoom` asks for the quote before returning an empty list ([kiwoom-candle](../spec/kiwoom-candle.md)).
- The date of a monthly or yearly candle is the first trading day here and the last at KIS. The common interface has to state which one a `Candle` carries, or convert.
- Daily turnover loses its last six digits. The common `Candle` has to say that turnover can be coarser than one won.
- The close, high and low of a recent daily candle include trading after the regular session, up to 19:59. A caller that needs the regular-session close has to take it from the minute candle at 15:30, and the documentation of `Candle::close` has to say so. KIS's daily close was the regular-session close on the one day compared.
- Kiwoom works a buying quantity out only for a price, so for a market order `hoga-kiwoom` asks for the quote and sends the upper price limit ([kiwoom-buying-power](../spec/kiwoom-buying-power.md)).
- The symbol list has no standard code and tells fewer kinds apart than the files of KIS, and it carries the state of each symbol, which those files as read so far do not. The common `ListedSymbol` can hold only what both give; the rest stays with each broker ([kiwoom-symbols](../spec/kiwoom-symbols.md)).
- No single API holds a whole balance: `kt00018` has the positions and totals but no deposit, and `kt00004` has the deposit. `Kiwoom::portfolio` asks both ([kiwoom-portfolio](../spec/kiwoom-portfolio.md)). Kiwoom has no total valuation or net assets in the sense of KIS, and its profit and loss is after the costs of selling, so the common `Balance` cannot simply take the fields of KIS.
- An order is referred to by its number and its symbol, with no account and no branch, and the order history (`kt00007`) has no filled amount and no cancelled or rejected quantity. `OrderRef` and `OrderRecord` of `hoga-kiwoom` differ from those of `hoga-kis` there ([kiwoom-order](../spec/kiwoom-order.md)).
- The realtime connection logs in with the access token and is one per app key: a second login closes the first. `hoga-kiwoom` refuses a second connection in one process and does not reconnect after `R10001`, and a program that shares its key with another loses the connection to it ([kiwoom-realtime](../spec/kiwoom-realtime.md)).
- Registrations are limited to five requests a second and 200 items, so `hoga-kiwoom` sends one message for each call, registers everything again in one message after a reconnection, and spaces its requests 250 ms apart.
- A realtime trade has a time of day and no date, a turnover in millions of won, the side that took the trade and the venue it happened on. The common `Trade` has to say which of these a broker may leave out.
- A refused order comes as `return_code` `20` with the reason only in the text, so it cannot be told apart by a code as at KIS.
