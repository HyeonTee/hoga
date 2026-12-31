# hoga

[English](README.md) | 한국어

한국 증권사 Open API를 하나의 인터페이스로 다루는 비동기 Rust SDK입니다.

> **상태: 초기 개발 단계.** 한국투자증권(KIS), 키움증권, 토스증권의 국내 주식을 다룹니다. 세 증권사가 같은 공통 트레이트를 구현하고, 진입 크레이트 `hoga`로 함께 쓰며, `hoga-test`의 가짜 증권사로 계좌 없이 테스트할 수 있습니다. 0.x 버전에서는 공개 API가 바뀔 수 있습니다.

> **0.3은 아직 배포 전입니다.** 이 문서는 저장소의 현재 코드를 설명합니다. crates.io에 있는 버전은 토스증권이 없는 0.2이고, 그 문서는 [`v0.2.1` 태그](https://github.com/HyeonTee/hoga/tree/v0.2.1)에 있습니다.

> **비공식 프로젝트입니다.** hoga는 어떤 증권사와도 제휴하거나 승인받지 않았습니다.

이 문서는 요약입니다. 처음 쓰신다면 [시작 가이드](docs/ko/guide.md)를 따라 해 보세요. 목표와 설계 원칙 전체는 [영문 README](README.md)에, 기능별 동작은 [`docs/spec/`](docs/spec/README.md)에 있습니다. 코드의 문서와 오류 메시지는 영어로 되어 있습니다.

## 왜 만드나

증권사마다 인증, 요청 형식, 응답 형식, 실시간 프로토콜, 호출 제한이 모두 다릅니다. 그래서 자동매매 프로그램은 대개 한 증권사에 묶이고, 증권사를 바꾸려면 연동을 처음부터 다시 짜야 합니다. hoga는 전략 코드가 공통 타입만 알면 되도록 그 차이를 흡수하는 것을 목표로 합니다.

## 지금 되는 것

한국투자증권(`hoga::kis`), 키움증권(`hoga::kiwoom`), 토스증권(`hoga::toss`)의 국내 주식을 다룹니다. 실제 서버에서 어디까지 확인했는지는 증권사마다 다르므로 [아래 표](#계획)를 참고하세요.

- 현재가, 호가, 일·주·월·년봉, 분봉 (KRX, NXT, 통합). 토스증권은 통합 시세만 제공하고, 주·월·년봉은 없습니다
- 잔고와 보유 종목, 매수 가능 금액, 개장일 조회(한국투자증권)
- 상장 종목 목록 (종목 이름으로 코드 찾기)
- 주문, 정정, 취소, 당일 주문 조회, 결과를 알 수 없는 주문 찾기
- WebSocket 실시간 체결가, 호가, 주문 체결 통보 (자동 재연결)
- hoga가 감싸지 않은 증권사 API 직접 호출 (`raw_query`, `raw_mutation`, 한국투자증권과 키움증권): 인증, 호출 제한, 재시도, 오류 분류는 hoga가 맡고 요청과 응답 형식은 증권사 문서를 따릅니다

## 사용법

```toml
[dependencies]
hoga = { version = "0.3", features = ["kis", "kiwoom", "toss"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

한국투자증권에서 발급받은 모의투자 앱 키를 환경 변수 `HOGA_KIS_PAPER_APP_KEY`, `HOGA_KIS_PAPER_APP_SECRET`에 넣습니다. hoga는 `.env` 파일을 읽지 않습니다.

```rust,no_run
use hoga::kis::Kis;
use hoga::{AccountId, Order, Price, Quantity, Symbol, Update};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga::Result<()> {
    // 모의투자가 기본입니다. 타입은 Kis<Paper>
    let kis = Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(".hoga")? // 토큰 보관 방식은 반드시 골라야 합니다. 메모리에만 두려면 token_in_memory()
        .build()
        .await?;

    // 현재가
    let samsung = Symbol::kr("005930")?;
    let quote = kis.quote(samsung).await?;
    println!("{samsung} 현재가 {}", quote.price);

    // 주문과 취소. 계좌번호는 8자리와 상품 코드 2자리입니다
    let account = kis.account(AccountId::new("12345678-01")?)?;
    let order = Order::buy(samsung, Quantity::from(1_u32)).limit(Price::from(70_000_u32))?;
    let placed = account.place(&order).await?;
    account.cancel(&placed).await?;

    // 실시간 체결가. 데이터가 빠졌을 수 있으면 그 사실이 스트림의 항목으로 옵니다
    let realtime = kis.realtime().allow_plaintext().connect().await?;
    let mut trades = realtime.trades(&[samsung]).await?;
    while let Some(update) = trades.next().await {
        match update? {
            Update::Data(trade) => println!("{} x {}", trade.price, trade.quantity),
            Update::Gap(gap) => println!("체결이 빠졌을 수 있음: {gap:?}"),
            _ => {}
        }
    }
    Ok(())
}
```

실전 서버와 실전 주문은 명시적으로 허용해야 합니다. 주문 권한은 타입의 일부라서, 권한이 없는 클라이언트로 주문하는 코드는 컴파일되지 않습니다.

```rust,no_run
# use hoga::kis::Kis;
# async fn example() -> hoga::Result<()> {
// HOGA_KIS_LIVE_APP_KEY, HOGA_KIS_LIVE_APP_SECRET을 읽습니다. 타입은 Kis<LiveTrading>
let kis = Kis::builder()
    .live()
    .allow_live_orders() // 이 줄이 없으면 Kis<LiveReadOnly>이고 주문 코드는 컴파일되지 않습니다
    .credentials_from_env()?
    .token_cache_dir(".hoga")?
    .build()
    .await?;
# Ok(())
# }
```

키움증권은 `hoga::kiwoom::Kiwoom::builder()`로 같은 방식으로 만들고, 앱 키가 계좌 하나에 묶여 있어 `kiwoom.place(&order)`처럼 계좌 핸들 없이 호출합니다.

토스증권에는 모의투자가 없습니다. 그래서 `.live()`를 먼저 호출해야 클라이언트를 만들 수 있고, `.allow_live_orders()`를 더하지 않으면 조회만 할 수 있습니다.

```rust,no_run
use hoga::Symbol;
use hoga::toss::Toss;

# async fn example() -> hoga::Result<()> {
// HOGA_TOSS_LIVE_CLIENT_ID, HOGA_TOSS_LIVE_CLIENT_SECRET을 읽습니다. 타입은 Toss<LiveReadOnly>
let toss = Toss::builder()
    .live()
    .credentials_from_env()?
    .token_cache_dir(".hoga")? // 같은 클라이언트 ID를 쓰는 프로그램은 이 디렉터리를 함께 써야 합니다
    .build()
    .await?;

// KRX와 NXT를 합친 시세의 현재가. 증권사가 주지 않는 값은 None입니다
let quote = toss.quote(Symbol::kr("005930")?).await?;
println!("현재가 {}, 전일 대비 {:?}", quote.price, quote.change);

// 클라이언트 하나로 여러 계좌를 다룹니다. 계좌마다 핸들을 만듭니다
for entry in toss.accounts().await? {
    let portfolio = toss.account(entry.seq).portfolio().await?;
    println!("{:?}: 보유 종목 {}개", entry.kind, portfolio.positions.len());
}
# Ok(())
# }
```

실행 예제는 증권사별로 [한국투자증권](crates/hoga-kis/examples), [키움증권](crates/hoga-kiwoom/examples), [토스증권](crates/hoga-toss/examples) 디렉터리에 있습니다.

## 안전장치

- **주문은 한 번만 보냅니다.** 주문, 정정, 취소 요청은 자동으로 다시 보내지 않습니다. 응답을 받지 못하면 "결과를 알 수 없음" 오류를 돌려주고, `find_orders`로 그 주문이 접수됐는지 확인할 수 있습니다.
- **호출 제한을 지킵니다.** 같은 앱 키를 쓰는 요청은 한 프로세스 안에서 하나의 제한기를 공유합니다.
- **토큰을 재사용합니다.** 접근 토큰을 보관하고 만료 전에 갱신합니다. Unix 계열에서는 토큰 파일을 소유자만 읽을 수 있습니다(Windows에서는 디렉터리의 권한을 따릅니다).
- **비밀값을 남기지 않습니다.** 앱 키, 앱 시크릿, 토큰, 계좌번호는 로그, 오류, `Debug` 출력에 나오지 않습니다.
- **금액은 십진수입니다.** 가격, 수량, 금액에 부동소수점을 쓰지 않습니다.

## 요구 사항

- 비동기 런타임은 tokio만 지원합니다.
- Rust 1.89 이상.

## 계획

| 증권사 | 범위 | 버전 |
|---|---|---|
| 한국투자증권 | REST, 실시간, 모의투자 | v0.1 |
| 키움증권 | REST, 실시간, 모의투자 | v0.2 |
| 토스증권 | REST, 실시간 | v0.3 |
| LS증권 | REST, 실시간 | v0.4 |

실제 서버에서 확인한 범위:

| 증권사 | 모의투자 서버 | 실전 서버 |
|---|---|---|
| 한국투자증권 | 조회, 주문, 실시간 | 조회, 주문, 실시간 |
| 키움증권 | 조회, 주문, 실시간 | 조회, 실시간 체결·호가. **주문과 주문 체결 통보는 확인하지 않았습니다**: hoga의 점검은 실전 주문을 보내지 않습니다 |
| 토스증권 | 없음 | 조회, 실시간 체결·호가. **주문과 주문 체결 통보는 아직 확인하지 않았습니다** |

한국투자증권과 키움증권의 구현에서 겹치는 부분은 공통 인터페이스(`hoga-core`의 트레이트와 응답 타입)로 뽑아냈습니다. 공통 트레이트로 쓴 코드는 계좌 없이 메모리에서 동작하는 가짜 증권사(`hoga-test`의 `FakeBroker`)로 테스트할 수 있습니다. 국내 주식이 안정된 다음 해외 주식과 파생상품을 다룹니다.

## 면책

- hoga를 사용해 생긴 투자 손실과 그 밖의 모든 손해는 사용자 본인의 책임입니다.
- 실전 환경에서 쓰기 전에 모의투자에서 충분히 검증하세요. 모의투자가 없는 토스증권은 `hoga-test`의 가짜 증권사로 먼저 검증하세요.
- 각 증권사의 Open API 이용 약관은 직접 확인하고 지켜야 합니다.
- 앱 키와 앱 시크릿을 저장소에 커밋하지 마세요.

## 라이선스

`MIT OR Apache-2.0`. 둘 중 하나를 고를 수 있습니다.
