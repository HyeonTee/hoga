//! Tests for the fake broker. `test_fake_N` in a test name refers to `TEST-FAKE-N` in the
//! `test-fake` spec.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use hoga::jiff::Timestamp;
use hoga::jiff::civil::date;
use hoga::{
    Account, Amount, Broker, Candle, CandlePeriod, DynBroker, Error, ErrorKind, Level,
    ListedSymbol, Listing, MarketData, MinuteCandle, Order, OrderBook, OrderEvent, OrderKind,
    OrderRef, OrderType, OrderUpdate, Percent, Price, PriceChange, Quantity, QuoteSource,
    RealtimeMarketData, RealtimeOrders, Routing, SecurityKind, Side, Subscription, Symbol, Trading,
    Update, Venue,
};
use hoga_test::{Call, FakeBroker};

fn samsung() -> Symbol {
    Symbol::kr("005930").unwrap()
}

fn hynix() -> Symbol {
    Symbol::kr("000660").unwrap()
}

fn won(value: u32) -> Price {
    Price::from(value)
}

fn shares(value: u32) -> Quantity {
    Quantity::from(value)
}

fn cash(value: i64) -> Amount {
    Amount::from(value)
}

fn at(second: i64) -> Timestamp {
    Timestamp::from_second(1_800_000_000 + second).unwrap()
}

/// A broker with 1,000,000 won and Samsung at 70,000 won.
fn funded() -> FakeBroker {
    let broker = FakeBroker::new();
    broker.set_cash(cash(1_000_000));
    broker.set_price(samsung(), won(70_000));
    broker
}

fn buy(quantity: u32, price: u32) -> Order {
    Order::buy(samsung(), shares(quantity))
        .limit(won(price))
        .unwrap()
}

fn sell(quantity: u32, price: u32) -> Order {
    Order::sell(samsung(), shares(quantity))
        .limit(won(price))
        .unwrap()
}

/// The values a subscription holds now, without waiting for more.
fn drain<T>(subscription: &mut Subscription<T>) -> Vec<T> {
    let mut values = Vec::new();
    while let Some(Some(item)) = now(subscription.next()) {
        match item.unwrap() {
            Update::Data(value) => values.push(value),
            other => panic!("unexpected gap {:?}", std::mem::discriminant(&other)),
        }
    }
    values
}

/// The output of a future that is ready, or `None` if it would wait.
fn now<F: Future>(future: F) -> Option<F::Output> {
    use std::task::{Context, Poll, Waker};
    match std::pin::pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(output) => Some(output),
        Poll::Pending => None,
    }
}

#[tokio::test]
async fn test_fake_1_it_implements_every_common_trait() {
    async fn through_the_traits(broker: &impl Broker) -> hoga::Result<OrderRef> {
        let quote = broker.quote(samsung()).await?;
        broker
            .place(&Order::buy(samsung(), shares(1)).limit(quote.price)?)
            .await
    }
    fn realtime<T: RealtimeMarketData + RealtimeOrders>(_: &T) {}

    let broker = funded();
    realtime(&broker);
    through_the_traits(&broker).await.unwrap();

    let chosen: Box<dyn DynBroker> = Box::new(broker.clone());
    through_the_traits(&chosen).await.unwrap();
    assert_eq!(broker.orders().await.unwrap().len(), 2);
}

#[tokio::test]
async fn test_fake_2_clones_are_one_account_and_debug_shows_nothing_of_it() {
    fn shareable<T: Send + Sync + Clone + Default + 'static>() {}
    shareable::<FakeBroker>();

    let broker = funded();
    let other = broker.clone();
    other.place(&buy(1, 70_000)).await.unwrap();

    assert_eq!(broker.portfolio().await.unwrap().positions.len(), 1);
    assert_eq!(format!("{broker:?}"), "FakeBroker { .. }");
}

#[tokio::test]
async fn test_fake_3_a_quote_is_built_from_the_prices_given() {
    let broker = FakeBroker::new();
    assert_eq!(
        broker.quote(samsung()).await.unwrap_err().kind(),
        ErrorKind::NotFound
    );

    broker.set_price(samsung(), won(70_000));
    broker.set_price(samsung(), won(73_500));
    broker.set_price(samsung(), won(69_000));
    broker.set_price(samsung(), won(71_400));

    let quote = broker.quote(samsung()).await.unwrap();
    assert_eq!(quote.symbol, samsung());
    assert_eq!(quote.source, QuoteSource::Venue(Venue::Krx));
    assert_eq!(quote.price, won(71_400));
    assert_eq!(quote.open, Some(won(70_000)));
    assert_eq!(quote.high, Some(won(73_500)));
    assert_eq!(quote.low, Some(won(69_000)));
    assert_eq!(quote.base_price, Some(won(70_000)));
    assert_eq!(quote.change, Some(PriceChange::from(1_400_u32)));
    assert_eq!(quote.change_rate, Some("2.00".parse::<Percent>().unwrap()));
    assert_eq!(quote.volume, Some(Quantity::ZERO));
    assert_eq!(quote.turnover, Some(Amount::ZERO));

    let elsewhere = broker
        .quote_on(samsung(), QuoteSource::Consolidated)
        .await
        .unwrap();
    assert_eq!(elsewhere.source, QuoteSource::Consolidated);
    assert_eq!(elsewhere.price, quote.price);
}

#[tokio::test]
async fn test_fake_4_the_base_price_sets_the_change_and_the_limits() {
    let broker = FakeBroker::new();
    broker.set_base_price(samsung(), won(70_050));
    let untouched = broker.quote(samsung()).await.unwrap();
    assert_eq!(untouched.price, won(70_050));

    broker.trade(samsung(), won(69_000), shares(10));
    broker.trade(samsung(), won(69_500), shares(5));

    let quote = broker.quote(samsung()).await.unwrap();
    assert_eq!(quote.base_price, Some(won(70_050)));
    assert_eq!(quote.change, Some(PriceChange::from(-550_i32)));
    assert_eq!(quote.change_rate, Some("-0.79".parse::<Percent>().unwrap()));
    assert_eq!(quote.upper_limit, Some(won(91_065)));
    assert_eq!(quote.lower_limit, Some(won(49_035)));
    assert_eq!(quote.volume, Some(shares(15)));
    assert_eq!(quote.turnover, Some(cash(690_000 + 347_500)));
}

#[tokio::test]
async fn test_fake_5_an_order_book_is_the_one_given_under_the_source_asked_for() {
    let broker = FakeBroker::new();
    assert_eq!(
        broker.order_book(samsung()).await.unwrap_err().kind(),
        ErrorKind::NotFound
    );

    let book = OrderBook::new(
        samsung(),
        QuoteSource::Venue(Venue::Krx),
        vec![Level::new(won(70_100), shares(30))],
        vec![Level::new(won(70_000), shares(20))],
    )
    .with_totals(shares(30), shares(20));
    broker.set_order_book(book.clone());

    assert_eq!(broker.order_book(samsung()).await.unwrap(), book);
    let nxt = broker.order_book_on(samsung(), Venue::Nxt).await.unwrap();
    assert_eq!(nxt.source, QuoteSource::Venue(Venue::Nxt));
    assert_eq!(nxt.asks, book.asks);
}

#[tokio::test]
async fn test_fake_6_candles_are_those_given_that_fall_in_what_was_asked() {
    let broker = FakeBroker::new();
    let day = |day: i8| {
        Candle::new(
            date(2026, 12, day),
            won(1),
            won(1),
            won(1),
            won(1),
            shares(1),
        )
        .with_turnover(cash(1))
    };
    broker.set_candles(
        samsung(),
        CandlePeriod::Day,
        vec![day(24), day(23), day(22)],
    );

    let range = date(2026, 12, 23)..=date(2026, 12, 24);
    let found = broker
        .candles(samsung(), CandlePeriod::Day, range.clone())
        .await
        .unwrap();
    assert_eq!(found, [day(24), day(23)]);
    let weekly = broker.candles(samsung(), CandlePeriod::Week, range.clone());
    assert!(weekly.await.unwrap().is_empty());
    let other = broker.candles(hynix(), CandlePeriod::Day, range);
    assert!(other.await.unwrap().is_empty());

    // 2026-12-23 15:10 UTC is 00:10 on the 24th in Korea.
    let minute = |text: &str| {
        MinuteCandle::new(
            text.parse().unwrap(),
            won(1),
            won(1),
            won(1),
            won(1),
            shares(1),
        )
    };
    let late = minute("2026-12-23T14:59:00Z");
    let next_day = minute("2026-12-23T15:10:00Z");
    broker.set_minute_candles(samsung(), vec![late.clone(), next_day.clone()]);

    let on_23rd = broker.minute_candles(samsung(), date(2026, 12, 23));
    assert_eq!(on_23rd.await.unwrap(), [late]);
    let on_24th = broker.minute_candles(samsung(), date(2026, 12, 24));
    assert_eq!(on_24th.await.unwrap(), [next_day]);
}

#[tokio::test]
async fn test_fake_7_the_symbol_list_is_the_one_given_and_names_the_rows() {
    let broker = funded();
    assert!(broker.symbols().await.unwrap().is_empty());
    broker.place(&buy(1, 70_000)).await.unwrap();
    assert_eq!(
        broker.orders().await.unwrap()[0].name.as_deref(),
        Some("005930")
    );

    let listed = ListedSymbol::new(
        samsung(),
        "삼성전자".to_owned(),
        Listing::Kospi,
        SecurityKind::Stock,
        true,
    );
    broker.set_symbols(vec![listed.clone()]);

    assert_eq!(broker.symbols().await.unwrap(), [listed]);
    assert_eq!(
        broker.portfolio().await.unwrap().positions[0].name,
        "삼성전자"
    );
}

#[tokio::test]
async fn test_fake_8_the_portfolio_follows_the_holdings_and_the_prices() {
    let broker = FakeBroker::new();
    broker.set_cash(cash(500_000));
    broker.set_position(samsung(), shares(10), won(60_000));
    broker.set_position(hynix(), shares(2), won(100_000));
    broker.set_price(samsung(), won(66_000));

    let portfolio = broker.portfolio().await.unwrap();
    let [first, second] = portfolio.positions.as_slice() else {
        panic!("expected two positions");
    };
    assert_eq!(first.symbol, samsung());
    assert_eq!(first.quantity, shares(10));
    assert_eq!(first.orderable_quantity, Some(shares(10)));
    assert_eq!(first.average_price, won(60_000));
    assert_eq!(first.purchase_amount, cash(600_000));
    assert_eq!(first.price, won(66_000));
    assert_eq!(first.valuation, cash(660_000));
    assert_eq!(first.profit_loss, cash(60_000));
    assert_eq!(first.profit_loss_rate, "10.00".parse::<Percent>().unwrap());
    // A holding without a price is valued at what it cost.
    assert_eq!(second.price, won(100_000));
    assert_eq!(second.profit_loss, Amount::ZERO);

    let balance = portfolio.balance;
    assert_eq!(balance.deposit, Some(cash(500_000)));
    assert_eq!(balance.purchase_amount, cash(800_000));
    assert_eq!(balance.valuation, cash(860_000));
    assert_eq!(balance.profit_loss, cash(60_000));
    assert_eq!(balance.total_assets, Some(cash(1_360_000)));
    assert_eq!(balance.settled_deposit, Some(cash(500_000)));
    assert_eq!(balance.net_assets, Some(cash(1_360_000)));

    broker.set_position(hynix(), Quantity::ZERO, won(100_000));
    assert_eq!(broker.portfolio().await.unwrap().positions.len(), 1);
}

#[tokio::test]
async fn test_fake_9_buying_power_is_the_unclaimed_cash_at_the_price_asked() {
    let broker = funded();
    broker.set_automatic_fills(false);
    broker.place(&buy(4, 50_000)).await.unwrap();

    let limit = broker
        .buying_power(samsung(), OrderType::Limit(won(30_000)))
        .await
        .unwrap();
    assert_eq!(limit.symbol, samsung());
    assert_eq!(limit.cash, Some(cash(800_000)));
    assert_eq!(limit.amount, cash(800_000));
    assert_eq!(limit.unit_price, Some(won(30_000)));
    assert_eq!(limit.quantity, Some(shares(26)));
    assert_eq!(limit.margin_amount, Some(limit.amount));
    assert_eq!(limit.margin_quantity, limit.quantity);

    // A market order is counted at the upper price limit: 91,000 won.
    let market = broker
        .buying_power(samsung(), OrderType::Market)
        .await
        .unwrap();
    assert_eq!(market.unit_price, Some(won(91_000)));
    assert_eq!(market.quantity, Some(shares(8)));

    let unknown = broker.buying_power(hynix(), OrderType::Market).await;
    assert_eq!(unknown.unwrap_err().kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn test_fake_10_an_accepted_order_gets_the_next_number_and_a_row() {
    let broker = funded();
    broker.set_automatic_fills(false);
    broker.set_time(at(0));

    let first = broker.place(&buy(2, 69_000)).await.unwrap();
    let order = Order::sell(samsung(), shares(1))
        .market()
        .unwrap()
        .on(Venue::Nxt);
    broker.set_position(samsung(), shares(1), won(1));
    let second = broker.place(&order).await.unwrap();

    assert_eq!(first.number(), "0000000001");
    assert_eq!(second.number(), "0000000002");
    assert_eq!(first.symbol(), samsung());
    assert_eq!(first.routing(), Routing::Venue(Venue::Krx));
    assert_eq!(second.routing(), Routing::Venue(Venue::Nxt));
    assert_eq!(first.branch(), None);

    let orders = broker.orders().await.unwrap();
    let row = &orders[1];
    assert_eq!(row.order, first);
    assert_eq!(row.kind, OrderKind::New);
    assert_eq!(row.original, None);
    assert_eq!(row.ordered_at, at(0));
    assert_eq!(row.side, Side::Buy);
    assert_eq!(row.quantity, shares(2));
    assert_eq!(row.price, Some(won(69_000)));
    assert_eq!(row.filled_quantity, Quantity::ZERO);
    assert_eq!(row.average_fill_price, None);
    assert_eq!(row.remaining_quantity, shares(2));
    assert_eq!(row.filled_amount, Some(Amount::ZERO));
    assert_eq!(row.canceled_quantity, Some(Quantity::ZERO));
    assert_eq!(row.rejected_quantity, Some(Quantity::ZERO));
    assert_eq!(orders[0].price, None);
}

#[tokio::test]
async fn test_fake_11_an_order_the_account_cannot_cover_is_refused() {
    let broker = funded();
    broker.set_automatic_fills(false);
    broker.set_position(samsung(), shares(5), won(60_000));

    let refused = |error: Error| {
        assert_eq!(error.kind(), ErrorKind::OrderRejected);
        assert!(error.order_definitely_not_placed());
    };

    let no_price = Order::buy(hynix(), shares(1)).market().unwrap();
    refused(broker.place(&no_price).await.unwrap_err());
    refused(broker.place(&buy(15, 70_000)).await.unwrap_err());
    // A market buy is counted at the last price.
    let market = Order::buy(samsung(), shares(15)).market().unwrap();
    refused(broker.place(&market).await.unwrap_err());
    refused(broker.place(&sell(6, 70_000)).await.unwrap_err());
    assert!(broker.orders().await.unwrap().is_empty());

    // Open orders claim cash and holdings.
    broker.place(&buy(10, 70_000)).await.unwrap();
    refused(broker.place(&buy(5, 70_000)).await.unwrap_err());
    broker.place(&buy(4, 70_000)).await.unwrap();
    broker.place(&sell(3, 80_000)).await.unwrap();
    refused(broker.place(&sell(3, 80_000)).await.unwrap_err());
    broker.place(&sell(2, 80_000)).await.unwrap();

    assert_eq!(broker.orders().await.unwrap().len(), 4);
    let position = &broker.portfolio().await.unwrap().positions[0];
    assert_eq!(position.orderable_quantity, Some(Quantity::ZERO));
}

#[tokio::test]
async fn test_fake_12_an_order_the_price_already_allows_fills_at_the_last_price() {
    let broker = funded();
    broker.set_position(samsung(), shares(3), won(60_000));

    let market = Order::buy(samsung(), shares(1)).market().unwrap();
    broker.place(&market).await.unwrap();
    broker.place(&buy(1, 72_000)).await.unwrap();
    broker.place(&sell(1, 65_000)).await.unwrap();
    broker.place(&buy(1, 69_900)).await.unwrap();
    broker.place(&sell(1, 70_100)).await.unwrap();

    let orders = broker.orders().await.unwrap();
    let filled_at: Vec<_> = orders
        .iter()
        .rev()
        .map(|row| row.average_fill_price)
        .collect();
    assert_eq!(
        filled_at,
        [
            Some(won(70_000)),
            Some(won(70_000)),
            Some(won(70_000)),
            None,
            None
        ]
    );
    assert_eq!(orders[4].remaining_quantity, Quantity::ZERO);
    assert_eq!(orders[1].remaining_quantity, shares(1));
}

#[tokio::test]
async fn test_fake_13_a_waiting_order_fills_at_its_limit_when_the_price_reaches_it() {
    let broker = funded();
    broker.set_position(samsung(), shares(3), won(60_000));
    let bid = broker.place(&buy(2, 69_000)).await.unwrap();
    let ask = broker.place(&sell(3, 71_000)).await.unwrap();

    broker.set_price(samsung(), won(69_500));
    assert!(
        broker
            .orders()
            .await
            .unwrap()
            .iter()
            .all(|row| row.filled_quantity == Quantity::ZERO)
    );

    broker.set_price(samsung(), won(68_000));
    broker.trade(samsung(), won(72_000), shares(1));

    let orders = broker.orders().await.unwrap();
    let row = |order: &OrderRef| orders.iter().find(|row| &row.order == order).unwrap();
    assert_eq!(row(&bid).filled_quantity, shares(2));
    assert_eq!(row(&bid).average_fill_price, Some(won(69_000)));
    assert_eq!(row(&bid).remaining_quantity, Quantity::ZERO);
    assert_eq!(row(&ask).filled_quantity, shares(3));
    assert_eq!(row(&ask).average_fill_price, Some(won(71_000)));
}

#[tokio::test]
async fn test_fake_14_a_fill_moves_cash_and_holdings_at_once() {
    let broker = funded();
    broker.place(&buy(2, 70_000)).await.unwrap();
    broker.set_price(samsung(), won(80_000));
    broker.place(&buy(2, 80_000)).await.unwrap();

    let portfolio = broker.portfolio().await.unwrap();
    assert_eq!(portfolio.balance.deposit, Some(cash(700_000)));
    assert_eq!(portfolio.positions[0].quantity, shares(4));
    assert_eq!(portfolio.positions[0].average_price, won(75_000));
    assert_eq!(portfolio.positions[0].purchase_amount, cash(300_000));

    // Selling leaves the average price of what is kept as it was.
    broker.place(&sell(1, 80_000)).await.unwrap();
    let portfolio = broker.portfolio().await.unwrap();
    assert_eq!(portfolio.balance.deposit, Some(cash(780_000)));
    assert_eq!(portfolio.positions[0].quantity, shares(3));
    assert_eq!(portfolio.positions[0].average_price, won(75_000));

    broker.place(&sell(3, 80_000)).await.unwrap();
    let portfolio = broker.portfolio().await.unwrap();
    assert_eq!(portfolio.balance.deposit, Some(cash(1_020_000)));
    assert!(portfolio.positions.is_empty());
}

#[tokio::test]
async fn test_fake_15_with_automatic_fills_off_only_fill_fills() {
    let broker = funded();
    broker.set_automatic_fills(false);
    let placed = broker.place(&buy(10, 70_000)).await.unwrap();
    broker.set_price(samsung(), won(60_000));
    assert_eq!(
        broker.orders().await.unwrap()[0].filled_quantity,
        Quantity::ZERO
    );

    broker.fill(&placed, shares(4), won(70_000)).unwrap();
    broker.fill(&placed, shares(2), won(67_000)).unwrap();

    let row = &broker.orders().await.unwrap()[0];
    assert_eq!(row.filled_quantity, shares(6));
    assert_eq!(row.remaining_quantity, shares(4));
    assert_eq!(row.filled_amount, Some(cash(414_000)));
    assert_eq!(row.average_fill_price, Some(won(69_000)));
    assert_eq!(
        broker.portfolio().await.unwrap().balance.deposit,
        Some(cash(586_000))
    );

    let too_many = broker.fill(&placed, shares(5), won(70_000)).unwrap_err();
    assert_eq!(too_many.kind(), ErrorKind::InvalidRequest);
    let nothing = broker
        .fill(&placed, Quantity::ZERO, won(70_000))
        .unwrap_err();
    assert_eq!(nothing.kind(), ErrorKind::InvalidRequest);
    let stranger = OrderRef::new(samsung(), "0000000099", Routing::default()).unwrap();
    let unknown = broker.fill(&stranger, shares(1), won(70_000)).unwrap_err();
    assert_eq!(unknown.kind(), ErrorKind::NotFound);

    broker.fill(&placed, shares(4), won(70_000)).unwrap();
    let done = broker.fill(&placed, shares(1), won(70_000)).unwrap_err();
    assert_eq!(done.kind(), ErrorKind::NotFound);

    // Turning it back on fills what waits the next time the price moves.
    let waiting = broker.place(&buy(1, 60_000)).await.unwrap();
    broker.set_automatic_fills(true);
    assert_eq!(
        broker.orders().await.unwrap()[0].filled_quantity,
        Quantity::ZERO
    );
    broker.set_price(samsung(), won(60_000));
    let orders = broker.orders().await.unwrap();
    assert_eq!(orders[0].order, waiting);
    assert_eq!(orders[0].filled_quantity, shares(1));
}

#[tokio::test]
async fn test_fake_16_an_amend_is_a_new_order_for_what_remained() {
    let broker = funded();
    broker.set_automatic_fills(false);
    broker.set_time(at(0));
    let placed = broker.place(&buy(10, 60_000)).await.unwrap();
    broker.fill(&placed, shares(4), won(60_000)).unwrap();
    broker.set_time(at(5));

    let amended = broker.amend(&placed, won(65_000)).await.unwrap();

    assert_eq!(amended.number(), "0000000002");
    assert_eq!(amended.symbol(), samsung());
    assert_eq!(amended.routing(), placed.routing());
    let orders = broker.orders().await.unwrap();
    let [new, old] = orders.as_slice() else {
        panic!("expected two rows");
    };
    assert_eq!(new.order, amended);
    assert_eq!(new.kind, OrderKind::Amend);
    assert_eq!(new.original.as_deref(), Some("0000000001"));
    assert_eq!(new.ordered_at, at(5));
    assert_eq!(new.side, Side::Buy);
    assert_eq!(new.quantity, shares(6));
    assert_eq!(new.price, Some(won(65_000)));
    assert_eq!(new.remaining_quantity, shares(6));
    assert_eq!(old.filled_quantity, shares(4));
    assert_eq!(old.remaining_quantity, Quantity::ZERO);

    // The amended order is the one that fills, and with automatic fills it fills as a new
    // order would.
    broker.set_automatic_fills(true);
    let again = broker.amend(&amended, won(70_000)).await.unwrap();
    let orders = broker.orders().await.unwrap();
    assert_eq!(orders[0].order, again);
    assert_eq!(orders[0].filled_quantity, shares(6));
    assert_eq!(orders[0].average_fill_price, Some(won(70_000)));

    // The claim on cash moves to the new price: 10 at 110,000 is more than the cash, 10 at
    // 100,000 is all of it.
    let broker = funded();
    broker.set_automatic_fills(false);
    let placed = broker.place(&buy(10, 60_000)).await.unwrap();
    let too_dear = broker.amend(&placed, won(110_000)).await.unwrap_err();
    assert_eq!(too_dear.kind(), ErrorKind::OrderRejected);
    assert!(too_dear.order_definitely_not_placed());
    broker.amend(&placed, won(100_000)).await.unwrap();

    let free = broker.amend(&placed, Price::ZERO).await.unwrap_err();
    assert_eq!(free.kind(), ErrorKind::InvalidRequest);
    assert!(free.order_definitely_not_placed());
}

#[tokio::test]
async fn test_fake_17_a_cancel_takes_what_remained_and_adds_a_row() {
    let broker = funded();
    broker.set_automatic_fills(false);
    let placed = broker.place(&buy(10, 60_000)).await.unwrap();
    broker.fill(&placed, shares(4), won(60_000)).unwrap();

    broker.cancel(&placed).await.unwrap();

    let orders = broker.orders().await.unwrap();
    let [cancel, old] = orders.as_slice() else {
        panic!("expected two rows");
    };
    assert_eq!(cancel.order.number(), "0000000002");
    assert_eq!(cancel.kind, OrderKind::Cancel);
    assert_eq!(cancel.original.as_deref(), Some("0000000001"));
    assert_eq!(cancel.side, Side::Buy);
    assert_eq!(cancel.quantity, shares(6));
    assert_eq!(cancel.price, None);
    assert_eq!(cancel.remaining_quantity, Quantity::ZERO);
    assert_eq!(cancel.canceled_quantity, Some(shares(6)));
    assert_eq!(old.filled_quantity, shares(4));
    assert_eq!(old.remaining_quantity, Quantity::ZERO);
    assert_eq!(old.canceled_quantity, Some(shares(6)));

    // The cash the order claimed is free again: 760,000 won buys 10 at 76,000.
    broker.place(&buy(10, 76_000)).await.unwrap();
}

#[tokio::test]
async fn test_fake_18_an_order_with_nothing_remaining_cannot_be_amended_or_cancelled() {
    let broker = funded();
    let filled = broker.place(&buy(1, 70_000)).await.unwrap();
    broker.set_automatic_fills(false);
    let open = broker.place(&buy(1, 60_000)).await.unwrap();
    broker.cancel(&open).await.unwrap();
    let rows = broker.orders().await.unwrap();
    let cancel_row = rows[0].order.clone();
    let stranger = OrderRef::new(samsung(), "0000000099", Routing::default()).unwrap();
    let other_symbol = OrderRef::new(hynix(), filled.number(), Routing::default()).unwrap();

    for gone in [&filled, &open, &cancel_row, &stranger, &other_symbol] {
        let amend = broker.amend(gone, won(61_000)).await.unwrap_err();
        assert_eq!(amend.kind(), ErrorKind::OrderRejected);
        assert!(amend.order_definitely_not_placed());
        let cancel = broker.cancel(gone).await.unwrap_err();
        assert_eq!(cancel.kind(), ErrorKind::OrderRejected);
        assert!(cancel.order_definitely_not_placed());
    }
    assert_eq!(broker.orders().await.unwrap().len(), rows.len());
}

#[tokio::test]
async fn test_fake_19_find_orders_returns_the_new_orders_that_match() {
    let broker = funded();
    broker.set_automatic_fills(false);
    broker.set_position(samsung(), shares(5), won(1));
    broker.set_time(at(0));
    let early = broker.place(&buy(2, 60_000)).await.unwrap();
    broker.set_time(at(100));
    let first = broker.place(&buy(2, 60_000)).await.unwrap();
    broker.place(&buy(3, 60_000)).await.unwrap();
    broker.place(&buy(2, 61_000)).await.unwrap();
    broker.place(&sell(2, 60_000)).await.unwrap();
    let market = Order::buy(samsung(), shares(2)).market().unwrap();
    broker.place(&market).await.unwrap();
    // On another venue: the routing is not compared.
    let nxt = Order::buy(samsung(), shares(2))
        .limit(won(60_000))
        .unwrap()
        .on(Venue::Nxt);
    let second = broker.place(&nxt).await.unwrap();
    // An amend to the same price is not a new order.
    let other = broker.place(&buy(2, 59_000)).await.unwrap();
    broker.amend(&other, won(60_000)).await.unwrap();

    let numbers = |rows: Vec<hoga::OrderRecord>| -> Vec<String> {
        rows.iter()
            .map(|row| row.order.number().to_owned())
            .collect()
    };
    // Sixty seconds of margin before `since`: the order at second 100 is found from 160.
    let found = broker.find_orders(&buy(2, 60_000), at(160)).await.unwrap();
    assert_eq!(numbers(found), [second.number(), first.number()]);
    let later = broker.find_orders(&buy(2, 60_000), at(161)).await.unwrap();
    assert!(later.is_empty());
    let all = broker.find_orders(&buy(2, 60_000), at(60)).await.unwrap();
    assert_eq!(
        numbers(all),
        [second.number(), first.number(), early.number()]
    );
    assert_eq!(broker.find_orders(&market, at(100)).await.unwrap().len(), 1);
}

#[tokio::test]
async fn test_fake_20_each_step_of_an_order_reaches_every_subscriber_in_order() {
    let broker = funded();
    broker.set_automatic_fills(false);
    broker.set_time(at(7));
    let mut updates = broker.order_updates().await.unwrap();
    let mut second = broker.order_updates().await.unwrap();

    let placed = broker.place(&buy(10, 60_000)).await.unwrap();
    broker.fill(&placed, shares(4), won(59_000)).unwrap();
    let amended = broker.amend(&placed, won(61_000)).await.unwrap();
    broker.cancel(&amended).await.unwrap();
    // A refused order has no number and sends nothing.
    broker.place(&buy(100, 60_000)).await.unwrap_err();

    let update = |number: &str, original: Option<&str>, kind, quantity: u32, event, open: u32| {
        OrderUpdate::new(
            number.to_owned(),
            original.map(str::to_owned),
            kind,
            samsung(),
            Side::Buy,
            shares(quantity),
            event,
        )
        .with_time(at(7))
        .with_open_quantity(shares(open))
        // Only the fill below has filled anything of its order.
        .with_filled_quantity(shares(0))
    };
    let accepted = |quantity: u32, price: Option<u32>| OrderEvent::Accepted {
        quantity: shares(quantity),
        price: price.map(won),
    };
    let confirmed = |quantity: u32, price: Option<u32>| OrderEvent::Confirmed {
        quantity: shares(quantity),
        price: price.map(won),
    };
    let filled = OrderEvent::Filled {
        quantity: shares(4),
        price: won(59_000),
    };
    let (one, two, three) = ("0000000001", "0000000002", "0000000003");
    let expected = [
        update(
            one,
            None,
            OrderKind::New,
            10,
            accepted(10, Some(60_000)),
            10,
        ),
        update(one, None, OrderKind::New, 10, filled, 6).with_filled_quantity(shares(4)),
        update(
            two,
            Some(one),
            OrderKind::Amend,
            6,
            accepted(6, Some(61_000)),
            6,
        ),
        update(
            two,
            Some(one),
            OrderKind::Amend,
            6,
            confirmed(6, Some(61_000)),
            6,
        ),
        update(three, Some(two), OrderKind::Cancel, 6, accepted(6, None), 0),
        update(
            three,
            Some(two),
            OrderKind::Cancel,
            6,
            confirmed(6, None),
            0,
        ),
    ];
    let received = drain(&mut updates);
    assert_eq!(received, expected);
    assert!(
        received
            .iter()
            .all(|update| update.account.is_none() && update.branch.is_none())
    );
    assert_eq!(drain(&mut second), expected);

    // An automatic fill reports after the acceptance.
    broker.set_automatic_fills(true);
    broker.place(&buy(1, 70_000)).await.unwrap();
    let events: Vec<_> = drain(&mut updates)
        .into_iter()
        .map(|update| update.event)
        .collect();
    let filled = OrderEvent::Filled {
        quantity: shares(1),
        price: won(70_000),
    };
    assert_eq!(events, [accepted(1, Some(70_000)), filled]);
}

#[tokio::test]
async fn test_fake_21_a_trade_reaches_the_subscribers_of_its_symbol() {
    let broker = FakeBroker::new();
    broker.set_time(at(3));
    broker.set_base_price(samsung(), won(70_000));
    let mut krx = broker.trades(&[samsung(), hynix()]).await.unwrap();
    let mut all = broker
        .trades_on(&[samsung()], QuoteSource::Consolidated)
        .await
        .unwrap();
    let mut other = broker.trades(&[hynix()]).await.unwrap();

    broker.set_price(samsung(), won(70_500));
    assert!(drain(&mut krx).is_empty());
    broker.trade(samsung(), won(71_400), shares(3));
    broker.trade(samsung(), won(71_000), shares(2));

    let trades = drain(&mut krx);
    let [first, last] = trades.as_slice() else {
        panic!("expected two trades");
    };
    assert_eq!(first.symbol, samsung());
    assert_eq!(first.source, QuoteSource::Venue(Venue::Krx));
    assert_eq!(first.venue, Some(Venue::Krx));
    assert_eq!(first.time, at(3));
    assert_eq!(first.price, won(71_400));
    assert_eq!(first.quantity, shares(3));
    assert_eq!(first.side, None);
    assert_eq!(first.change, Some(PriceChange::from(1_400_u32)));
    assert_eq!(first.change_rate, Some("2.00".parse::<Percent>().unwrap()));
    assert_eq!(first.volume, Some(shares(3)));
    assert_eq!(first.turnover, Some(cash(214_200)));
    assert_eq!(last.volume, Some(shares(5)));
    assert_eq!(last.turnover, Some(cash(356_200)));

    let consolidated = drain(&mut all);
    assert_eq!(consolidated.len(), 2);
    assert_eq!(consolidated[0].source, QuoteSource::Consolidated);
    assert_eq!(consolidated[0].venue, None);
    assert!(drain(&mut other).is_empty());
}

#[tokio::test]
async fn test_fake_22_an_order_book_reaches_the_subscribers_of_its_symbol() {
    let broker = FakeBroker::new();
    let mut nxt = broker
        .order_books_on(&[samsung()], Venue::Nxt)
        .await
        .unwrap();
    let mut other = broker.order_books(&[hynix()]).await.unwrap();

    let book = OrderBook::new(
        samsung(),
        QuoteSource::Venue(Venue::Krx),
        vec![Level::new(won(70_100), shares(30))],
        Vec::new(),
    )
    .with_totals(shares(30), Quantity::ZERO);
    broker.set_order_book(book.clone());

    let received = drain(&mut nxt);
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].source, QuoteSource::Venue(Venue::Nxt));
    assert_eq!(received[0].asks, book.asks);
    assert!(drain(&mut other).is_empty());
}

#[tokio::test]
async fn test_fake_23_a_subscription_needs_a_symbol_and_keeps_the_newest_1024() {
    let broker = FakeBroker::new();
    let none = broker.trades(&[]).await.unwrap_err();
    assert_eq!(none.kind(), ErrorKind::InvalidRequest);
    let none = broker.order_books(&[]).await.unwrap_err();
    assert_eq!(none.kind(), ErrorKind::InvalidRequest);

    let mut trades = broker.trades(&[samsung()]).await.unwrap();
    let dropped = broker.trades(&[samsung()]).await.unwrap();
    drop(dropped);
    for price in 1..=1_030_u32 {
        broker.trade(samsung(), won(price), shares(1));
    }

    let first = trades.next().await.unwrap().unwrap();
    assert_eq!(first, Update::Gap(hoga::Gap::Dropped { count: 6 }));
    let kept = drain(&mut trades);
    assert_eq!(kept.len(), 1_024);
    assert_eq!(kept[0].price, won(7));
    // Nothing more is waiting, and the subscription is open until the broker is gone.
    assert!(now(trades.next()).is_none());
    drop(broker);
    assert!(trades.next().await.is_none());
}

#[tokio::test]
async fn test_fake_24_a_planned_failure_is_returned_once_and_nothing_happens() {
    let broker = funded();
    let failure = |text: &'static str| Error::new(ErrorKind::RateLimited, text);
    broker.fail_next(Call::Quote, failure("first"));
    broker.fail_next(Call::Quote, failure("second"));
    broker.fail_next(Call::Place, failure("place"));
    broker.fail_next(Call::OrderUpdates, failure("updates"));

    // Another call is not affected.
    broker.portfolio().await.unwrap();
    // The short form and the `_on` form are one call.
    let first = broker.quote(samsung()).await.unwrap_err();
    let second = broker.quote_on(samsung(), Venue::Nxt).await.unwrap_err();
    assert_eq!(first.to_string(), "first");
    assert_eq!(second.to_string(), "second");
    assert_eq!(second.kind(), ErrorKind::RateLimited);
    assert!(!second.order_definitely_not_placed());
    broker.quote(samsung()).await.unwrap();

    let place = broker.place(&buy(1, 70_000)).await.unwrap_err();
    assert_eq!(place.to_string(), "place");
    assert!(place.order_definitely_not_placed());
    assert!(broker.orders().await.unwrap().is_empty());
    broker.place(&buy(1, 70_000)).await.unwrap();

    assert_eq!(
        broker.order_updates().await.unwrap_err().to_string(),
        "updates"
    );
    let _open = broker.order_updates().await.unwrap();
}

#[tokio::test]
async fn test_fake_25_a_lost_reply_leaves_the_outcome_of_an_order_unknown() {
    let broker = funded();
    broker.set_automatic_fills(false);
    broker.set_time(at(40));

    broker.lose_next_reply(Call::Place);
    let order = buy(2, 60_000);
    let lost = broker.place(&order).await.unwrap_err();
    assert_eq!(lost.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(!lost.order_definitely_not_placed());
    assert_eq!(lost.order_sent_at(), Some(at(40)));
    let found = broker.find_orders(&order, at(40)).await.unwrap();
    assert_eq!(found.len(), 1);
    let placed = found[0].order.clone();

    broker.lose_next_reply(Call::Amend);
    let lost = broker.amend(&placed, won(61_000)).await.unwrap_err();
    assert_eq!(lost.kind(), ErrorKind::OrderOutcomeUnknown);
    let orders = broker.orders().await.unwrap();
    assert_eq!(orders[0].kind, OrderKind::Amend);
    assert_eq!(orders[0].original.as_deref(), Some(placed.number()));

    broker.lose_next_reply(Call::Cancel);
    let lost = broker.cancel(&orders[0].order).await.unwrap_err();
    assert_eq!(lost.kind(), ErrorKind::OrderOutcomeUnknown);
    assert_eq!(broker.orders().await.unwrap()[0].kind, OrderKind::Cancel);

    // An order the broker would have refused is unknown to the caller too, and is not there.
    broker.lose_next_reply(Call::Place);
    let dear = buy(100, 60_000);
    let lost = broker.place(&dear).await.unwrap_err();
    assert_eq!(lost.kind(), ErrorKind::OrderOutcomeUnknown);
    assert!(broker.find_orders(&dear, at(40)).await.unwrap().is_empty());

    // A query whose reply is lost is a timeout.
    broker.lose_next_reply(Call::Portfolio);
    let lost = broker.portfolio().await.unwrap_err();
    assert_eq!(lost.kind(), ErrorKind::Transport);
    assert!(lost.is_timeout());
    assert_eq!(lost.order_sent_at(), None);
    broker.portfolio().await.unwrap();
}

#[tokio::test]
async fn test_fake_26_the_time_is_the_one_set_or_the_system_clock() {
    let broker = funded();
    let before = Timestamp::now();
    broker.place(&buy(1, 70_000)).await.unwrap();
    let stamped = broker.orders().await.unwrap()[0].ordered_at;
    assert!(stamped >= before && stamped <= Timestamp::now());

    broker.set_time(at(1));
    broker.place(&buy(1, 70_000)).await.unwrap();
    broker.set_time(at(2));
    broker.place(&buy(1, 70_000)).await.unwrap();
    let orders = broker.orders().await.unwrap();
    assert_eq!(orders[0].ordered_at, at(2));
    assert_eq!(orders[1].ordered_at, at(1));
}

#[test]
fn test_fake_27_it_supports_everything_hoga_has() {
    let broker = FakeBroker::new();
    assert_eq!(broker.market_data_support(), hoga::MarketDataSupport::all());
    assert_eq!(broker.trading_support(), hoga::TradingSupport::all());
}

#[tokio::test]
async fn test_fake_27_an_order_without_a_routing_goes_to_krx() {
    let broker = funded();
    let order = buy(1, 70_000);
    assert_eq!(order.routing(), None);

    let placed = broker.place(&order).await.unwrap();

    assert_eq!(placed.routing(), hoga::Routing::Venue(Venue::Krx));
    assert_eq!(
        broker.trading_support().default_routing(),
        hoga::Routing::Venue(Venue::Krx)
    );
    assert_eq!(
        broker.market_data_support().default_source(),
        QuoteSource::Venue(Venue::Krx)
    );
}
