//! 모의투자 서버에서 봉을 조회한다.
//!
//! 실행하기 전에 `HOGA_KIS_PAPER_APP_KEY`와 `HOGA_KIS_PAPER_APP_SECRET`을 환경 변수로
//! 설정한다. 첫 번째 인자는 종목 코드(없으면 `005930`), 두 번째 인자는 토큰을 저장할
//! 디렉터리(없으면 `.hoga`)다.
//!
//! ```text
//! cargo run -p hoga-kis --example candles -- 005930
//! ```

use hoga_kis::jiff::{Timestamp, ToSpan, tz};
use hoga_kis::{CandlePeriod, Kis, Symbol};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let code = args.next().unwrap_or_else(|| "005930".to_owned());
    let cache_dir = args.next().unwrap_or_else(|| ".hoga".to_owned());
    let symbol = Symbol::kr(&code)?;

    let kis = Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(cache_dir)?
        .build()
        .await?;

    // 한국 시각의 오늘.
    let korea = tz::offset(9);
    let today = korea.to_datetime(Timestamp::now()).date();

    // 최근 반년의 일봉. 한 번에 100개씩 오므로 hoga가 이어서 받는다.
    let days = kis
        .candles(
            symbol,
            CandlePeriod::Day,
            today.checked_sub(6.months())?..=today,
        )
        .await?;
    println!("{symbol} 일봉 {}개", days.len());
    for candle in days.iter().rev().take(3) {
        println!(
            "  {} 시가 {} 고가 {} 저가 {} 종가 {} 거래량 {}",
            candle.date, candle.open, candle.high, candle.low, candle.close, candle.volume
        );
    }

    let periods = [
        ("주봉", CandlePeriod::Week, 1.year()),
        ("월봉", CandlePeriod::Month, 3.years()),
        ("년봉", CandlePeriod::Year, 10.years()),
    ];
    for (name, period, span) in periods {
        let candles = kis
            .candles(symbol, period, today.checked_sub(span)?..=today)
            .await?;
        match (candles.first(), candles.last()) {
            (Some(first), Some(last)) => println!(
                "{symbol} {name} {}개 ({} ~ {})",
                candles.len(),
                first.date,
                last.date
            ),
            _ => println!("{symbol} {name} 없음"),
        }
    }

    // 가장 최근 거래일의 1분봉.
    if let Some(last) = days.last() {
        let minutes = kis.minute_candles(symbol, last.date).await?;
        println!("{symbol} {} 1분봉 {}개", last.date, minutes.len());
        for candle in minutes.iter().rev().take(3) {
            println!(
                "  {} 시가 {} 종가 {} 거래량 {}",
                korea.to_datetime(candle.start).time(),
                candle.open,
                candle.close,
                candle.volume
            );
        }
    }
    Ok(())
}
