//! 모의투자 계좌의 잔고와 보유 종목을 조회한다.
//!
//! 실행하기 전에 `HOGA_KIS_PAPER_APP_KEY`, `HOGA_KIS_PAPER_APP_SECRET`,
//! `HOGA_KIS_PAPER_ACCOUNT`를 환경 변수로 설정한다. 계좌번호는 종합계좌번호 8자와 상품
//! 코드 2자를 합친 10자다(예: `12345678-01`). 계좌번호를 환경 변수에서 읽는 것은 이
//! 예제이며, hoga는 계좌번호를 어디서도 읽지 않는다. 첫 번째 인자는 토큰을 저장할
//! 디렉터리(없으면 `.hoga`)다.
//!
//! ```text
//! cargo run -p hoga-kis --example portfolio
//! ```

use hoga_kis::{AccountId, Error, ErrorKind, Kis};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kis::Result<()> {
    let cache_dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| ".hoga".to_owned());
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

    // 계좌번호는 뒤 네 자리만 출력된다.
    let portfolio = kis.portfolio(&account).await?;
    let balance = &portfolio.balance;
    println!("계좌 {account}");
    println!("  예수금 {}", balance.deposit);
    println!(
        "  총평가금액 {} (순자산 {})",
        balance.total_valuation, balance.net_assets
    );
    println!(
        "  보유 종목 {}개: 매입 {}, 평가 {}, 손익 {}",
        portfolio.positions.len(),
        balance.purchase_amount,
        balance.valuation,
        balance.profit_loss
    );
    for position in &portfolio.positions {
        println!(
            "  {} {}: {}주 (주문 가능 {}주), 평균 {} → 현재 {}, 손익 {} ({}%)",
            position.symbol,
            position.name,
            position.quantity,
            position.orderable_quantity,
            position.average_price,
            position.price,
            position.profit_loss,
            position.profit_loss_rate
        );
    }
    Ok(())
}
