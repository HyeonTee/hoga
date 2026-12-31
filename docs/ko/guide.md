# hoga 시작 가이드

hoga로 증권사 Open API를 처음 호출하는 방법을 안내합니다. 이 가이드를 마치면 다음을 할 수 있습니다.

- 모의투자 서버에서 시세를 조회하고 주문을 내고 취소합니다.
- 실시간 체결가와 주문 체결 통보를 받습니다.
- 증권사를 바꿔도 고칠 필요가 없는 코드를 작성하고, 계좌 없이 테스트합니다.
- 실전 서버로 안전하게 넘어갑니다.

준비물은 Rust 1.89 이상과 증권사 계좌입니다. 한국투자증권, 키움증권, 토스증권 중 사용할 증권사의 절만 따라 해도 됩니다.

토스증권에는 모의투자가 없습니다. 모의투자 서버에서 연습하는 2~4절은 한국투자증권과 키움증권을 기준으로 설명하고, 토스증권에서 다른 점을 따로 적었습니다.

> 참고: 이 가이드는 0.3을 기준으로 합니다. 0.3은 아직 배포 전입니다. crates.io에 있는 0.2를 사용한다면 [0.2.1의 가이드](https://github.com/HyeonTee/hoga/blob/v0.2.1/docs/ko/guide.md)를 참고하세요.

이 가이드는 요약입니다. 기준 문서는 영어이며, 내용이 다르면 영어 문서를 따르세요.

- 기능별 정확한 동작: [`docs/spec/`](../spec/README.md)
- 증권사 서버에서 확인한 사실: [`docs/brokers/`](../brokers/README.md)
- 타입과 메서드 설명: [docs.rs/hoga](https://docs.rs/hoga)

## 1. 준비하기

### 한국투자증권 키 발급받기

1. 한국투자증권 계좌를 만들고 [KIS Developers](https://apiportal.koreainvestment.com)에서 Open API를 신청하세요.
2. 모의투자를 신청하고 모의투자용 앱 키와 앱 시크릿을 발급받으세요. 실전용 키와는 다른 값입니다.
3. 모의투자 계좌번호를 확인하세요. 실전 계좌와 번호가 다릅니다.

한국투자증권을 사용할 때는 다음을 기억하세요.

- 계좌번호는 앞 8자리와 상품 코드 2자리입니다. 일반 주식 계좌의 상품 코드는 `01`이므로 `12345678-01`처럼 적습니다.
- 토큰을 발급받을 때마다 카카오톡 알림이 오고, 토큰은 1분에 한 번만 발급받을 수 있습니다. `token_cache_dir`로 토큰 보관 디렉터리를 지정하면 발급받은 토큰을 다시 사용합니다.
- 실시간 주문 체결 통보를 받으려면 HTS ID가 필요합니다. HTS ID는 한국투자증권 사이트의 로그인 ID입니다. 사이트에 보이는 그대로, 앞에 기호가 있으면 기호까지 입력하세요.
- 실시간 연결은 앱 키 하나에 하나만 맺을 수 있습니다. 같은 키로 연결한 다른 프로그램이 있으면 먼저 종료하세요.

### 키움증권 키 발급받기

1. 키움증권 사이트에서 "상시모의투자"를 신청하세요. 기간(최대 3개월)과 금액을 고를 수 있습니다.
2. [키움 REST API 포털](https://openapi.kiwoom.com)에 모의투자 계좌를 등록하고 앱 키와 앱 시크릿을 발급받으세요.
3. 프로그램을 실행할 컴퓨터의 IP 주소를 포털에 등록하세요. 계좌를 등록한 PC의 주소는 포털이 자동으로 등록합니다.

키움증권을 사용할 때는 다음을 기억하세요.

- 키움증권은 등록한 IP 주소에서 보낸 요청에만 응답합니다. 내 컴퓨터에서 되던 프로그램이 서버에서 실패하면 IP 등록부터 확인하세요.
- 앱 키 하나는 계좌 하나에 속합니다. 그래서 키움증권을 호출할 때는 계좌번호를 넘기지 않습니다.
- 모의투자 키는 모의투자 기간이 끝나는 날 만료됩니다. 기간이 끝나면 모의투자를 다시 신청하고 키를 새로 발급받으세요.
- 실전 키는 포털에서 한 번만 내려받을 수 있습니다.
- 같은 키로 토큰을 새로 발급받으면 이전 토큰은 사용할 수 없습니다. 같은 키를 여러 프로그램에서 사용하려면 `token_cache_dir`에 같은 디렉터리를 지정해 토큰을 공유하세요.

### 토스증권 키 발급받기

1. 토스증권 WTS(웹)에 로그인해 설정 > Open API에서 클라이언트 ID와 클라이언트 시크릿을 발급받으세요.
2. 같은 화면에 프로그램을 실행할 컴퓨터의 IP 주소를 등록하세요. 바뀌지 않는 고정 IP 주소가 필요합니다.
3. 주문하려면 토스증권 앱에서 계좌의 거래소 설정이 "통합"인지 확인하세요. 다른 설정에서는 토스증권이 국내 주식 주문을 거부합니다.

토스증권을 사용할 때는 다음을 기억하세요.

- 발급받은 키는 실전 키입니다. 이 키로 낸 주문은 실제 계좌에서 체결됩니다.
- 유효한 토큰은 클라이언트 ID마다 하나입니다. 토큰을 새로 발급받으면 이전 토큰은 바로 무효가 됩니다. 같은 키를 여러 프로그램에서 사용하려면 `token_cache_dir`에 같은 디렉터리를 지정해 토큰을 공유하세요.
- 계좌는 계좌번호가 아니라 계좌 목록에서 받은 순번(`AccountSeq`)으로 지정합니다.
- 실시간 연결은 토스증권 계정 하나에 두 개까지 맺을 수 있습니다. 세 번째로 연결하면 가장 오래된 연결이 끊깁니다.
- 국내 주식만 지원합니다. 해외 주식과 조건 주문은 [직접 호출](#7-hoga에-없는-api-호출하기)로만 사용할 수 있습니다.

### 환경 변수 설정하기

키는 환경 변수로 전달하세요. hoga는 `.env` 파일을 읽지 않습니다.

| 변수 | 내용 |
|---|---|
| `HOGA_KIS_PAPER_APP_KEY`, `HOGA_KIS_PAPER_APP_SECRET` | 한국투자증권 모의투자 |
| `HOGA_KIS_LIVE_APP_KEY`, `HOGA_KIS_LIVE_APP_SECRET` | 한국투자증권 실전 |
| `HOGA_KIWOOM_PAPER_APP_KEY`, `HOGA_KIWOOM_PAPER_APP_SECRET` | 키움증권 모의투자 |
| `HOGA_KIWOOM_LIVE_APP_KEY`, `HOGA_KIWOOM_LIVE_APP_SECRET` | 키움증권 실전 |
| `HOGA_TOSS_LIVE_CLIENT_ID`, `HOGA_TOSS_LIVE_CLIENT_SECRET` | 토스증권 실전 |

키를 `.env` 파일에 저장했다면 셸에서 불러온 뒤 프로그램을 실행하세요.

```sh
set -a; . ./.env; set +a
cargo run
```

> 주의: `.env` 파일을 `.gitignore`에 추가하세요. 모의투자 키는 `PAPER` 변수에, 실전 키는 `LIVE` 변수에만 넣으세요.

### 의존성 추가하기

`Cargo.toml`에 hoga와 tokio를 추가하세요.

```toml
[dependencies]
hoga = { version = "0.3", features = ["kis", "kiwoom", "toss"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

`features`에는 사용할 증권사만 적으세요. 비동기 런타임은 tokio만 지원합니다.

## 2. 시세 조회하기

클라이언트를 만들고 삼성전자의 현재가를 조회하세요.

```rust
use hoga::kis::Kis;
use hoga::Symbol;

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga::Result<()> {
    // 따로 지정하지 않으면 모의투자 서버에 접속합니다
    let kis = Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(".hoga")? // 토큰을 보관할 디렉터리
        .build()
        .await?;

    let samsung = Symbol::kr("005930")?;
    let quote = kis.quote(samsung).await?;
    println!("{samsung} 현재가 {}", quote.price);
    Ok(())
}
```

키움증권 클라이언트는 `hoga::kiwoom::Kiwoom::builder()`로 같은 방법으로 만듭니다.

토스증권 클라이언트는 `live()`를 먼저 호출해야 만들 수 있습니다. 다음 클라이언트는 실전 서버에 접속하지만 조회만 할 수 있습니다.

```rust
use hoga::toss::Toss;

let toss = Toss::builder()
    .live()
    .credentials_from_env()?
    .token_cache_dir(".hoga")?
    .build()
    .await?;
let quote = toss.quote(samsung).await?;
```

증권사가 주지 않는 값은 `None`입니다. 예를 들어 토스증권의 현재가 조회는 현재가만 주므로 `quote.change`(전일 대비)와 `quote.volume`(거래량)이 `None`입니다. 한국투자증권과 키움증권에서는 두 값을 모두 받습니다.

시세의 출처도 다릅니다. 따로 지정하지 않으면 한국투자증권과 키움증권은 KRX 시세를, 토스증권은 KRX와 NXT를 합친 통합 시세를 조회합니다. 토스증권에서는 통합 시세만 조회할 수 있습니다.

`.hoga` 디렉터리에는 접근 토큰을 저장합니다. 이 디렉터리도 `.gitignore`에 추가하세요. 토큰을 파일로 남기지 않으려면 `token_cache_dir` 대신 `token_in_memory()`를 사용하세요. 이때는 프로그램을 시작할 때마다 토큰을 새로 발급받습니다.

호가, 봉, 잔고, 종목 목록 조회는 기능별 예제를 참고하세요.

- [한국투자증권 예제](../../crates/hoga-kis/examples)
- [키움증권 예제](../../crates/hoga-kiwoom/examples)
- [토스증권 README](../../crates/hoga-toss/README.md)

## 3. 모의 주문 내기

모의투자 서버에 주문을 내고 취소하세요. 한국투자증권은 계좌 핸들(handle)을 만들어 주문합니다.

```rust
use hoga::{AccountId, Order, Price, Quantity};

let account = kis.account(AccountId::new("12345678-01")?)?;
let order = Order::buy(samsung, Quantity::from(1_u32)).limit(Price::from(70_000_u32))?;
let placed = account.place(&order).await?;
println!("주문번호 {}", placed.number());

account.cancel(&placed).await?;
```

키움증권은 계좌 핸들 없이 `kiwoom.place(&order)`, `kiwoom.cancel(&placed)`를 호출합니다.

토스증권에는 모의투자 서버가 없습니다. 주문 코드는 [5절](#5-증권사-공통-코드-작성하기)의 `FakeBroker`로 먼저 시험하고, 실전 주문은 [6절](#6-실전-서버로-넘어가기)을 참고하세요.

> 참고: 주문을 정정하면 주문번호가 바뀝니다. 정정한 뒤에는 `amend`가 반환한 값을 사용하세요.

### 실패한 주문 처리하기

hoga는 주문, 정정, 취소 요청을 한 번만 보냅니다. 응답을 받지 못한 요청을 다시 보내면 주문이 두 번 접수될 수 있기 때문입니다. 주문이 실패하면 접수되지 않은 것이 확실한지 먼저 확인하세요.

```rust
match account.place(&order).await {
    Ok(placed) => println!("접수됨: {}", placed.number()),
    // 접수되지 않은 것이 확실합니다. 다시 주문해도 됩니다
    Err(error) if error.order_definitely_not_placed() => println!("접수되지 않음: {error}"),
    // 접수되었을 수 있습니다. 다시 주문하지 말고 주문 내역에서 찾으세요
    Err(error) => {
        let since = error.order_sent_at().unwrap_or_else(hoga::jiff::Timestamp::now);
        let candidates = account.find_orders(&order, since).await?;
        println!("같은 조건으로 접수된 주문 {}건", candidates.len());
    }
}
```

## 4. 실시간 데이터 받기

실시간 데이터는 구독마다 스트림(stream) 하나로 받습니다. 연결이 끊기면 hoga가 다시 연결하고 구독을 복구합니다. 그 사이에 데이터가 빠졌을 수 있으면 스트림에서 `Update::Gap`을 받습니다.

삼성전자의 실시간 체결가를 구독하세요.

```rust
use hoga::Update;

// 한국투자증권의 실시간 연결은 암호화되지 않으므로 allow_plaintext()로 허용해야 합니다
let realtime = kis.realtime().allow_plaintext().connect().await?;
let mut trades = realtime.trades(&[samsung]).await?;
while let Some(update) = trades.next().await {
    match update? {
        Update::Data(trade) => println!("{} x {}", trade.price, trade.quantity),
        Update::Gap(gap) => println!("체결이 빠졌을 수 있음: {gap:?}"),
        _ => {}
    }
}
```

키움증권은 `kiwoom.realtime().connect()`, 토스증권은 `toss.realtime().connect()`로 연결합니다. `allow_plaintext()`는 필요 없습니다.

주문 체결 통보는 증권사마다 구독하는 방법이 다릅니다.

- 한국투자증권: `realtime.orders(&hts_id)?.order_updates().await?`
- 키움증권: `realtime.order_updates().await?`
- 토스증권: `realtime.orders(account.seq()).order_updates().await?`

구독을 해지하려면 스트림을 드롭(drop)하세요. 따로 호출할 해지 함수는 없습니다.

## 5. 증권사 공통 코드 작성하기

세 증권사는 같은 공통 트레이트(trait)를 구현합니다. 시세 조회는 `MarketData`, 계좌 조회는 `Account`, 주문은 `Trading`이고, `Broker`는 이 셋을 합친 트레이트입니다. 전략 코드를 공통 트레이트로 작성하면 증권사를 바꿔도 코드를 고칠 필요가 없고, 계좌 없이 테스트할 수 있습니다.

다음은 현재가에 1주를 매수하는 함수입니다.

```rust
use hoga::{Broker, Order, Quantity, Symbol};

async fn buy_one(broker: &impl Broker, symbol: Symbol) -> hoga::Result<()> {
    let quote = broker.quote(symbol).await?;
    let order = Order::buy(symbol, Quantity::from(1_u32)).limit(quote.price)?;
    broker.place(&order).await?;
    Ok(())
}
```

`buy_one`에는 한국투자증권과 토스증권의 계좌 핸들, 키움증권 클라이언트, `hoga-test`의 `FakeBroker`를 넘길 수 있습니다. `FakeBroker`는 메모리에서 동작하는 가짜 증권사입니다. 테스트에서 현금과 가격을 정하고, 코드를 실행한 뒤 잔고를 확인하세요. 사용법은 [hoga-test README](../../crates/hoga-test/README.md)를 참고하세요.

## 6. 실전 서버로 넘어가기

실전 서버에 접속하려면 `live()`를, 실전 주문을 내려면 `allow_live_orders()`를 추가로 호출하세요.

```rust
// 조회만 할 수 있습니다. 이 클라이언트로 주문하는 코드는 컴파일되지 않습니다
let viewer = Kis::builder()
    .live()
    .credentials_from_env()?
    .token_cache_dir(".hoga")?
    .build()
    .await?;

// 실전 주문까지 할 수 있습니다
let trader = Kis::builder()
    .live()
    .allow_live_orders()
    .credentials_from_env()?
    .token_cache_dir(".hoga")?
    .build()
    .await?;
```

토스증권도 같은 방법으로 주문을 허용합니다. 계좌 목록에서 계좌를 골라 핸들을 만든 뒤 주문하세요.

```rust
use hoga::toss::Toss;

let toss = Toss::builder()
    .live()
    .allow_live_orders()
    .credentials_from_env()?
    .token_cache_dir(".hoga")?
    .build()
    .await?;

// 순번은 저장해 두고 다시 사용할 수 있습니다: toss.account(AccountSeq::new(순번)?)
for entry in toss.accounts().await? {
    println!("{} {:?} 순번 {}", entry.number, entry.kind, entry.seq.get());
}
```

> 주의: 위 코드는 계좌번호를 화면에 출력합니다. 출력 결과를 공유하지 마세요.

토스증권 주문은 항상 통합 주문(SOR)으로 나갑니다. 주문에 KRX나 NXT를 지정하면 hoga가 요청을 보내지 않고 `Unsupported` 오류를 반환합니다. 1억 원 이상의 주문은 별도 확인이 필요한데 `place`는 이 확인을 보내지 않으므로 토스증권이 주문을 거부합니다. 이런 주문은 [7절](#7-hoga에-없는-api-호출하기)의 방법으로 직접 보내세요.

실전 서버로 넘어가기 전에 다음을 확인하세요.

- 모의투자 서버에서 주문, 정정, 취소와 실패한 주문 처리를 모두 시험하세요. 토스증권을 사용한다면 `FakeBroker`로 시험한 뒤 실전에서 1주로 시작하세요.
- 실전 서버에는 조회 전용 클라이언트로 먼저 접속하세요.
- 모의투자 서버와 실전 서버는 지원하는 기능이 다릅니다. 예를 들어 한국투자증권 모의투자 서버는 NXT 주문과 개장일 조회를 지원하지 않습니다. 지원 여부는 `market_data_support()`와 `trading_support()`로 확인하세요.
- hoga가 실제 서버에서 확인한 범위는 [README의 표](../../README.ko.md#계획)를 참고하세요. 키움증권과 토스증권의 실전 주문은 확인하지 않았습니다.

> 주의: hoga를 사용해 발생한 투자 손실과 그 밖의 모든 결과는 사용자 본인의 책임입니다.

## 7. hoga에 없는 API 호출하기

hoga는 증권사 API 수백 개 중 공통으로 쓰는 것만 메서드로 제공합니다. 나머지 API는 `raw_query`와 `raw_mutation`으로 호출하세요. 토큰, 호출 제한, 재시도, 오류 분류는 hoga가 처리합니다. 경로와 요청·응답 형식은 증권사 문서를 따르세요.

다음은 한국투자증권의 종목별 거래원 조회를 호출하는 코드입니다.

```rust
use hoga::kis::RawQuery;

let response = kis
    .raw_query(
        RawQuery::get("/uapi/domestic-stock/v1/quotations/inquire-member", "FHKST01010600")
            .param("FID_COND_MRKT_DIV_CODE", "J")
            .param("FID_INPUT_ISCD", "005930"),
    )
    .await?;
println!("{}", response.text()?); // 또는 response.decode::<내 타입>()?
```

토스증권에서는 경로와 함께 호출 제한 그룹을 지정합니다. 그룹 이름은 토스증권 문서의 API 설명에 "Rate Limits Group"으로 나와 있습니다. 다음은 미국 주식의 등락률 상위 종목을 조회하는 코드입니다.

```rust
use hoga::toss::{ApiGroup, RawQuery};

let response = toss
    .raw_query(
        RawQuery::get("/api/v1/rankings", ApiGroup::Ranking)
            .param("type", "TOP_GAINERS")
            .param("marketCountry", "US")
            .param("duration", "1d"),
    )
    .await?;
```

- 계좌가 필요한 API는 계좌 핸들의 `account.raw_query(..)`로 호출하세요. `raw_mutation`은 주문을 허용한 계좌 핸들에만 있습니다.
- 경로에 들어가는 주문 ID 같은 값은 `"/api/v1/orders/{orderId}"`처럼 자리를 적고 `.path_value("orderId", id)`로 채우세요.
- `decode`는 응답의 `result` 안쪽만 읽습니다. 응답 전체는 `text()`로 확인하세요.

직접 호출할 때는 다음을 지키세요.

- 경로, `tr_id`, API ID, 파라미터 이름은 문자열 리터럴로 작성하세요.
- 주문처럼 계좌 상태를 바꾸는 요청은 `raw_mutation`으로 보내세요. hoga는 실패한 `raw_query`를 다시 보낼 수 있지만, `raw_mutation`은 한 번만 보냅니다.
- 키움증권은 조회와 주문이 모두 `POST`라서 hoga가 둘을 구분하지 못합니다. hoga가 아는 주문 API는 `raw_query`가 거부합니다. 그 밖의 API는 조회인지 주문인지 직접 확인하세요.

## 8. 오류 해결하기

오류 종류는 `error.kind()`로, 증권사가 보낸 코드와 메시지는 `error.broker()`로 확인하세요.

| 종류 | 의미 | 먼저 확인할 것 |
|---|---|---|
| `Configuration` | 설정이 잘못되었습니다. 요청은 보내지 않았습니다 | 환경 변수의 이름과 값, 토큰 파일의 권한 |
| `Auth` | 키가 틀렸거나 권한이 없습니다 | 모의투자 키와 실전 키가 바뀌지 않았는지, 키움증권이나 토스증권이라면 IP 등록 |
| `RateLimited` | 호출 제한에 걸렸습니다 | 같은 키를 쓰는 다른 프로그램이 있는지 |
| `NotFound` | 종목이나 주문번호를 찾을 수 없습니다 | 종목 코드 |
| `OrderRejected` | 증권사가 주문을 거부했습니다. 주문은 접수되지 않았습니다 | `error.broker()`의 메시지(잔고 부족, 가격 범위 등) |
| `OrderOutcomeUnknown` | 주문을 보냈지만 결과를 알 수 없습니다. 접수되었을 수도 있습니다 | 다시 주문하지 말고 `find_orders`로 확인 |
| `MarketClosed` | 장이 열려 있지 않습니다 | 현재 시각, 휴장일 |
| `Unsupported` | 해당 증권사나 서버가 지원하지 않는 기능입니다 | 모의투자 서버의 제한 사항 |
| `Transport` | 연결에 실패했거나 응답이 제시간에 오지 않았습니다 | 네트워크 상태 |
| `Decode` | 응답을 해석하지 못했습니다 | 증권사 API가 바뀌었을 수 있습니다. 이슈를 등록하세요 |

다음은 증권사별로 자주 만나는 오류 코드입니다.

- 한국투자증권 `EGW00133`: 1분 안에 토큰을 두 번 요청했습니다. `token_cache_dir`로 토큰을 보관하세요.
- 한국투자증권 `EGW00201`: 초당 호출 횟수를 넘었습니다. 같은 키를 여러 프로세스에서 사용하는지 확인하세요. 호출 제한은 프로세스마다 따로 셉니다.
- 키움증권 `8010`: 토큰을 발급받은 IP와 요청을 보낸 IP가 다릅니다.
- 키움증권 `8005`: 토큰이 유효하지 않습니다. 같은 키로 다른 프로그램이 토큰을 새로 발급받았는지 확인하세요.
- 토스증권 `ip-not-allowed`: 등록하지 않은 IP에서 요청을 보냈습니다. WTS의 설정 > Open API에서 IP 주소를 등록하세요.
- 토스증권 `token-revoked`: 같은 키로 토큰이 새로 발급되어 이전 토큰이 무효가 되었습니다. 프로그램마다 `token_cache_dir`에 같은 디렉터리를 지정했는지 확인하세요.
- 토스증권 `investor-exchange-not-integrated`: 계좌의 거래소 설정이 "통합"이 아닙니다. 토스증권 앱에서 바꾸세요.
- 토스증권 `confirm-high-value-required`: 1억 원 이상의 주문입니다. `place`로는 낼 수 없습니다. 금액을 확인했다면 `raw_mutation`으로 본문에 `confirmHighValueOrder`를 넣어 보내세요.

문제를 해결하지 못했거나 hoga가 문서와 다르게 동작하면 [이슈](https://github.com/HyeonTee/hoga/issues)를 등록하세요. 이슈에 키, 토큰, 계좌번호를 넣지 마세요.
