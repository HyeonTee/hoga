//! 모의투자에서 지정가 매수 주문을 내고, 가격을 정정하고, 취소한다.
//!
//! 실행하기 전에 `HOGA_KIS_PAPER_APP_KEY`, `HOGA_KIS_PAPER_APP_SECRET`,
//! `HOGA_KIS_PAPER_ACCOUNT`(숫자 10자)를 환경 변수로 설정한다. 인자는 종목 코드, 주문
//! 가격, 정정할 가격이다. 체결되지 않을 만큼 낮은 가격을 고른다. 체결되면 정정과 취소는
//! 거부된다. 네 번째 인자는 토큰을 저장할 디렉터리(없으면 `.hoga`)다.
//!
//! 이 예제의 클라이언트는 `Kis<Paper>`라서 실전 주문은 나가지 않는다.
//!
//! ```text
//! cargo run -p hoga-kis --example order -- 005930 50000 50100
//! ```

use hoga_kis::{AccountId, Error, ErrorKind, Kis, Order, OrderRef, Paper, Price, Quantity, Symbol};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kis::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut next = |name: &str| {
        args.next().ok_or_else(|| {
            Error::new(
                ErrorKind::Configuration,
                format!("인자가 모자랍니다: {name}"),
            )
        })
    };
    let symbol = Symbol::kr(&next("종목 코드")?)?;
    let price: Price = next("주문 가격")?.parse()?;
    let amended_price: Price = next("정정할 가격")?.parse()?;
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());
    let account: AccountId = std::env::var("HOGA_KIS_PAPER_ACCOUNT")
        .map_err(|_| {
            Error::new(
                ErrorKind::Configuration,
                "환경 변수 HOGA_KIS_PAPER_ACCOUNT가 없습니다",
            )
        })?
        .parse()?;

    let kis = Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    let order = Order::buy(symbol, Quantity::from(1_u32)).limit(price)?;
    let placed = match kis.place(&account, &order).await {
        Ok(placed) => placed,
        Err(error) if error.order_definitely_not_placed() => {
            println!("주문이 접수되지 않았습니다: {error}");
            return Err(error);
        }
        Err(error) => {
            // 접수됐을 수 있다. 다시 주문하지 말고, 같은 조건의 주문이 내역에 있는지 본다.
            println!("주문의 결과를 모릅니다: {error}");
            let since = error
                .order_sent_at()
                .unwrap_or_else(hoga_kis::jiff::Timestamp::now);
            let candidates = kis.find_orders(&account, &order, since).await?;
            println!("같은 조건으로 접수된 주문 {}건", candidates.len());
            for candidate in &candidates {
                println!("  주문번호 {}", candidate.order.number());
            }
            return Err(error);
        }
    };
    println!("접수: 주문번호 {}", placed.number());

    // 정정하면 주문번호가 바뀐다. 그 뒤로는 새 값을 쓴다.
    let live: OrderRef = match kis.amend(&placed, amended_price).await {
        Ok(amended) => {
            println!("정정: 주문번호 {}", amended.number());
            amended
        }
        Err(error) if error.order_definitely_not_placed() => {
            println!("정정이 접수되지 않았습니다: {error}");
            placed
        }
        Err(error) => return Err(error),
    };
    show(&kis, &account).await?;

    kis.cancel(&live).await?;
    println!("취소: 주문번호 {}", live.number());
    show(&kis, &account).await
}

/// 오늘 낸 주문 가운데 최근 다섯 줄을 출력한다.
async fn show(kis: &Kis<Paper>, account: &AccountId) -> hoga_kis::Result<()> {
    for record in kis.orders(account).await?.iter().take(5) {
        println!(
            "  {} {:?} {:?} {} {}주, 체결 {}주, 남음 {}주",
            record.order.number(),
            record.kind,
            record.side,
            record.name,
            record.quantity,
            record.filled_quantity,
            record.remaining_quantity
        );
    }
    Ok(())
}
