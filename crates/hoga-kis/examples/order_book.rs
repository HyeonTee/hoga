//! 모의투자 서버에서 호가창을 조회한다.
//!
//! 실행하기 전에 `HOGA_KIS_PAPER_APP_KEY`와 `HOGA_KIS_PAPER_APP_SECRET`을 환경 변수로
//! 설정한다. 첫 번째 인자는 종목 코드(없으면 `005930`), 두 번째 인자는 토큰을 저장할
//! 디렉터리(없으면 `.hoga`)다.
//!
//! ```text
//! cargo run -p hoga-kis --example order_book -- 005930
//! ```

use hoga_kis::{ErrorKind, Kis, QuoteSource, Symbol, Venue};

#[tokio::main(flavor = "current_thread")]
async fn main() -> hoga_kis::Result<()> {
    let mut args = std::env::args().skip(1);
    let code = args.next().unwrap_or_else(|| "005930".to_owned());
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());
    let symbol = Symbol::kr(&code)?;

    let kis = Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    let sources = [
        ("한국거래소", QuoteSource::Venue(Venue::Krx)),
        ("넥스트레이드", QuoteSource::Venue(Venue::Nxt)),
        ("통합", QuoteSource::Consolidated),
    ];
    for (name, source) in sources {
        let book = match kis.order_book_on(symbol, source).await {
            Ok(book) => book,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                println!("{symbol} {name}: {error}");
                continue;
            }
            Err(error) => return Err(error),
        };
        println!(
            "{symbol} {name}: 매도 총잔량 {} / 매수 총잔량 {}",
            book.total_ask_quantity, book.total_bid_quantity
        );
        // 매도는 높은 가격부터, 그 아래에 매수를 높은 가격부터 적는다.
        for level in book.asks.iter().take(3).rev() {
            println!(
                "  매도 {:>9} {:>9}",
                level.price.to_string(),
                level.quantity.to_string()
            );
        }
        for level in book.bids.iter().take(3) {
            println!(
                "  매수 {:>9} {:>9}",
                level.price.to_string(),
                level.quantity.to_string()
            );
        }
    }
    Ok(())
}
