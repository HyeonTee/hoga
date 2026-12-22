# Korea Investment & Securities (KIS)

- Developer portal: <https://apiportal.koreainvestment.com>
- Official example repository: <https://github.com/koreainvestment/open-trading-api>

See the [README](README.md) for what the confidence levels mean. Values marked `Official` come from `README.md`, `kis_devlp.yaml` and `examples_user/kis_auth.py` in the official example repository (latest commit as of 2026-11-30). They were read from comments and constants in example code, so they are measured again on the paper server before implementation.

The official example repository states no license. Code and configuration files are not copied; only facts are written down (ADR-0013).

## Endpoints

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Live REST | `https://openapi.koreainvestment.com:9443` | Official, Measured (live) | 2026-12-22 |
| Paper trading REST | `https://openapivts.koreainvestment.com:29443` | Official | 2026-12-17 |
| Live WebSocket | `ws://ops.koreainvestment.com:21000` | Official, Measured (live) | 2026-12-22 |
| Paper trading WebSocket | `ws://ops.koreainvestment.com:31000` | Official | 2026-12-17 |
| Encryption on the two WebSocket ports above | Plaintext only. A TLS connection attempt times out with no response, and a plaintext WebSocket connection request is answered with `101 Switching Protocols` (checked without credentials) | Measured | 2026-12-17 |
| Whether `wss://` is offered on another address or port | | Unverified | |

## Authentication

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Keys for paper trading and live | The app key and app secret are issued separately for each | Official | 2026-12-17 |
| Access token lifetime | 24 hours from the time of issuance | Measured (paper) | 2026-12-17 |
| Access token issuance limit | Once per minute. A second request 5 seconds later gets HTTP 403 with error code `EGW00133` | Measured (paper) | 2026-12-17 |
| Requesting issuance again while a valid token exists | A request 64 seconds later returns the same token and the same expiry time. A comment in the official example says this behaviour lasts 6 hours | Measured (paper); the 6 hours is Official | 2026-12-17 |
| Token expiry time | `access_token_token_expired` in the response is the actual expiry time | Measured (paper) | 2026-12-17 |
| `expires_in` in the response | Not the remaining time. It is 86400 even when an existing token is returned again | Measured (paper) | 2026-12-17 |
| Notification on token issuance | A KakaoTalk notification is sent to the user on every issuance | Official | 2026-12-17 |
| Token issuance response time | During market hours 2.4 s and 5.2 s (2 calls). Outside market hours 0.13 s, and 0.9 s including the connection (2 calls) | Measured (paper) | 2026-12-18 |
| Reissuance 6 hours after issuance | A request 8 hours 18 minutes after issuance returned a new token and a new expiry time (24 hours from the time of the request). Response time 0.13 s | Measured (paper) | 2026-12-17 |
| The old token after a new one is issued | It keeps working. Queries 1 second, 12 seconds and 44 seconds after reissuance succeeded with both the old and the new token. A query with the old token also succeeded 10 hours 32 minutes after reissuance (5 hours 10 minutes before its original expiry). Whether it stays valid right up to its original expiry time is unverified | Measured (paper) | 2026-12-18 |
| Expiry time inside the token | The token has three dot-separated parts, and `exp` in the middle part equals `access_token_token_expired` in the response to the second (2 tokens) | Measured (paper) | 2026-12-18 |
| A request with an expired token | HTTP 500, `rt_cd` `1`, `msg_cd` `EGW00123`, "기간이 만료된 token 입니다." (the token has expired). The same for 2 tokens, 31 hours and 23 hours past expiry | Measured (paper) | 2026-12-19 |
| The expiry boundary | Rejection starts at the stated expiry time. With a token that expires at `09:11:41`, queries every 5 seconds succeeded up to the one sent at `09:11:40` and were rejected with `EGW00123` from the one sent at `09:11:45`, and every one after it. The server's `Date` header matched the local clock to the second. The token had not been displaced by a later issuance | Measured (paper) | 2026-12-22 |
| Realtime connection key issuance | Issued by REST `/oauth2/Approval` | Official | 2026-12-17 |
| Lifetime of the realtime connection key | | Unverified | |
| HTS ID | Required to subscribe to order updates | Official | 2026-12-17 |

## Error responses

Measured on the paper server on 2026-12-17.

| Fact | Value |
|---|---|
| Format of a token issuance error | HTTP 403, with `error_code` and `error_description` in the body |
| Format of an API request error | HTTP 500, with `rt_cd` (`1`), `msg_cd` and `msg1` in the body |
| Format of an API request success | HTTP 200, `rt_cd` (`0`), `msg_cd` (`MCA00000`) |
| `EGW00101` | Wrong `grant_type` in token issuance. "유효하지 않은 요청입니다." (invalid request) |
| `EGW00103` | Wrong app key. "유효하지 않은 AppKey입니다." (invalid AppKey) |
| `EGW00104` | Empty app secret. "AppSecret은 필수입니다." (AppSecret is required) |
| `EGW00105` | Wrong app secret. "유효하지 않은 AppSecret입니다." (invalid AppSecret) |
| `EGW00121` | The token was tampered with or is malformed. "유효하지 않은 token 입니다." (invalid token) |
| `EGW00123` | The token has expired. "기간이 만료된 token 입니다." (measured on 2026-12-19) |
| `EGW00133` | Token issuance limit. "접근토큰 발급 잠시 후 다시 시도하세요(1분당 1회)" (try issuing the access token again shortly; once per minute) |
| `EGW00201` | Rate limit exceeded. "초당 거래건수를 초과하였습니다." (exceeded the number of transactions per second) |
| `EGW00205` | No `authorization` header. "credentials_type이 유효하지 않습니다.(Bearer)" (credentials_type is invalid (Bearer)) |
| `EGW00102` | No `appkey` header. "AppKey는 필수입니다." (AppKey is required) |
| `EGW00304` | Wrong `appsecret` header. "고객식별키(법인 personalSeckey, 개인 appSecret)가 유효하지 않습니다." (the customer identification key (personalSeckey for corporations, appSecret for individuals) is invalid) |
| `EGW00203` | No `tr_id` header. "OPS라우팅 중 오류가 발생했습니다." (an error occurred during OPS routing) |
| `EGW02006` | A `tr_id` that does not exist on the paper server. "모의투자 TR 이 아닙니다." (not a paper trading TR) |
| `OPSQ2001` | A required parameter is missing. HTTP 200 with `rt_cd` `2`. "ERROR INPUT FIELD NOT FOUND [field name]" |
| A path that does not exist | HTTP 404, no body |

## HTTP behaviour

Measured on the paper server on 2026-12-17 at 16:20 (after the market close).

| Fact | Value |
|---|---|
| HTTP version | HTTP/1.1 only. HTTP/2 is not selected in TLS negotiation |
| TLS version | The connection uses TLS 1.3 |
| Connection reuse | A request sent on the same connection 1.3 seconds later was processed normally |
| Idle connections | The server closes them after about 5 seconds (measured during market hours) |
| The connection after an error response | An HTTP 500 response carries `connection: close`. The server closes that connection |
| Headers of a success response | `tr_id` (same value as the request), `tr_cont` (empty in this query), `gt_uid` (32 characters, different for every request) |
| Response body format | `content-type: application/json` |
| Values of `rt_cd` | Success `0`; errors `1` and `2` were seen. Some errors arrive as HTTP 200 |
| `custtype` header | Market data queries work without it. The official example sends `P` |
| **Quote query for a symbol that does not exist** | **Not an error.** Both `000000` and `ZZ` get HTTP 200 with `rt_cd` `0`; only the number of fields in `output` is smaller (72) than normal (80) |
| Cost of a new connection | 24–67 ms for the TCP and TLS connection, median 25 ms (2026-12-17 21:41, 8 times). In the same measurement the response time of a single request had a median of 16 ms on both new and reused connections |
| Response time | 18–140 ms after the market close. In the rate limit measurements during market hours, close to half took 3–5 seconds. Whether the cause is load during market hours or a delay after exceeding the limit is unverified |
| `tr_cont` values in paginated queries | See "Today's orders" and "Balance query" below |
| Whether order requests need the `hashkey` header | Not needed. Place, amend and cancel requests sent without the header were all accepted (paper, 2026-12-21). The official example also has the line that adds this header commented out |

## Accounts

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Account number format | The first 8 digits and the last 2 digits (the product code) | Official | 2026-12-17 |
| Product code | `01` general, `03` domestic futures and options, `08` overseas futures and options, `22` personal pension, `29` retirement pension | Official | 2026-12-17 |
| Paper account | It is issued a different number from the live account | Official | 2026-12-17 |

### Balance query

`GET /uapi/domestic-stock/v1/trading/inquire-balance`. Measured on the paper server on 2026-12-20 at 00:30 (outside market hours). The account held no positions. The source for `Official` is `examples_llm/domestic_stock/inquire_balance/` in the official example repository (commit `d8c7f79`, 2025-09-17).

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| `tr_id` | Paper `VTTC8434R`, live `TTTC8434R`. Sending the live value to the paper server gets HTTP 500, `EGW02006` | Paper is Measured, live is Official | 2026-12-20 |
| Query fields | `CANO`, `ACNT_PRDT_CD`, `AFHR_FLPR_YN`, `OFL_YN`, `INQR_DVSN`, `UNPR_DVSN`, `FUND_STTL_ICLD_YN`, `FNCG_AMT_AUTO_RDPT_YN`, `PRCS_DVSN`, `CTX_AREA_FK100`, `CTX_AREA_NK100`. Succeeded when sent as `N`, empty, `02`, `01`, `N`, `N`, `00`, empty, empty | Measured (paper) | 2026-12-20 |
| Meaning of the query values | `AFHR_FLPR_YN`: `N` default, `Y` after-hours single-price session, `X` NXT. `INQR_DVSN`: `01` by loan date, `02` by symbol. `PRCS_DVSN`: `00` includes the previous day's trades, `01` excludes them | Official | 2026-12-20 |
| Success response | HTTP 200, `rt_cd` `0`, `msg_cd` `20310000`, `msg1` "모의투자 조회가 완료되었습니다." (paper trading query completed), followed by a trailing space. Differs from `MCA00000` in the quote query | Measured (paper) | 2026-12-20 |
| Top-level fields of the response | `ctx_area_fk100`, `ctx_area_nk100`, `output1`, `output2`, `rt_cd`, `msg_cd`, `msg1` | Measured (paper) | 2026-12-20 |
| `output1` | An array of positions. An empty array when there are no positions | Measured (paper) | 2026-12-20 |
| Fields of `output1` | `pdno`, `prdt_name`, `trad_dvsn_name`, `bfdy_buy_qty`, `bfdy_sll_qty`, `thdt_buyqty`, `thdt_sll_qty`, `hldg_qty`, `ord_psbl_qty`, `pchs_avg_pric`, `pchs_amt`, `prpr`, `evlu_amt`, `evlu_pfls_amt`, `evlu_pfls_rt`, `evlu_erng_rt`, `loan_dt`, `loan_amt`, `stln_slng_chgs`, `expd_dt`, `fltt_rt`, `bfdy_cprs_icdc`, `item_mgna_rt_name`, `grta_rt_name`, `sbst_pric`, `stck_loan_unpr` | Official | 2026-12-20 |
| Values of `output1` | All strings. `pdno` is 6 characters, `prdt_name` has no leading or trailing whitespace ("삼성전자", Samsung Electronics), `trad_dvsn_name` is "현금" (cash). Quantities and amounts (`hldg_qty`, `ord_psbl_qty`, `pchs_amt`, `prpr`, `evlu_amt`) are written as integers. `pchs_avg_pric` has 4 decimal places (`178500.0000`). `evlu_pfls_amt` is an integer with a leading `-` for a loss (`-100`). `evlu_pfls_rt` is a percentage with 2 decimal places (`-0.06`); `evlu_erng_rt` and `fltt_rt` have 8 decimal places | Measured (paper) | 2026-12-21 |
| `output2` | An array with one element. Not an object | Measured (paper) | 2026-12-20 |
| Fields of `output2` | 24. All strings. Only `asst_icdc_erng_rt` is a decimal (8 places), `fncg_gld_auto_rdpt_yn` is an empty string, and the rest are written as integers | Measured (paper) | 2026-12-20 |
| Continuation position | With no positions, `ctx_area_fk100` and `ctx_area_nk100` are 100 spaces each | Measured (paper) | 2026-12-20 |
| `tr_cont` header of the response | When there is no next page: `E` with no positions, `D` with 1 position | Measured (paper) | 2026-12-21 |
| Continuation | There is a next page when `tr_cont` in the response is `M` or `F`. Request again with the request header `tr_cont` set to `N` and the two position values from the response in the query | Official | 2026-12-20 |
| Page size | Paper 20 rows, live 50 rows | Official | 2026-12-20 |
| Live server | `TTTC8434R` (balance) and `TTTC0081R` (today's orders) answered for an account with product code `01` that holds nothing and placed no orders today. The shape of a position row and of an order row on the live server was therefore not seen | Measured (live) | 2026-12-22 |
| Positions with quantity 0 | A symbol sold in full that day can appear with quantity 0, and disappears a few days later | Official | 2026-12-20 |
| An account that does not exist (`CANO` `00000000`) | HTTP 200, `rt_cd` `2`, `msg_cd` `OPSQ2000`, "ERROR : INPUT INVALID_CHECK_ACNO" | Measured (paper) | 2026-12-20 |
| No `CANO` field | HTTP 200, `rt_cd` `2`, `msg_cd` `OPSQ2001`, "ERROR : INPUT_FIELD_NAME CANO" | Measured (paper) | 2026-12-20 |
| Wrong product code (`99`) | Same as a normal response. The paper server appears not to check the product code | Measured (paper); the interpretation is an inference | 2026-12-20 |
| Response time | 0.05–0.09 s (outside market hours, 4 calls) | Measured (paper) | 2026-12-20 |

### Buying power query

Measured on the paper server on 2026-12-22 (10:45), market hours.

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Request | `GET /uapi/domestic-stock/v1/trading/inquire-psbl-order`, `tr_id` paper `VTTC8908R` (live `TTTC8908R`). Query: `CANO`, `ACNT_PRDT_CD`, `PDNO`, `ORD_UNPR`, `ORD_DVSN` (`00` limit, `01` market), `CMA_EVLU_AMT_ICLD_YN`, `OVRS_ICLD_YN` | Paper is Measured, live is Official | 2026-12-22 |
| Required fields | Leaving out `CMA_EVLU_AMT_ICLD_YN` and `OVRS_ICLD_YN` gets HTTP 200, `rt_cd` `2`, `OPSQ2001` "ERROR : INPUT_FIELD_NAME CMA_EVLU_AMT_ICLD_YN". `Y` and `N` gave the same answer on this account | Measured (paper) | 2026-12-22 |
| Response | `output` is one object of 12 fields, all integers as text: `ord_psbl_cash`, `ord_psbl_sbst`, `ruse_psbl_amt`, `fund_rpch_chgs`, `psbl_qty_calc_unpr`, `nrcvb_buy_amt`, `nrcvb_buy_qty`, `max_buy_amt`, `max_buy_qty`, `cma_evlu_amt`, `ovrs_re_use_amt_wcrc`, `ord_psbl_frcr_amt_wcrc`. The header `tr_cont` is `E` | Measured (paper) | 2026-12-22 |
| Meaning of the fields | `nrcvb_buy_amt` and `nrcvb_buy_qty`: what can be bought without margin buying (미수). `max_buy_amt` and `max_buy_qty`: the most that can be bought with it | Official example | 2026-12-22 |
| The price the quantity is worked out with | `psbl_qty_calc_unpr`. For a limit order it equals `ORD_UNPR`. For a market order it is the upper price limit (`241000` for `005930`), whether `ORD_UNPR` is `0` or empty | Measured (paper) | 2026-12-22 |
| A limit order with a price of 0 | Answered with a price of KIS's own choosing (`184000`, which was neither the last price, the open nor a price limit) | Measured (paper) | 2026-12-22 |
| The quantities | `nrcvb_buy_qty` 40 at `241000` with `nrcvb_buy_amt` `9818546`: the amount divided by the price, rounded down. `max_buy_qty` was 206, about five times as many. For the ETF `069500` the amounts themselves differed slightly (`9818486`, `33207183`), so the amounts depend on the symbol | Measured (paper) | 2026-12-22 |
| `nrcvb_buy_amt` and `ord_psbl_cash` | `nrcvb_buy_amt` (`9818546`) was larger than `ord_psbl_cash` (`9770836`); `ruse_psbl_amt` was `83295`. How they relate was not worked out | Measured (paper) | 2026-12-22 |
| No symbol, or a symbol that does not exist | `PDNO` empty or `000000`: `rt_cd` `0`, the amounts as usual, and `psbl_qty_calc_unpr`, `nrcvb_buy_qty` and `max_buy_qty` all `0`. `max_buy_amt` was half its value for `005930` | Measured (paper) | 2026-12-22 |
| Outside market hours; a halted symbol; the live server | | Unverified | |

## Rate limits

| Fact | Value | Confidence | Verified on | Source |
|---|---|---|---|---|
| Call interval in the official example | Live 0.05 s, paper 0.5 s (equivalent to 20 and 2 requests per second) | Official | 2026-12-17 | `kis_auth.py` |
| Live rate limit | 20 requests per second | Secondary | 2026-12-17 | [Inflearn question](https://www.inflearn.com/en/community/questions/1830612) |
| Paper rate limit | One post says 5 requests per second, but that differs from the interval in the official example (2 requests per second) | Secondary | 2026-12-17 | [Inflearn question](https://www.inflearn.com/en/community/questions/1830612) |
| Response when the limit is exceeded | HTTP 500, `rt_cd` `1`, `msg_cd` `EGW00201` | Measured (paper) | 2026-12-17 | Measurements below |
| Concurrent calls on the paper server | When 8 requests are sent at once, only 2 succeed | Measured (paper) | 2026-12-17 | Measurements below |
| How the limit is counted | Not in fixed windows aligned to clock-second boundaries. Two bursts on either side of a second boundary are also counted together | Measured (paper) | 2026-12-17 | Measurements below |
| When a request is counted | It appears to be the time the server processed it, not the time it was sent. The server processes some requests 3–5 seconds late, and those requests overlap with requests sent later and are rejected | Measured (paper); the interpretation is an inference | 2026-12-17 | Measurements below |
| Safe call interval | Sending one request at a time and waiting 1 second after each response, all 12 succeed. At a 500 ms interval, 1–2 of 12 are rejected even when sent sequentially | Measured (paper) | 2026-12-17 | Measurements below |
| Safe call interval outside market hours | Sending at a 1-second interval measured from send time, without waiting for responses, all 30 succeed. At a 500 ms interval, 3 of 15 are rejected with `EGW00201`. Every response arrived within 0.15 s | Measured (paper) | 2026-12-17 | Off-hours measurements below |
| The limit and how it is counted in the live environment | | Unverified | | |
| Whether the limit differs by feature | | Unverified | | |
| Whether the limit is per key or per account | | Unverified | | |

### Measurements (2026-12-17, paper, market hours 14:36–14:45)

The domestic stock quote query (`FHKST01010100`, symbol `005930`) was called about 150 times. Each batch had 12 requests or fewer, so the sample is small.

| How the requests were sent | Succeeded |
|---|---|
| 8 at once | 2/8 |
| 2 requests, then 2 more 500 ms later (repeated 8 times) | 2–3 of 4 each time |
| Concurrent, send interval 600 ms | 9/12 |
| Concurrent, send interval 500 ms | 10/12 |
| Concurrent, send interval 400 ms | 5/12 |
| Concurrent, send interval 250 ms | 7/12 |
| Sequential, 0 ms after the response completes | 9/12 |
| Sequential, 500 ms after the response completes | 10/12 |
| Sequential, 500 ms measured from send time | 11/12 |
| Sequential, 1000 ms after the response completes | 12/12 |

- Response times fall into two groups: 10–300 ms or 3–5 seconds. Close to half of all responses were in the slow group.
- The server closes a connection that is open with no requests after about 5 seconds. Starting with a request sent 4.8 seconds later on a connection opened in advance, the connection was closed with no response.

### Off-hours measurements (2026-12-17, paper, 22:55–22:57)

The same query was sent at a fixed interval without waiting for responses.

| How the requests were sent | Succeeded |
|---|---|
| Concurrent, send interval 1000 ms (2 runs) | 15/15, 15/15 |
| Concurrent, send interval 500 ms | 12/15 |

- Unlike during market hours, no response took 3–5 seconds. "Send interval 1 second, without waiting for responses" has not yet been measured during market hours.

### hoga defaults

The default call interval for paper trading is 1 second. At 500 ms some requests are rejected both during and outside market hours. Until it is measured, the default call interval for live is 50 ms, the value in the official example.

## Venues and orders

| Fact | Value | Confidence | Verified on | Source |
|---|---|---|---|---|
| Venue field of an order | `EXCG_ID_DVSN_CD`, with the values `KRX`, `NXT`, `SOR` | Secondary | 2026-12-17 | [AlgoLab](https://algolab.co.kr/blog/kis-api-order-tr-id-tttc0012u-new-old-2026) |
| Venue for amend and cancel | The same field is required and takes the venue of the original order | Secondary | 2026-12-17 | [AlgoLab](https://algolab.co.kr/blog/kis-api-order-tr-id-tttc0012u-new-old-2026) |
| Order TR numbers | The new and old numbers differ, and many examples are said to use the old ones | Secondary | 2026-12-17 | [AlgoLab](https://algolab.co.kr/blog/kis-api-order-tr-id-tttc0012u-new-old-2026) |
| A client-assigned order identifier or deduplication key | | Unverified | | |
| How market data queries select the venue | `FID_COND_MRKT_DIV_CODE` in the query. `J` (KRX), `NX` (NXT), `UN` (consolidated) | Measured (paper) | 2026-12-18 | "Quote" below |
| Whether the paper server supports NXT and SOR | Market data queries support NXT and consolidated. Orders reject NXT (`41050000`); `SOR` is accepted but becomes a KRX order | Measured (paper) | 2026-12-21 | "Quote" and "Placing orders" below |

### Placing orders

Verified on the paper server with Samsung Electronics (005930) on 2026-12-21 during market hours (09:11–09:18). The source for the request format is [`examples_llm/domestic_stock/order_cash/`](https://github.com/koreainvestment/open-trading-api/tree/main/examples_llm/domestic_stock/order_cash) in the official repository (commit `f098dc7`).

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Request | `POST /uapi/domestic-stock/v1/trading/order-cash`. The body is JSON and its field names are uppercase | Measured (paper) | 2026-12-21 |
| `tr_id` | Paper buy `VTTC0012U`, sell `VTTC0011U`. Live is `TTTC0012U`, `TTTC0011U` | Paper is Measured, live is Official | 2026-12-21 |
| Body fields | `CANO`, `ACNT_PRDT_CD`, `PDNO`, `ORD_DVSN`, `ORD_QTY`, `ORD_UNPR`, `EXCG_ID_DVSN_CD`, `SLL_TYPE`, `CNDT_PRIC`. Quantity and price are strings too. Every accepted order was sent with `SLL_TYPE` and `CNDT_PRIC` as empty strings. A request without those two fields was tried only with an order that gets rejected (quantity 0), and it got the same rejection | Measured (paper) | 2026-12-21 |
| `ORD_DVSN` | `00` limit ("보통가", ordinary price, in queries), `01` market. A market order sends `ORD_UNPR` as `0`. An unknown value (`99`) gets `40970000` "모의투자에서 제공하지 않는 주문유형입니다." (order type not offered in paper trading) | Measured (paper) | 2026-12-21 |
| Accepted response | HTTP 200, `rt_cd` `0`; `msg_cd` is `40600000` for a buy ("모의투자 매수주문이 완료 되었습니다.", paper trading buy order completed) and `40590000` for a sell. `output` is an object with the fields `KRX_FWDG_ORD_ORGNO` (5 characters), `ODNO` (10 characters, zero-padded on the left), `ORD_TMD` (6 characters, hours, minutes and seconds), `SOR_ODNO` (empty string) | Measured (paper) | 2026-12-21 |
| Meaning of the accepted response | Accepted only, not a fill. A market order gets the same response, and whether it filled is learned from today's orders | Measured (paper) | 2026-12-21 |
| Rejected response | HTTP 200, `rt_cd` `1`, no `output`. `msg_cd` is 8 digits. Some input checks answer with HTTP 500 and an `IGW…` code | Measured (paper) | 2026-12-21 |
| Rejected orders | Not accepted. Before and after sending 14 rejected orders, the rows in today's orders grew only by the 3 accepted orders, and the rejected quantity (`rjct_qty`) was 0 in all of them | Measured (paper) | 2026-12-21 |
| Rejection codes | Quantity 0: `41020000`. Tick size violation: `40030000`. Outside the upper or lower price limit: `40270000`. Symbol that does not exist: `40070000` ("매매불가 종목", symbol cannot be traded). Not enough funds available for the order: `40250000`. Selling a symbol that is not held: `40240000`. Negative or fractional quantity: HTTP 500 `IGW00013`. An account different from the token's: HTTP 500 `IGW00002` "인증 시점의 계좌번호와 요청 계좌번호가 일치하지 않습니다." (the account number at authentication does not match the account number in the request) | Measured (paper) | 2026-12-21 |
| Venue values | `NXT` is rejected with `41050000` "모의투자에서 대체거래소 서비스를 제공하지 않습니다." (paper trading does not offer the ATS service). `SOR`, an unknown value (`XXX`) and a missing field are all accepted and appear as `KRX` in queries. The paper server appears to single out `NXT` and treat everything else as KRX | Measured (paper); the interpretation is an inference | 2026-12-21 |
| Response time | 0.4–5 seconds, and 10 seconds once. 3–5 seconds is common | Measured (paper) | 2026-12-21 |

### Amending and cancelling

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Request | `POST /uapi/domestic-stock/v1/trading/order-rvsecncl`, `tr_id` paper `VTTC0013U` (live `TTTC0013U`) | Paper is Measured, live is Official | 2026-12-21 |
| Body fields | `CANO`, `ACNT_PRDT_CD`, `KRX_FWDG_ORD_ORGNO`, `ORGN_ODNO`, `ORD_DVSN`, `RVSE_CNCL_DVSN_CD` (`01` amend, `02` cancel), `ORD_QTY`, `ORD_UNPR`, `QTY_ALL_ORD_YN` (`Y` all of the remaining quantity, `N` part of it), `EXCG_ID_DVSN_CD` | Measured (paper) | 2026-12-21 |
| Accepted response | Same shape as for placing an order. `msg_cd` is `40620000` for an amend and `40630000` for a cancel | Measured (paper) | 2026-12-21 |
| Result of an amend | A new order number is created. The remaining quantity of the original order decreases, and `orgn_odno` of the new order points to the original order. Later amends and cancels must use the new number; using the original order's number gets `40330000` | Measured (paper) | 2026-12-21 |
| Result of a cancel | A cancel also gets a new order number and stays in queries as a separate row (`cncl_yn` `Y`, price 0). The remaining quantity of the original order decreases and its `cncl_cfrm_qty` increases | Measured (paper) | 2026-12-21 |
| All (`Y`) | For both amend and cancel, sending `ORD_QTY` as `0` applies to all of the remaining quantity (verified by amending a 2-share order). With `Y`, sending a quantity smaller than the remaining quantity still amends all of the remaining quantity | Measured (paper) | 2026-12-21 |
| Part (`N`) | Applies only to `ORD_QTY`. Amending 1 share of a 3-share order creates a new order for 1 share and leaves 2 shares on the original order | Measured (paper) | 2026-12-21 |
| Rejection codes | No remaining quantity (already cancelled, already amended, or part with quantity 0): `40330000` "정정/취소할 수량이 없습니다." (no quantity to amend or cancel). Amend to the same price: `40410000`. Amend more than the remaining quantity: `40420000`. Tick size violation: `40030000` | Measured (paper) | 2026-12-21 |
| Venue value of a cancel | Cancelling a KRX order with `NXT` is still accepted. The paper server appears not to check this value | Measured (paper); the interpretation is an inference | 2026-12-21 |
| Query for orders that can be amended or cancelled (`inquire-psbl-rvsecncl`) | Does not exist on the paper server. A request with `VTTC0084R` gets `OPSQ0002` "없는 서비스 코드 입니다" (no such service code) | Measured (paper) | 2026-12-21 |

### Today's orders

The source for the request format is `examples_llm/domestic_stock/inquire_daily_ccld/` in the official repository (commit `f098dc7`).

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Request | `GET /uapi/domestic-stock/v1/trading/inquire-daily-ccld`, `tr_id` paper `VTTC0081R` (live `TTTC0081R`). Periods older than 3 months use a different `tr_id` (`VTSC9215R`, `CTSC9215R`) | Paper `VTTC0081R` is Measured, the rest is Official | 2026-12-21 |
| Query fields | `CANO`, `ACNT_PRDT_CD`, `INQR_STRT_DT`, `INQR_END_DT` (`YYYYMMDD`), `SLL_BUY_DVSN_CD` (`00` all, `01` sell, `02` buy), `PDNO`, `CCLD_DVSN` (`00` all, `01` filled, `02` unfilled), `INQR_DVSN` (`00` newest first, `01` oldest first), `INQR_DVSN_3` (`00` all), `ORD_GNO_BRNO`, `ODNO`, `INQR_DVSN_1`, `CTX_AREA_FK100`, `CTX_AREA_NK100` | Measured (paper) | 2026-12-21 |
| Response | `output1` is an array of orders and `output2` is an object of totals (not an array, unlike the balance query). With no orders: `rt_cd` `0`, `msg_cd` `70070000` "조회할 내역(자료)이 없습니다." (no records to show), and `output1` is an empty array | Measured (paper) | 2026-12-21 |
| Fields of `output1` | 36, all strings. `ord_dt`, `ord_gno_brno` (5 characters, the same value as `KRX_FWDG_ORD_ORGNO` in the order response), `odno` (10 characters), `orgn_odno` (`0000000000` when there is no original order), `ord_dvsn_name` ("보통가", "시장가" (market price)), `ord_dvsn_cd`, `sll_buy_dvsn_cd` (`01` sell, `02` buy), `sll_buy_dvsn_cd_name`, `pdno`, `prdt_name`, `ord_qty`, `ord_unpr` (`0` for market orders and cancels), `ord_tmd` (6 characters), `tot_ccld_qty`, `avg_prvs`, `tot_ccld_amt`, `cncl_yn`, `cncl_cfrm_qty`, `rmn_qty`, `rjct_qty`, `excg_id_dvsn_cd`, `infm_tmd` and others | Measured (paper) | 2026-12-21 |
| A filled order | Market buy of 1 share: `tot_ccld_qty` `1`, `avg_prvs` and `tot_ccld_amt` are the fill price, `rmn_qty` `0`. It was already filled in a query 2 seconds after the order | Measured (paper) | 2026-12-21 |
| Filtering by `ODNO` | Only that one order is returned. The same when the leading zeros are stripped | Measured (paper) | 2026-12-21 |
| Unfilled only (`02`) | Only orders with a remaining quantity are returned. An empty array after all of them are cancelled | Measured (paper) | 2026-12-21 |
| Page size | 15 rows | Measured (paper) | 2026-12-21 |
| Continuation | With 18 orders, the first page has 15 rows, `tr_cont` `F`, `msg_cd` `20312000`. `ctx_area_nk100` is 15 characters padded with spaces to 100, and `ctx_area_fk100` is 100 spaces. Requesting again with the request header `tr_cont: N` and the two position values returns the remaining 3 rows and `tr_cont` `D`. The result is the same when the spaces are trimmed from the position values, and when only the position values are sent without the `tr_cont` header | Measured (paper) | 2026-12-21 |
| Query timeout | In one of some 20 queries, no response arrived within 10 seconds | Measured (paper) | 2026-12-21 |

## Market calendar

Measured on the live server on 2026-12-22 with three requests. KIS asks for this query to be called about once a day, since the calendar rarely changes (Official).

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Request | `GET /uapi/domestic-stock/v1/quotations/chk-holiday`, `tr_id` `CTCA0903R`. Query: `BASS_DT` (`YYYYMMDD`), `CTX_AREA_NK`, `CTX_AREA_FK` | Official example, Measured (live) | 2026-12-22 |
| Paper server | Not supported: HTTP 500, `rt_cd` `1`, `EGW02006` "모의투자 TR 이 아닙니다." (not a paper trading TR) | Measured (paper) | 2026-12-22 |
| Response | `output` is an array of 24 objects, one per calendar day, starting at `BASS_DT` and going forward, weekends included. A past `BASS_DT` (`20260101`) works the same way | Measured (live) | 2026-12-22 |
| Fields of a day | `bass_dt` (`YYYYMMDD`); `wday_dvsn_cd` (`01` Sunday to `07` Saturday); `bzdy_yn`, `tr_day_yn`, `opnd_yn`, `sttl_day_yn`, each `Y` or `N` | Measured (live) | 2026-12-22 |
| Meaning of the flags | `bzdy_yn` business day, `tr_day_yn` trading day, `opnd_yn` the market opens (orders can be placed), `sttl_day_yn` settlement day. To know whether orders can be placed, read `opnd_yn` | Official | 2026-12-22 |
| What the flags looked like | Weekends and public holidays (2026-12-25, 2027-01-01): `bzdy_yn`, `opnd_yn` and `sttl_day_yn` `N`. 2026-12-31, the year-end closing day: `bzdy_yn` `Y` but `opnd_yn` and `sttl_day_yn` `N`. `tr_day_yn` was `Y` on every one of the 72 days seen, weekends included | Measured (live) | 2026-12-22 |
| Continuation | Every response had the header `tr_cont` `M` and the message `KIOK0500` (more to come). `ctx_area_fk` is the `BASS_DT` asked for and `ctx_area_nk` the last date of the page, each padded with spaces to 20 characters. Sending them back with the request header `tr_cont` `N` returned the next 24 days. There is no last page: the calendar goes on | Measured (live) | 2026-12-22 |
| How far ahead the calendar is filled in correctly | | Unverified | |

## Symbol master files

KIS publishes the list of listed symbols as files, apart from the Open API. No key, token or account is involved. Measured on 2026-12-22 at 13:16 (during market hours) by downloading five files.

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Address | `https://new.real.download.dws.co.kr/common/master/<name>.mst.zip`. Names seen: `kospi_code`, `kosdaq_code`, `konex_code`, `nxt_kospi_code`, `nxt_kosdaq_code`. The first three are used by the official examples (`stocks_info/`) | Official, Measured | 2026-12-22 |
| Transport | HTTPS answers 200 with `content-type: application/zip`. The same path also answers over plain HTTP. A name that does not exist gets 404 | Measured | 2026-12-22 |
| Freshness | Each response carries `last-modified` (01:55 GMT that day, 10:55 in Korea) and no `etag`. A request with `if-modified-since` set to that time gets 304. The files inside were stamped 08:45 (`kospi_code`), 07:35 (`kosdaq_code`, both NXT files) and 05:58 (`konex_code`) that morning | Measured | 2026-12-22 |
| Size | 118 KB (`kospi_code`), 103 KB (`kosdaq_code`), 6 KB (`konex_code`), 22 KB and 16 KB (NXT) | Measured | 2026-12-22 |
| Container | A zip archive holding one file, `<name>.mst`, compressed with deflate | Measured | 2026-12-22 |
| Text | CP949, one row per line, lines end with `\n` only. Every row decoded | Measured | 2026-12-22 |
| Row length | Fixed per file, in bytes without the line ending: 288 (`kospi_code`, `nxt_kospi_code`), 282 (`kosdaq_code`, `nxt_kosdaq_code`), 245 (`konex_code`) | Measured | 2026-12-22 |
| Start of a row | The same in all five files. Bytes 0–8: symbol code, padded with spaces on the right. Bytes 9–20: the 12-character standard code (ISIN, `KR7005930003`). Bytes 21–60: the Korean name, padded with spaces on the right (the longest seen fills all 40 bytes). Bytes 61–62: a two-letter group code | Measured | 2026-12-22 |
| Rest of a row | Fixed-width fields that differ by file: flags, base price, listing date, share counts and so on. hoga does not read them, and their positions are unverified | Unverified | |
| Symbol codes | 6 characters for stocks, ETFs and REITs (digits and uppercase letters, `0000D0`); 7 for ETNs (`Q500067`); 9 for beneficiary certificates (`F70100034`) and warrants (`J0036221D`) | Measured | 2026-12-22 |
| Rows | 2588 (`kospi_code`), 1840 (`kosdaq_code`), 108 (`konex_code`), 335 (`nxt_kospi_code`), 260 (`nxt_kosdaq_code`). No code appears twice in a file, and none appears in both `kospi_code` and `kosdaq_code` | Measured | 2026-12-22 |
| NXT files | Every code in `nxt_kospi_code` is in `kospi_code`, and every code in `nxt_kosdaq_code` is in `kosdaq_code`. All of their rows have the group code `ST`. They look like the list of symbols tradable on NXT | Measured; the meaning is an inference | 2026-12-22 |
| Group codes seen | `kospi_code`: `EF` 1207, `ST` 907, `EN` 362, `BC` 79, `RT` 22, `SW` 4, `PF` 2, `IF` 2, `MF` 1, `DR` 1, `FS` 1. `kosdaq_code`: `ST` 1820, `FS` 11, `DR` 9. `konex_code`: `ST` only | Measured | 2026-12-22 |
| Meaning of the group codes | Inferred from the names of the rows: `ST` stocks (삼성전자), `EF` ETFs (KODEX 200), `EN` ETNs, `RT` REITs (이리츠코크렙), `IF` infrastructure funds (맥쿼리인프라), `MF` mutual fund companies (맵스리얼티), `BC` beneficiary certificates, `PF` listed fund classes, `SW` warrants (`… 122WR`), `DR` depositary receipts, `FS` foreign companies' stock. Codes not seen are unknown | Inference from measured rows | 2026-12-22 |
| How often the files change, and when during the day | | Unverified | |

## Quote

`GET /uapi/domestic-stock/v1/quotations/inquire-price`, `tr_id` `FHKST01010100`. Measured on the paper server on 2026-12-18 at 00:45 (outside market hours).

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Number of fields in the response | 80 in `output`. Every value is a string | Measured (paper) | 2026-12-18 |
| Market code `FID_COND_MRKT_DIV_CODE` | `J` (KRX), `NX` (NXT) and `UN` (consolidated) all get HTTP 200 with `rt_cd` `0` on the paper server. `NX` and `UN` have 78 fields | Measured (paper) | 2026-12-18 |
| Differences between venues | At the same moment, the cumulative volume of Samsung Electronics was 17.55 million shares for `J`, 10.08 million for `NX` and 27.64 million for `UN`. Consolidated is the sum of the two venues | Measured (paper) | 2026-12-18 |
| Change from the previous close `prdy_vrss` | Arrives signed. `6800` for a symbol that rose, `-110` for one that fell | Measured (paper) | 2026-12-18 |
| Sign of the change from the previous close `prdy_vrss_sign` | `2` for a symbol that rose, `5` for one that fell. The meaning of the other values is unverified | Measured (paper) | 2026-12-18 |
| Fields that carry decimals | Change rate `prdy_ctrt` (`3.91`), weighted average price `wghn_avrg_stck_prc` (`178311.97`), `per`, `pbr`, `eps` and others | Measured (paper) | 2026-12-18 |
| Symbol codes that contain letters | `0000J0` (an ETF) is returned normally | Measured (paper) | 2026-12-18 |
| A symbol that does not exist | HTTP 200, `rt_cd` `0`. The same for `000000`, `999999` and `ZZ`. 8 fields including `stck_shrn_iscd` (symbol code) and `prdy_vrss_sign` are missing (72 fields), and the price and volume fields are all `0` | Measured (paper) | 2026-12-18 |
| A symbol that does not trade on the selected venue | Same shape as a symbol that does not exist. The ETF `0000J0` is returned for `J` and `UN`, and `NX` returns a response with no symbol code | Measured (paper) | 2026-12-18 |
| Wrong market code | `ZZ`, an empty value and lowercase `j` all get HTTP 200, `rt_cd` `2`, `msg_cd` `OPSQ2001` | Measured (paper) | 2026-12-18 |
| Upper price limit `stck_mxpr`, lower price limit `stck_llam`, base price `stck_sdpr` | 226000 and 121800 when the base price is 174000. They match ±30% of the base price rounded to the tick size | Measured (paper) | 2026-12-18 |
| Relation between the last price, the base price and the change from the previous close | `stck_prpr` − `stck_sdpr` = `prdy_vrss` (180800 − 174000 = 6800) | Measured (paper) | 2026-12-18 |
| Time in the response | No field gives the time the quote refers to | Measured (paper) | 2026-12-18 |
| Live server | The quote and the order book of `005930` for KRX, NXT and consolidated were read by the decoders written against the paper server. The consolidated order book was locked (best bid equal to best ask) here as well | Measured (live) | 2026-12-22 |
| Differences between market hours and outside market hours; how a halted symbol looks | | Unverified | |

## Order book

`GET /uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn`, `tr_id` `FHKST01010200` (the same for paper and live). Measured on the paper server with Samsung Electronics (`005930`) on 2026-12-21 at 12:00 (during market hours) at 15:24–16:06 (closing call auction, close and after hours) and at 20:17 (every venue closed).

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Query | `FID_COND_MRKT_DIV_CODE`, `FID_INPUT_ISCD` | Official example, Measured (paper) | 2026-12-21 |
| Shape of the response | `output1` (levels, 71 fields) and `output2` (expected trade, 13 fields). Both are objects and every value is a string | Measured (paper) | 2026-12-21 |
| Levels | Asks `askp1` to `askp10`, bids `bidp1` to `bidp10`. Quantities are `askp_rsqn1` to `10` and `bidp_rsqn1` to `10`. Level 1 is the best level (the lowest price for asks, the highest price for bids) | Measured (paper) | 2026-12-21 |
| Fields with similar names | Quantity change `askp_rsqn_icdc1` to `10`, `bidp_rsqn_icdc1` to `10`. Negative values occur (`-2000`) | Measured (paper) | 2026-12-21 |
| Total quantity | `total_askp_rsqn`, `total_bidp_rsqn`. In a KRX response the total ask quantity equalled the sum of the quantities of the 10 levels (197229) | Measured (paper) | 2026-12-21 |
| Order book time `aspr_acpt_hour` | Only `HHMMSS`, with no date (`120103`) | Measured (paper) | 2026-12-21 |
| Market code | `J`, `NX` and `UN` all get HTTP 200, `rt_cd` `0`. The number of fields is the same. At the same moment the total ask quantity of Samsung Electronics was 210,000 shares for `NX` and 440,000 for `UN` | Measured (paper) | 2026-12-21 |
| A symbol that does not exist | HTTP 200, `rt_cd` `0`. `output1` is an empty object `{}` and 3 fields including `stck_shrn_iscd` are missing from `output2` | Measured (paper) | 2026-12-21 |
| Closing call auction (15:24 and 15:29) | `J` and `UN` fill only levels 1 to 3 on each side. Levels 4 to 10 have price `0` and quantity `0`. The total quantity equals the sum of the 3 levels (`786`). The best bid stayed below the best ask (no crossed book seen). `NX` kept 10 levels on each side at the same moments | Measured (paper) | 2026-12-21 |
| Just after the KRX close (15:33 to 15:59) | `J` returns 10 levels again, and the levels and total quantities were identical in four responses over 26 minutes (frozen at the close). `aspr_acpt_hour` kept advancing meanwhile (`153313`, `153737`, `154310`, `155851`), so it is not the time the levels last changed | Measured (paper) | 2026-12-21 |
| `NX` and `UN` around the close | At 15:33 and 15:37 `NX` filled only levels 1 to 3 (the rest `0`), and so did `UN` at 15:37. From 15:43 both had 10 levels again | Measured (paper) | 2026-12-21 |
| After 16:00 (16:01 to 16:06) | `J` returns 10 levels that change between requests, with total quantities far smaller than at the close (ask `10411` against `819693`). `NX` and `UN` return 10 changing levels. No level had price `0` and no book was crossed | Measured (paper) | 2026-12-21 |
| A level with price `0` | Its quantity was `0` in every response. Such levels were always the levels after the last filled one, never in between | Measured (paper) | 2026-12-21 |
| `new_mkop_cls_code` | `00` in every response with only 3 levels, `20` in responses with 10 levels, and `31` for `J` at 15:43 and 15:59. The meaning of the values was not looked up | Measured (paper) | 2026-12-21 |
| `ovtm_total_askp_rsqn`, `ovtm_total_bidp_rsqn` | `0` during the closing call auction. Non-zero for `J` from 15:33 (`61522` and `31018`, later `27684` and `0`) | Measured (paper) | 2026-12-21 |
| Expected trade in `output2` | `antc_cnpr` held an expected price during the `J` closing call auction (`185200`, then `185000`) and `antc_vol` grew. After the close `J` kept `antc_cnpr` at the closing price `185600`. `antc_mkop_cls_code` was `121` for `J` during the call auction, and `112` or `311` otherwise; `311` appeared exactly in the responses with 3 levels outside the `J` call auction | Measured (paper) | 2026-12-21 |
| Requests just after the close | Between 15:31 and 15:35 several requests failed with a connection timeout; requests a minute later succeeded | Measured (paper) | 2026-12-21 |
| Every venue closed (20:17 on a trading day) | `J`, `NX` and `UN` still return 10 levels on each side with non-zero prices and quantities: the last book, not zeros. Two requests 30 seconds apart were identical. `output2` has `stck_shrn_iscd` | Measured (paper) | 2026-12-21 |
| `aspr_acpt_hour` when closed | `200000` for all three market codes at 20:17, so it is not the time of the request. For the ETF `0000J0` it was `160000` with `J` and `153002` with `UN`. The value still has no date | Measured (paper) | 2026-12-21 |
| Crossed consolidated book when closed | `UN` had best bid `186200` equal to best ask `186200` (the best bid came from the `J` book, the best ask from the `NX` book) | Measured (paper) | 2026-12-21 |
| An ETF not traded on NXT (`0000J0`) when closed | `J`: 10 levels, `new_mkop_cls_code` `31`. `NX`: `output1` is `{}` and `output2` has 10 fields without `stck_shrn_iscd`. `UN`: levels 1 to 3 only, the rest price `0` and quantity `0`, `antc_mkop_cls_code` `311` | Measured (paper) | 2026-12-21 |
| The response on a market holiday or before the open on the next day; a side with no orders at a price limit | | Unverified | |

## Candles

Measured on the paper server with Samsung Electronics (`005930`) on 2026-12-21 at 11:58–12:30 (during market hours).

### Daily, weekly, monthly and yearly candles

`GET /uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice`, `tr_id` `FHKST03010100` (the same for paper and live).

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Query | `FID_COND_MRKT_DIV_CODE`, `FID_INPUT_ISCD`, `FID_INPUT_DATE_1` (start), `FID_INPUT_DATE_2` (end), `FID_PERIOD_DIV_CODE` (`D`, `W`, `M`, `Y`), `FID_ORG_ADJ_PRC` (`0` adjusted price, `1` unadjusted price) | Official example, Measured (paper) | 2026-12-21 |
| Shape of the response | `output1` (current summary of the symbol, an object with 30 fields) and `output2` (an array of candles, 13 fields per row). Every value is a string | Measured (paper) | 2026-12-21 |
| Number returned per request | At most 100. They are the 100 going back from the end date, and the start side is cut off | Measured (paper) | 2026-12-21 |
| Order | Most recent candle first | Measured (paper) | 2026-12-21 |
| Continuation | The response header `tr_cont` is empty. Even when the result is cut off at 100, nothing indicates a next page. Asking again with the end date moved to the day before the earliest candle continues without overlap (verified for daily, weekly and monthly candles) | Measured (paper) | 2026-12-21 |
| Candle date `stck_bsop_date` | A daily candle has that day. A weekly candle has the first trading day of the week (Tuesday in a week whose Monday is a market holiday: `20260303`, `20260526`, `20261006`). Monthly and yearly candles have the last trading day of the period (`20261130`, `20251230`), and a period that has not ended has the most recent trading day | Measured (paper) | 2026-12-21 |
| Candles that fall in the range | Candles whose date is between the start and the end. Asking for only the middle of a month (`20260310` to `20260320`) returns no monthly candle | Measured (paper) | 2026-12-21 |
| Today's candle | Returned during market hours too. The close `stck_clpr` is the last price and the volume grows with every request | Measured (paper) | 2026-12-21 |
| The oldest candle going missing | When the end is today (`20261221`), the single oldest monthly or yearly candle is missing. `M` `20261101` to `20261221` returns only the December candle, without November (`20261130`). It is returned when the end is `20261220` or `20261130`. With the end at `20261129`, the day before the candle's date, it is not returned, which agrees with the filtering by candle date. `Y` `20200101` to `20261221` has no candle for 2020, and `20200101` to `20251231` has it. Not seen with daily or weekly candles | Measured (paper) | 2026-12-21 |
| A period with no trading | A period that contains only market holidays (`20261219` to `20261220`) and a period whose start is later than its end get `rt_cd` `0` and an empty array | Measured (paper) | 2026-12-21 |
| A period that has not come yet | Asking for `20270101` to `20270131` returns one candle for the most recent trading day (`20261221`). A candle outside the range is returned | Measured (paper) | 2026-12-21 |
| The distant past | `19900101` to `19900131` returns 23 candles | Measured (paper) | 2026-12-21 |
| A symbol that does not exist | HTTP 200, `rt_cd` `0`. `stck_shrn_iscd`, `hts_kor_isnm` and `prdy_vrss_sign` are missing from `output1` and every value is `0`. `output2` is an empty array | Measured (paper) | 2026-12-21 |
| Adjusted and unadjusted prices | For Samsung Electronics in December 2026 the two values are the same (no corporate action in between). The adjusted prices of yearly candles include values that do not fit the actual tick size (`5579`, `181150`) | Measured (paper) | 2026-12-21 |
| Market code | `NX` returns daily candles. The open and the volume differ from KRX. `UN` was not measured | Measured (paper) | 2026-12-21 |
| Response of the live server | Daily, weekly, monthly and yearly candles of `005930` were read by the decoder written against the paper server (165 daily candles over 8 months, fetched in two requests) | Measured (live) | 2026-12-22 |

### Minute candles

`GET /uapi/domestic-stock/v1/quotations/inquire-time-dailychartprice`, `tr_id` `FHKST03010230`. It takes a date and a time and returns 1-minute candles going back from that time.

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Query | `FID_COND_MRKT_DIV_CODE`, `FID_INPUT_ISCD`, `FID_INPUT_DATE_1` (date), `FID_INPUT_HOUR_1` (time, `HHMMSS`), `FID_PW_DATA_INCU_YN` (whether to include past data), `FID_FAKE_TICK_INCU_YN` (empty) | Official example, Measured (paper) | 2026-12-21 |
| Paper trading support | The description in the official example mentions only live accounts, but the paper server answers with HTTP 200, `rt_cd` `0` | Measured (paper) | 2026-12-21 |
| Shape of the response | `output1` (an object with 8 fields; it has no symbol code and has the symbol name `hts_kor_isnm`) and `output2` (an array of candles; each row has `stck_bsop_date`, `stck_cntg_hour`, `stck_prpr`, `stck_oprc`, `stck_hgpr`, `stck_lwpr`, `cntg_vol`, `acml_tr_pbmn`) | Measured (paper) | 2026-12-21 |
| Number returned per request and order | At most 120, most recent candle first. `tr_cont` is empty | Measured (paper) | 2026-12-21 |
| Candle time `stck_cntg_hour` | The minute the candle starts. The seconds are always `00`. The most recent candle in a request made at 11:59:38 was `115900` | Measured (paper) | 2026-12-21 |
| Continuing | Asking again with the time set to 1 minute before the earliest candle continues without overlap. With `FID_PW_DATA_INCU_YN` `N`, only that day's candles are returned (31 as of 09:30); with `Y`, it carries over into the previous trading day and fills 120 | Measured (paper) | 2026-12-21 |
| Candles in one day | 2026-12-18 `J`: 09:00–15:19, 15:30, 16:00–19:59, 621 candles (6 requests). `NX`: 08:00–19:59, 690 candles. Why `J` returns candles after 16:00 is unverified | Measured (paper) | 2026-12-21 |
| Turnover `acml_tr_pbmn` | Not the candle's value but the day's cumulative total | Measured (paper) | 2026-12-21 |
| A time in the future or after the close | Returns from the most recent candle of that day (asking for `153000` today starts at `115900`; asking for `235959` on 12-18 starts at `195900`) | Measured (paper) | 2026-12-21 |
| A time before the open | Asking for `080000` with `J` returns an empty array | Measured (paper) | 2026-12-21 |
| Market holiday | Asking for 2026-12-19 (Saturday) returns 120 candles of the previous trading day (12-18). They are not candles of the requested day | Measured (paper) | 2026-12-21 |
| A day that has not come yet | Asking for 2026-12-22 returns today's (12-21) candles | Measured (paper) | 2026-12-21 |
| The past | Candles from three months ago (2026-09-21) are returned. The description in the official example says at most 1 year | Measured (paper), Official example | 2026-12-21 |
| A symbol that does not exist | HTTP 200, `rt_cd` `0`. `hts_kor_isnm` and `prdy_vrss_sign` are missing from `output1` and `output2` is an empty array | Measured (paper) | 2026-12-21 |
| Market code | `NX` and `UN` return 120 candles | Measured (paper) | 2026-12-21 |
| Same-day-only minute candles `inquire-time-itemchartprice` (`FHKST03010200`) | 30 per request. Asking for the future time `150000` at 11:59 during market hours returns candles from `150000` to `143100` with volume-0 candles mixed in. hoga does not use this API | Measured (paper) | 2026-12-21 |
| Response of the live server | Today's minute candles and those of a week earlier (621 candles) were read by the decoder written against the paper server | Measured (live) | 2026-12-22 |
| The candle for a minute with no trades | | Unverified | |

## Realtime

Measured on the paper server (`ws://ops.koreainvestment.com:31000`) with Samsung Electronics (`005930`) on 2026-12-22 at 09:26–10:00 (during market hours). Order updates were not measured.

### Connection key and connection

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Issuing the connection key | `POST /oauth2/Approval` on the REST address, with a JSON body of `grant_type` (`client_credentials`), `appkey` and `secretkey`. Note the name `secretkey`, not `appsecret`. No access token is needed | Official example, Measured (paper) | 2026-12-22 |
| Response to issuance | HTTP 200 with one field, `approval_key`: 36 characters in the form of a UUID. Response time 3.7 s during market hours | Measured (paper) | 2026-12-22 |
| Issuing again | A key issued at 09:26 worked until at least 09:46. A second key was issued for the same app key at 09:52, and at 10:17 the first key was answered with `OPSP0011`. So a key stops working either when a newer one is issued or within an hour; the first is the likelier reading, since the official example keeps a key for 24 hours | Measured (paper); the cause is an inference | 2026-12-22 |
| Lifetime of the connection key; whether issuance sends a KakaoTalk notification | The official example issues a new key after 24 hours | Official example for the 24 hours; otherwise Unverified | 2026-12-22 |
| Path of the WebSocket request | `/tryitout/H0STCNT0`, `/tryitout` and `/` were all answered with `101 Switching Protocols`. The official example uses `/tryitout` followed by a `tr_id` | Measured (paper) | 2026-12-22 |
| Where the connection key travels | Not in the handshake. It is in the header of every subscription message | Official example, Measured (paper) | 2026-12-22 |
| Connections per app key | One. A second connection is accepted at the WebSocket level, but its first subscription message is answered with `OPSP8996` "ALREADY IN USE appkey" and the server closes that connection. The first connection keeps receiving data | Measured (paper) | 2026-12-22 |
| Reconnecting | After the connection is closed, with a close frame or by dropping the socket, a new connection can subscribe again at once (tried about 1 s later) | Measured (paper) | 2026-12-22 |
| Live server | Issuing a key and connecting to `ws://ops.koreainvestment.com:21000` work as on paper. The six market data `tr_id`s all delivered for `005930`, and the positions hoga reads held the same fields (86 KRX, 31 NXT and 68 consolidated trades in 6 s each) | Measured (live) | 2026-12-22 |
| The number of connections per key, and the subscription limit, on the live server | | Unverified | |

### Subscribing

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Subscription message | A text frame holding JSON: `{"header": {"approval_key", "custtype": "P", "tr_type", "content-type": "utf-8"}, "body": {"input": {"tr_id", "tr_key"}}}`. `tr_type` is `1` to subscribe and `2` to unsubscribe | Official example, Measured (paper) | 2026-12-22 |
| Response | A text frame holding JSON. `header` has `tr_id`, `tr_key` and `encrypt` (`N`). `body` has `rt_cd`, `msg_cd`, `msg1` and, on success, `output` with `iv` (16 characters) and `key` (32 characters), even for a subscription that is not encrypted | Measured (paper) | 2026-12-22 |
| Message codes | `OPSP0000` "SUBSCRIBE SUCCESS" (`rt_cd` `0`); `OPSP0001` "UNSUBSCRIBE SUCCESS" (`0`); `OPSP0002` "ALREADY IN SUBSCRIBE" (`1`); `OPSP0003` "UNSUBSCRIBE ERROR(not found!)" (`1`); `OPSP0008` "MAX SUBSCRIBE OVER" (`1`); `OPSP0009` "SUBSCRIBE ERROR : mci send failed" (`1`, for an empty `tr_key`); `OPSP0011` "invalid approval : " followed by the key that was sent (`1`); `OPSP8996` "ALREADY IN USE appkey" (`9`); `OPSP9999` "JSON PARSING ERROR : invalid json format" (`9`) | Measured (paper) | 2026-12-22 |
| Errors that close the connection | After `OPSP0011`, `OPSP8996` and `OPSP9999` the server closes the connection. After the other errors the connection stays open | Measured (paper) | 2026-12-22 |
| A wrong HTS ID | Subscribing to `H0STCNI9` with a `tr_key` that is not the HTS ID is answered with `rt_cd` `9`, `OPSP0017` "ERROR : htsid가잘못되었습니다" (the HTS ID is wrong), with `tr_id` `(null)` and an empty `tr_key`, and the server closes the connection | Measured (paper) | 2026-12-22 |
| The invalid key error repeats the key | `msg1` of `OPSP0011` contains the connection key that was sent. The message must not reach a log or an error as is (ADR-0011) | Measured (paper) | 2026-12-22 |
| Subscription limit per connection | 41, enforced by the server. The 42nd subscription is answered with `OPSP0008` and the connection stays open. The limit is shared by all `tr_id`s: with 41 trade subscriptions, an order book subscription is refused. Unsubscribing one frees one place | Measured (paper) | 2026-12-22 |
| The limit in the official example | The example raises an error above 40 subscriptions before connecting | Official example | 2026-12-17 |
| A symbol or `tr_id` that does not exist | Accepted with `OPSP0000` (`tr_key` `000000`; `tr_id` `H0XXXXX0`). No data follows. Whether such a subscription takes a place in the limit was not measured | Measured (paper) | 2026-12-22 |
| `tr_id`s for domestic stocks | Trades: `H0STCNT0` (KRX), `H0NXCNT0` (NXT), `H0UNCNT0` (consolidated). Order book: `H0STASP0`, `H0NXASP0`, `H0UNASP0`. Order updates: `H0STCNI0` live, `H0STCNI9` paper, with the HTS ID as `tr_key`. The six market data `tr_id`s are the same for paper and live, and all six delivered data on the paper server | Official example; Measured (paper) for the six | 2026-12-22 |

### Data messages

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Shape | A text frame of four parts separated by `\|`: an encryption flag (`0` plaintext, `1` encrypted), the `tr_id`, the number of records as three digits (`001`), and the fields separated by `^`. The fields have no names; the order is fixed per `tr_id` | Official example, Measured (paper) | 2026-12-22 |
| Several records in one message | Trades arrive with a count above one (up to `021` seen), and the fields of the records follow one another with no separator other than `^`. A KRX trade record has 47 fields, so a message with count `005` has 235. An order book message always had count `001` | Measured (paper) | 2026-12-22 |
| Fields per record | Trade: 47 for KRX, NXT and consolidated. Order book: 63 for KRX, 62 for NXT, 66 for consolidated. The positions that hoga reads (up to the total quantities) hold the same fields in all three. The official example lists 62 columns for the NXT trade and 65 for the NXT order book, which does not match what the paper server sends | Measured (paper) | 2026-12-22 |
| Fields of an order update | 26 | Official example | 2026-12-22 |
| Trade record | Among others: symbol code, trade time `STCK_CNTG_HOUR` (`HHMMSS`), price, sign and change from the previous close, change rate, open, high, low, best ask and bid, trade volume `CNTG_VOL`, cumulative volume and turnover, `CCLD_DVSN` (`1` and `5` seen), and the business date `BSOP_DATE` (`YYYYMMDD`). The date and the time together give an instant | Official example, Measured (paper) | 2026-12-22 |
| Order book record | Symbol code, time `BSOP_HOUR` (`HHMMSS`, no date), `HOUR_CLS_CODE`, ask prices 1 to 10, bid prices 1 to 10, ask quantities 1 to 10, bid quantities 1 to 10, total quantities, after-hours totals, the expected trade fields and others. Unlike the REST response, prices come before quantities | Official example, Measured (paper) | 2026-12-22 |
| Volume | In 25 seconds on one symbol: 78 trade messages and 115 order book messages | Measured (paper) | 2026-12-22 |
| Encrypted messages | Order updates arrive encrypted with AES-256-CBC and Base64; the key and IV are in the subscription response | Official example | 2026-12-17 |

### Order updates

Measured on the paper server on 2026-12-22 (10:26–10:27) with `H0STCNI9`, while placing a limit buy, amending its price, cancelling it, and then a market buy and a market sell of 2 shares of `005930`.

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Subscribing | `tr_id` `H0STCNI9` (paper; `H0STCNI0` live is Official), `tr_key` the HTS ID: the login ID exactly as the KIS site shows it, including a leading symbol if it has one. One subscription covers every account and symbol of that ID | Measured (paper) | 2026-12-22 |
| Encryption | The data message has the flag `1` and a base64 payload (192 characters for one record). It is AES-256-CBC with PKCS#7 padding; the key is the 32 characters of `output.key` and the IV the 16 characters of `output.iv` from the subscription response, each used as bytes as they are | Measured (paper) | 2026-12-22 |
| Records per message | Always `001` | Measured (paper) | 2026-12-22 |
| Fields per record | 23 after decryption, separated by `^`. The official example lists 26 columns | Measured (paper); Official example | 2026-12-22 |
| Positions 0 to 3 | 0: the HTS ID. 1: the account number, 10 digits. 2: the order number, 10 digits with leading zeros. 3: the original order number on an amend or cancel, otherwise empty | Measured (paper) | 2026-12-22 |
| Positions 4 to 8 | 4: `02` buy, `01` sell. 5: `0` new order, `1` amend, `2` cancel. 6: `00` limit, `01` market on the acceptance; `00` on the fill of a market order. 7: `0`. 8: the symbol code | Measured (paper) | 2026-12-22 |
| Positions 9 and 10 | On an acceptance: the order quantity (10 digits) and the order price (9 digits; `000000000` for a market order and for a cancel). On a fill: the quantity and the price of that fill | Measured (paper) | 2026-12-22 |
| Positions 11 to 16 | 11: the time, `HHMMSS`, with no date anywhere in the record. 12: `0` (refusal flag; a refusal was not seen). 13: `1` acceptance, `2` fill. 14: `1` on the acceptance of a new order, `2` on the acceptance of an amend or cancel and on fills. 15: the branch number, 5 digits. 16: the order quantity, 9 digits | Measured (paper) | 2026-12-22 |
| Positions 17 to 22 | 17: the account holder's name. 18: `1Y`. 19: `10`. 20: empty. 21: the symbol name. 22: empty on an acceptance, `000000000` on a fill | Measured (paper) | 2026-12-22 |
| What arrives when | Placing, amending and cancelling each produced one acceptance about when the REST response came. An amend and a cancel carry their own new order number at 2 and the order they target at 3. A market buy of 2 shares produced one acceptance and two fills of 1 share each; a market sell of 2 produced one acceptance and one fill of 2 | Measured (paper) | 2026-12-22 |
| A refused order, a partial fill of a limit order, the live server, more than one account under one ID | | Unverified | |

### Keepalive

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Keepalive message | A text frame holding `{"header":{"tr_id":"PINGPONG","datetime":"20261222093218"}}`. `datetime` is the server's date and time. It is not a WebSocket ping frame | Measured (paper) | 2026-12-22 |
| When it is sent | Every 10 to 11 seconds on a connection with no data (31 in 320 s). None arrived in 200 s on a connection where trades were flowing | Measured (paper) | 2026-12-22 |
| Answering | Sending the same text back as a text frame kept an idle connection open for 420 s. The official example answers with a WebSocket pong frame carrying the text; that was not tried | Measured (paper); Official example | 2026-12-22 |
| Not answering | The server closed the connection 101 s after it was opened, after 9 unanswered keepalives | Measured (paper) | 2026-12-22 |

## Specs

| Fact | Value | Confidence | Verified on |
|---|---|---|---|
| Machine-readable spec | `MCP/Kis Trading MCP/configs/` in the official repository has one JSON file per category (`domestic_stock.json` and others). Their contents and completeness have not been read yet | Official | 2026-12-17 |
| Terms for redistributing the files above and generating code from them | The repository shows no license | Unverified | |

## Impact on hoga

- **Token cache (ADR-0008)**: Every token issuance sends the user a KakaoTalk notification, so repeated restarts without a cache flood the user with notifications. This is one more reason to make configuring the file store the first step of the getting-started guide.
- **Token invalidation (open question in ADR-0008)**: Reissuance while a valid token exists was measured to return the same token. Within that window there is no conflict between processes. After 6 hours a new token is issued, but the old token was measured to keep working. Processes that share a key and each issue their own token do not invalidate one another's tokens.
- **Token expiry calculation (ADR-0008)**: Trusting `expires_in` computes the expiry of a reused token later than it really is. Only `access_token_token_expired` is used.
- **Rate limiter (ADR-0009)**: The server counts by processing time and processing delays are large, so a limiter that only keeps the send interval cannot eliminate rejections. Bursting up to the limit is not usable; requests must be spaced evenly, and the `EGW00201` responses that still occur must be retried, for queries only.
- **Connection reuse**: Idle connections are closed after about 5 seconds, so the connection pool's idle timeout must be shorter than that. Otherwise requests are sent on closed connections, and for an order that means an unknown outcome (ADR-0007).
- **Timeouts**: Paper server responses often take 3–5 seconds, so the default timeout must be comfortably longer than that.
- **Encryption of the realtime connection (ADR-0012)**: The two ports of the official address accept plaintext only. That means the connection key and order updates travel unencrypted. hoga uses this connection only when the user has explicitly allowed plaintext connections in the builder. Whether another address offers `wss://` is checked before the realtime spec is written.
- **Candles (kis-candle)**: Candle queries have no continuation header, more candles can exist even when the response is not full (the oldest monthly or yearly candle goes missing), and candles for days that were not requested arrive with no error indication. hoga moves the end date back and keeps asking until an empty response arrives, discards candles outside the requested range, and checks order and duplicates.
- **Subscription limit (README goal 2)**: Connection management is designed on the assumption of 40 per connection.
