//! 모의투자 서버에서 현재가를 조회한다.
//!
//! 실행하기 전에 `HOGA_KIS_PAPER_APP_KEY`와 `HOGA_KIS_PAPER_APP_SECRET`을 환경 변수로
//! 설정한다. 첫 번째 인자는 종목 코드(없으면 `005930`), 두 번째 인자는 토큰을 저장할
//! 디렉터리(없으면 `.hoga`)다.
//!
//! ```text
//! cargo run -p hoga-kis --example quote -- 005930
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
        match kis.quote_on(symbol, source).await {
            Ok(quote) => println!(
                "{symbol} {name}: 현재가 {} ({:+}, {}%), 거래량 {}",
                quote.price,
                quote.change.as_decimal(),
                quote.change_rate,
                quote.volume
            ),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                println!("{symbol} {name}: {error}");
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
