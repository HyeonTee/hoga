# Glossary

This file fixes the meaning of the words used in hoga's docs and code. Korean brokerage terms often carry several meanings in one word, so the code uses a different name for each meaning. The Korean term is given because it is what the brokers' own documents and screens use.

Type names here are a direction and are settled when the spec is written. Update the table when a name is settled.

## Words with more than one meaning

| Korean | Meaning | Name in code |
|---|---|---|
| 호가 | Order book: the table of buy and sell orders stacked by price | `OrderBook` |
| 호가 | Level: one row of that table (a price and the quantity resting there) | `Level` |
| 호가 단위 | Tick size: the smallest price step in a price band | `TickSize` |
| 체결 | Trade: one transaction in the market, whoever made it | `Trade` |
| 체결 | Fill: an execution of my own order | `Fill` |
| 체결 통보 | Order update: the realtime notice that my order was accepted, filled, amended, cancelled or rejected | `OrderUpdate` |
| 잔고 | Balance: the account's cash and valuation | `Balance` |
| 잔고 | Position: a holding (broker screens often call this 잔고 too) | `Position` |
| 매수 가능 | Buying power: how much of a symbol an account can buy now, as an amount and a quantity | `BuyingPower` |
| 미수 | Margin buying: buying more than the cash covers. The rest must be paid by the settlement date. Not the same as a credit loan (신용) | `BuyingPower::margin_amount`, `margin_quantity` |
| 예수금 | Deposit: the cash in an account. A purchase lowers it only when it is settled, two business days later | `Balance::deposit` |
| D+2 추정예수금 | Deposit after settlement: what the deposit will be once the trades made so far are settled | `Balance::settled_deposit` (Kiwoom) |
| 추정예탁자산 | Estimated assets: what Kiwoom Securities estimates an account is worth, cash and positions together, after the fees and the tax that selling the positions would cost | `Balance::estimated_assets` (Kiwoom) |
| 포트폴리오 | Portfolio: one account's balance and positions seen at the same moment | `Portfolio` |
| 시장 | Market: the country-level market a symbol belongs to | `Market` |
| 시장 | Venue: the exchange where an order is executed | `Venue` |

In prose, do not write "trade" or "book" loosely. Say "order book", "level", "trade" (market) and "fill" (mine), as above.

## Symbols and venues

| Korean | Meaning | Name in code |
|---|---|---|
| 종목 | Symbol: what is traded. Carries no venue (ADR-0004) | `Symbol` |
| 종목 코드 | Symbol code: the short code for a symbol. May contain letters | part of `Symbol` |
| 표준 코드 | Standard code: the 12-character ISIN of a symbol (`KR7005930003`) | `ListedSymbol::isin` |
| 상장 종목 | Listed symbol: a symbol together with its name, listing and kind, and whatever else the broker publishes about it, such as its standard code or its state | `ListedSymbol` |
| 상장 시장 | Listing: the board a symbol is listed on, KOSPI, KOSDAQ or KONEX. Not the country-level market and not a venue | `Listing` |
| 증권 종류 | Security kind: what a listed symbol is, such as a stock, an ETF or an ETN | `SecurityKind` |
| 상장주식수 | Listed shares: how many shares of a symbol are listed | `ListedSymbol::shares` |
| 거래정지 | Trading halt: the exchange has stopped trading in a symbol | `SymbolState::halted` |
| 관리종목 | Administrative issue: a symbol the exchange has flagged as at risk of delisting | `SymbolState::administrative_issue` |
| 투자유의 | Trading warning: a restriction the exchange has put on a symbol, such as investment warning (투자경고), investment risk (투자위험), short-term overheated (단기과열) or liquidation trading (정리매매) | `TradingWarning` |
| 종목 상태 | Symbol state: whether a listed symbol is halted, an administrative issue or under a trading warning, reported together | `SymbolState` |
| 한국거래소 | KRX, the Korea Exchange | `Venue::Krx` |
| 대체거래소 | Alternative trading system: Nextrade (NXT) | `Venue::Nxt` |
| 자동주문전송 | Smart order routing (SOR): the broker picks the venue for the order | `Routing::Smart` |
| 시세의 범위 | Quote source: whether market data is one venue's or several combined | `QuoteSource` |
| 통합 시세 | Consolidated data: trading on several venues combined. Not the same as smart order routing | `QuoteSource::Consolidated` |

## Orders

| Korean | Meaning | Name in code |
|---|---|---|
| 매수, 매도 | Buy, sell: the side of an order | `Side::Buy`, `Side::Sell` |
| 지정가, 시장가 | Limit, market: the order type | `OrderType::Limit`, `OrderType::Market` |
| 접수 | Accepted: the broker took the order and issued an order number. Not a fill | success of `place` |
| 주문 참조 | Order reference: the value that identifies an accepted order. Holds the account, branch number, order number and routing | `OrderRef` |
| 정정 | Amend: change the price or quantity of an accepted order. Creates a new order number | `amend` |
| 취소 | Cancel: remove the remaining quantity of an accepted order | `cancel` |
| 미체결 | Remaining: quantity that was accepted and has not been filled | `remaining` |
| 원주문 | Original order: the order an amend or cancel targets | `original` |
| 주문 내역 | Order history: the list of orders placed. Amends and cancels each appear as a row | `orders`, `OrderRecord`, `OrderKind` |
| 결과 불명 | Unknown outcome: the order was sent and it is not known whether it was accepted (ADR-0007) | `OrderOutcomeUnknown` |
| 대조 | Reconciliation: looking for an unknown-outcome order in the order history. The result is a list of candidates | `find_orders`, `Error::order_sent_at` |
| 변경 요청 | Mutation: an order, amend or cancel. A request that is never resent | docs only |

## Market data

| Korean | Meaning | Name in code |
|---|---|---|
| 현재가 | Quote: the last traded price and the summary that comes with it | `Quote` |
| 봉 | Candle: open, high, low, close and volume over a period. Daily, weekly, monthly or yearly; identified by a date | `Candle` |
| 분봉 | Minute candle: a one-minute candle; identified by its start time | `MinuteCandle` |
| 봉의 기간 | Candle period: the span one candle covers. Day, week, month or year | `CandlePeriod` |
| 수정주가 | Adjusted price: past prices restated for splits, rights and the like, to match today's share count. `Candle` prices are adjusted | |
| 개장일, 휴장일 | Market day: one calendar day with whether the market opens on it. A day on which it does not open is a market holiday | `MarketDay`, `MarketDay::open` |
| 거래일 | Trading day: a calendar date. Carries no time zone (ADR-0015) | `jiff::civil::Date` |
| 시각 | Time: an instant, independent of time zone. Trade time, order time and so on (ADR-0015) | `jiff::Timestamp` |
| 가격 차이 | Price change: the difference of two prices. Can be negative, as in the change from the previous close (ADR-0005) | `PriceChange` |
| 기준가 | Base price: the price the day's change and the price limits are computed from. Usually the previous close | `Quote::base_price` |
| 실시간 연결 | Realtime connection: the WebSocket connection a broker pushes market data over | `Realtime` |
| 구독 | Subscription: a standing request for the realtime records of some symbols. Ends when dropped | `Subscription` |
| 공백 | Gap: a note in a subscription that records may be missing, and why | `Gap`, `Update::Gap` |
| 등락률 | Change rate: the move from the base price as a percentage. `3.91` means 3.91% | `Percent` |

## Environments and authentication

| Korean | Meaning | Name in code |
|---|---|---|
| 모의투자 | Paper trading: the environment that trades with virtual money | `Paper` |
| 실전 | Live: the environment that trades with real money | `LiveReadOnly`, `LiveTrading` |
| 모드 | Mode: the client's environment and order permission, expressed as a type parameter (ADR-0006) | `Kis<Paper>` and so on |
| 환경 | Environment: paper or live. Modes and credentials carry it as a type | `PaperEnvironment`, `LiveEnvironment` |
| 주문 권한 | Order permission: whether a mode may send orders, amends and cancels | `Permitted`, `Forbidden`, `OrdersAllowed` |
| 인증 정보 | Credentials: an app key and app secret pair. Its type says which environment it is for | `Credentials<E>` |
| 앱 키, 시크릿 | App key, app secret: the long-lived credentials a broker issues | secret types (ADR-0011) |
| 클라이언트 ID, 클라이언트 시크릿 | Client ID, client secret: what Toss Securities calls the same two credentials | `Credentials` of `hoga-toss` |
| 접속키 | Connection key: the credential issued for an app key and sent in every subscription message of the realtime connection. KIS calls it `approval_key` | secret type |
| 접근 토큰 | Access token: the short-lived credential issued for an app key and attached to requests | secret type |
| 계좌번호 | Account number: identifies an account and includes the product code. Only the last four digits are ever printed | `AccountId` |
| 계좌 핸들 | Account handle: a client bound to one account, for a broker whose key reaches several accounts. Account queries and orders go through it | `KisAccount` |
| 토큰 저장소 | Token store: where an access token is kept so that it can be reused after the process exits. The user must choose how it is stored (ADR-0008) | `TokenStore` |

## hoga's own words

| Term | Meaning | Name in code |
|---|---|---|
| Broker (증권사) | A brokerage hoga integrates with | |
| Foundation type | A shared type whose shape does not change as more brokers are implemented. Lives in `hoga-core` from the start (ADR-0002) | |
| Common interface | The broker-independent traits and response types. Extracted after two brokers are implemented (ADR-0002, ADR-0003) | |
| `dyn` companion | The form of a common trait that can be used as `dyn`, for choosing a broker at run time (ADR-0003) | `DynBroker`, `DynMarketData` |
| Supported scope | What a client takes within a trait it implements: which quote sources, candle periods, routings and order types. Asked as a value before calling (ADR-0003) | `MarketDataSupport`, `TradingSupport` |
| Broker's default | What a call uses when it names no quote source, and where an order goes when it names no routing: KRX at KIS and Kiwoom, the consolidated feed and consolidated routing at Toss Securities (ADR-0022) | |
| Account sequence | The number Toss Securities assigns to an account of a client and expects in each request on that account. Not the account number (ADR-0022) | `AccountSeq` |
| Declaration | The message that states every realtime subscription of a Toss Securities connection at once; a new one replaces the previous one | |
| Group | A set of Toss Securities APIs whose calls are counted together against one rate limit (`MARKET_DATA`, `ORDER`, …). hoga keeps one rate limiter for each | `Group` (internal) |
| Fake broker | A broker that exists only in memory, with one account and the prices a test gives it, for testing code written against the common interface (ADR-0016) | `FakeBroker` |
| Broker-specific feature | A feature that is not in the common interface and is reachable only through the broker's own module | |
| Raw call | A call to a broker API hoga has no method for: the caller names the API and reads the response, hoga supplies the token, rate limiter, retries and error classification (ADR-0021) | `raw_query`, `raw_mutation` |
| Broker facts | How a broker's API actually behaves, as recorded in `docs/brokers/` | |
| Spec watch | The scheduled comparison of a broker's official repository with the commit the broker facts were last read against, which opens an issue when a part hoga relies on changed (ADR-0019) | |
| Server check | The daily run of every query of the common interface, and of realtime data, against the brokers' paper trading servers, which opens an issue when one fails (ADR-0020) | |
| Broker-implementation items | Items in `hoga-core` used only when implementing a broker crate. Not re-exported to users (ADR-0016) | `hoga_core::broker` |
| Query and mutation | Requests that may be resent, and requests that must not be (orders, amends, cancels). A distinction made in the transport layer (ADR-0007) | `Query`, `Mutation` |
| Retry policy | How many times and how far apart a query is resent | `RetryPolicy` |
| API ID | Kiwoom Securities' identifier for one operation of its REST API, such as `ka10001`. Sent in the `api-id` header. Kiwoom counts its rate limit per API ID | internal |
| Next key | The value a broker returns with one page of a result, to be sent back to ask for the next page | internal (`NextKey`) |
| Shared state | State shared by clients of the same broker, environment, key and address (the rate limiter, token issuance). Kept in a process-wide registry (ADR-0009) | `SharedKey`, `SharedRegistry` |
