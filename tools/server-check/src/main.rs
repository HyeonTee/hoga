//! Checks that a broker's paper trading server still answers the way hoga reads it (ADR-0020).
//!
//! ```text
//! hoga-server-check kis    <token directory>
//! hoga-server-check kiwoom <token directory>
//! ```
//!
//! It sends queries only, through the common traits, and listens to realtime trades and
//! order books for a few seconds. It never places, amends or cancels an order. The keys come
//! from the environment variables the broker crates read; KIS also needs
//! `HOGA_KIS_PAPER_ACCOUNT` (10 digits, or 8 for a general account), and
//! `HOGA_KIS_PAPER_HTS_ID` for order updates.
//!
//! The report names each check and, for a failure, the kind of error and its message. It
//! never shows a balance, a position, an order or an account number, so it can be posted in
//! public. The exit code is 0 when every check passed, 1 when one failed, and 2 when the
//! program was not started correctly.

use std::fmt::Display;
use std::future::Future;
use std::process::ExitCode;
use std::time::Duration;

use hoga::jiff::{Span, Timestamp, tz};
use hoga::{
    Account, AccountId, CandlePeriod, Error, ErrorKind, MarketData, OrderType, RealtimeMarketData,
    RealtimeOrders, Result, Symbol, Update,
};

/// The symbol every check asks about: Samsung Electronics, which trades all day.
const CODE: &str = "005930";
/// How long one query may take before it counts as failed.
const QUERY_TIMEOUT: Duration = Duration::from_secs(60);
/// How long to wait for realtime trades and order books.
const LISTEN: Duration = Duration::from_secs(20);
/// Both brokers list more symbols than this; fewer means the list was not read properly.
const FEWEST_SYMBOLS: usize = 1_000;

/// How one check ended.
enum Outcome {
    Pass(String),
    Fail(String),
    Skipped(String),
}

/// The checks run so far, in order.
#[derive(Default)]
struct Report {
    lines: Vec<(&'static str, Outcome)>,
}

impl Report {
    fn pass(&mut self, name: &'static str, detail: impl Display) {
        self.lines.push((name, Outcome::Pass(detail.to_string())));
    }

    fn fail(&mut self, name: &'static str, detail: impl Display) {
        self.lines.push((name, Outcome::Fail(detail.to_string())));
    }

    fn skip(&mut self, name: &'static str, detail: impl Display) {
        self.lines
            .push((name, Outcome::Skipped(detail.to_string())));
    }

    /// Records a failed call with the kind of its error.
    fn error(&mut self, name: &'static str, error: &Error) {
        self.fail(name, format_args!("{:?}: {error}", error.kind()));
    }

    fn failed(&self) -> bool {
        self.lines
            .iter()
            .any(|(_, outcome)| matches!(outcome, Outcome::Fail(_)))
    }

    fn print(&self) {
        for (name, outcome) in &self.lines {
            match outcome {
                Outcome::Pass(detail) => println!("- ok: {name} ({detail})"),
                Outcome::Fail(detail) => println!("- **FAILED**: {name}: {detail}"),
                Outcome::Skipped(detail) => println!("- skipped: {name} ({detail})"),
            }
        }
    }
}

/// Waits for a query, turning a missing answer into an error.
async fn within<T>(call: impl Future<Output = Result<T>>) -> Result<T> {
    match tokio::time::timeout(QUERY_TIMEOUT, call).await {
        Ok(result) => result,
        Err(_) => Err(Error::new(
            ErrorKind::Transport,
            "no answer within 60 seconds",
        )),
    }
}

/// What the queries learned that the realtime checks need.
struct Seen {
    /// Whether today's minute candles had any row: the market has traded today.
    traded_today: bool,
    /// Whether the order book had a level on both sides.
    book_filled: Option<bool>,
}

/// Runs every query of the common interface once.
async fn queries(
    broker: &(impl MarketData + Account),
    symbol: Symbol,
    report: &mut Report,
) -> Seen {
    let today = tz::offset(9).to_datetime(Timestamp::now()).date();
    let mut seen = Seen {
        traded_today: false,
        book_filled: None,
    };

    match within(broker.quote(symbol)).await {
        Ok(quote) if quote.price.as_decimal().is_zero() => {
            report.fail("quote", "the price is zero")
        }
        Ok(_) => report.pass("quote", "a price above zero"),
        Err(error) => report.error("quote", &error),
    }
    match within(broker.order_book(symbol)).await {
        Ok(book) => seen.book_filled = Some(!book.asks.is_empty() && !book.bids.is_empty()),
        Err(error) => report.error("order book", &error),
    }
    let from = today.checked_sub(Span::new().days(30)).unwrap_or(today);
    match within(broker.candles(symbol, CandlePeriod::Day, from..=today)).await {
        Ok(candles) if candles.is_empty() => report.fail("daily candles", "none in 30 days"),
        Ok(candles) => report.pass(
            "daily candles",
            format_args!("{} in 30 days", candles.len()),
        ),
        Err(error) => report.error("daily candles", &error),
    }
    match within(broker.minute_candles(symbol, today)).await {
        Ok(candles) => {
            seen.traded_today = !candles.is_empty();
            report.pass("minute candles", format_args!("{} today", candles.len()));
        }
        Err(error) => report.error("minute candles", &error),
    }
    match within(broker.symbols()).await {
        Ok(symbols) if symbols.len() < FEWEST_SYMBOLS => {
            report.fail(
                "symbol list",
                format_args!("only {} symbols", symbols.len()),
            );
        }
        Ok(symbols) => report.pass("symbol list", format_args!("{} symbols", symbols.len())),
        Err(error) => report.error("symbol list", &error),
    }
    // What the account holds is private: only that the answer could be read is reported.
    match within(broker.portfolio()).await {
        Ok(_) => report.pass("portfolio", "read"),
        Err(error) => report.error("portfolio", &error),
    }
    match within(broker.buying_power(symbol, OrderType::Market)).await {
        Ok(_) => report.pass("buying power", "read"),
        Err(error) => report.error("buying power", &error),
    }
    match within(broker.orders()).await {
        Ok(_) => report.pass("today's orders", "read"),
        Err(error) => report.error("today's orders", &error),
    }
    seen
}

/// Subscribes to trades and order books and counts what arrives while listening.
async fn streams(
    realtime: &impl RealtimeMarketData,
    symbol: Symbol,
    seen: &Seen,
    report: &mut Report,
) {
    let subscribed = async {
        let trades = within(realtime.trades(&[symbol])).await?;
        let books = within(realtime.order_books(&[symbol])).await?;
        Ok::<_, Error>((trades, books))
    };
    let (mut trades, mut books) = match subscribed.await {
        Ok(both) => {
            report.pass("realtime subscriptions", "trades and order books accepted");
            both
        }
        Err(error) => {
            report.error("realtime subscriptions", &error);
            return;
        }
    };

    let (mut trade_count, mut book_count, mut gaps) = (0_u32, 0_u32, 0_u32);
    let mut problem = None;
    let end = tokio::time::sleep(LISTEN);
    tokio::pin!(end);
    while problem.is_none() && (trade_count == 0 || book_count == 0) {
        tokio::select! {
            () = &mut end => break,
            item = trades.next() => match item {
                Some(Ok(Update::Data(_))) => trade_count += 1,
                Some(Ok(_)) => gaps += 1,
                Some(Err(error)) => problem = Some(format!("trades: {:?}: {error}", error.kind())),
                None => problem = Some("the trade subscription ended".to_owned()),
            },
            item = books.next() => match item {
                Some(Ok(Update::Data(_))) => book_count += 1,
                Some(Ok(_)) => gaps += 1,
                Some(Err(error)) => problem = Some(format!("order books: {:?}: {error}", error.kind())),
                None => problem = Some("the order book subscription ended".to_owned()),
            },
        }
    }

    // The paper servers have no query for market days. Minute candles and trades are the
    // evidence that the market is open; on a holiday neither exists and nothing is expected.
    let open = seen.traded_today || trade_count > 0;
    let detail = format!("{trade_count} trades, {book_count} order books, {gaps} gaps");
    if let Some(problem) = problem {
        report.fail("realtime data", problem);
    } else if !open {
        report.skip("realtime data", "no trade today: the market looks closed");
    } else if trade_count == 0 || book_count == 0 {
        report.fail(
            "realtime data",
            format_args!("{detail} in {} seconds", LISTEN.as_secs()),
        );
    } else {
        report.pass("realtime data", detail);
    }
    match seen.book_filled {
        Some(true) => report.pass("order book", "levels on both sides"),
        Some(false) if open => {
            report.fail("order book", "a side has no level while the market is open")
        }
        Some(false) => report.skip(
            "order book",
            "read, with an empty side: the market looks closed",
        ),
        None => {}
    }
    if open && !seen.traded_today {
        report.fail("minute candles", "none today although trades arrive");
    }
}

/// Registers for order updates. None is expected to arrive: the check places no order.
async fn order_updates(orders: &impl RealtimeOrders, report: &mut Report) {
    match within(orders.order_updates()).await {
        Ok(_) => report.pass("order update subscription", "accepted"),
        Err(error) => report.error("order update subscription", &error),
    }
}

fn variable(name: &str) -> Result<String> {
    std::env::var(name).map_err(|_| {
        Error::new(
            ErrorKind::Configuration,
            format!("the environment variable {name} is not set"),
        )
    })
}

async fn kis(tokens: &str, symbol: Symbol, report: &mut Report) -> Result<()> {
    let kis = hoga::kis::Kis::builder()
        .credentials_from_env()?
        .token_cache_dir(tokens)?
        .build()
        .await?;
    // An 8-digit number is taken as a general account, whose product code is 01.
    let mut number = variable("HOGA_KIS_PAPER_ACCOUNT")?;
    if number.len() == 8 {
        number.push_str("-01");
    }
    let account = kis.account(AccountId::new(&number)?)?;
    report.pass("client", "built, with a token");
    let seen = queries(&account, symbol, report).await;
    match within(kis.realtime().allow_plaintext().connect()).await {
        Ok(realtime) => {
            report.pass("realtime connection", "connected");
            streams(&realtime, symbol, &seen, report).await;
            match variable("HOGA_KIS_PAPER_HTS_ID") {
                Ok(id) => match realtime.orders(&id) {
                    Ok(orders) => order_updates(&orders, report).await,
                    Err(error) => report.error("order update subscription", &error),
                },
                Err(_) => report.skip(
                    "order update subscription",
                    "HOGA_KIS_PAPER_HTS_ID is not set",
                ),
            }
        }
        Err(error) => report.error("realtime connection", &error),
    }
    Ok(())
}

async fn kiwoom(tokens: &str, symbol: Symbol, report: &mut Report) -> Result<()> {
    let kiwoom = hoga::kiwoom::Kiwoom::builder()
        .credentials_from_env()?
        .token_cache_dir(tokens)?
        .build()
        .await?;
    report.pass("client", "built, with a token");
    let seen = queries(&kiwoom, symbol, report).await;
    match within(kiwoom.realtime().connect()).await {
        Ok(realtime) => {
            report.pass("realtime connection", "connected");
            streams(&realtime, symbol, &seen, report).await;
            order_updates(&realtime, report).await;
        }
        Err(error) => report.error("realtime connection", &error),
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let (Some(broker), Some(tokens), None) = (args.next(), args.next(), args.next()) else {
        eprintln!("usage: hoga-server-check kis|kiwoom <token directory>");
        return ExitCode::from(2);
    };
    let symbol = match Symbol::kr(CODE) {
        Ok(symbol) => symbol,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    let mut report = Report::default();
    let built = match broker.as_str() {
        "kis" => kis(&tokens, symbol, &mut report).await,
        "kiwoom" => kiwoom(&tokens, symbol, &mut report).await,
        _ => {
            eprintln!("unknown broker {broker}: use kis or kiwoom");
            return ExitCode::from(2);
        }
    };
    // The client could not be built: a missing key, a refused token, an unreachable server.
    if let Err(error) = built {
        report.error("client", &error);
    }
    report.print();
    if report.failed() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
