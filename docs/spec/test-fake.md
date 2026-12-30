# The fake broker

- Status: Implemented
- Related ADRs: ADR-0003, ADR-0007, ADR-0016
- Related specs: [core-traits](core-traits.md), [core-realtime](core-realtime.md), [core-order](core-order.md), [core-portfolio](core-portfolio.md), [core-market](core-market.md)

## Scope

Covers `FakeBroker` of the crate `hoga-test`: a broker that exists only in memory, for testing code written against the common traits without an account. It keeps one account and the prices a test gives it, and follows the few rules below. It is not a market simulator: there is one price per symbol, and no fees, taxes, margin, settlement days, trading hours, tick sizes or orders of other people.

## Public API

```rust
#[derive(Clone)]
pub struct FakeBroker { /* ... */ }

impl FakeBroker {
    pub fn new() -> Self;

    // The account and the market.
    pub fn set_cash(&self, cash: Amount);
    pub fn set_position(&self, symbol: Symbol, quantity: Quantity, average_price: Price);
    pub fn set_price(&self, symbol: Symbol, price: Price);
    pub fn set_base_price(&self, symbol: Symbol, base_price: Price);
    pub fn trade(&self, symbol: Symbol, price: Price, quantity: Quantity);
    pub fn set_order_book(&self, order_book: OrderBook);
    pub fn set_candles(&self, symbol: Symbol, period: CandlePeriod, candles: Vec<Candle>);
    pub fn set_minute_candles(&self, symbol: Symbol, candles: Vec<MinuteCandle>);
    pub fn set_symbols(&self, symbols: Vec<ListedSymbol>);
    pub fn set_time(&self, time: Timestamp);

    // Fills.
    pub fn set_automatic_fills(&self, automatic: bool);
    pub fn fill(&self, order: &OrderRef, quantity: Quantity, price: Price) -> Result<()>;

    // Failures.
    pub fn fail_next(&self, call: Call, error: Error);
    pub fn lose_next_reply(&self, call: Call);
}

impl MarketData for FakeBroker { /* ... */ }
impl Account for FakeBroker { /* ... */ }
impl Trading for FakeBroker { /* ... */ }
impl RealtimeMarketData for FakeBroker { /* ... */ }
impl RealtimeOrders for FakeBroker { /* ... */ }

#[non_exhaustive]
pub enum Call {
    Quote, OrderBook, Candles, MinuteCandles, Symbols,
    Portfolio, BuyingPower, Orders, FindOrders,
    Place, Amend, Cancel,
    Trades, OrderBooks, OrderUpdates,
}
```

## Requirements

### The value

- **TEST-FAKE-1**: `FakeBroker` implements `MarketData`, `Account`, `Trading`, `RealtimeMarketData` and `RealtimeOrders`, so it is a `Broker` and can be held as a `Box<dyn DynBroker>` ([core-traits](core-traits.md)). No call reaches outside the process or waits.
- **TEST-FAKE-2**: `FakeBroker` is `Clone`, `Default`, `Send` and `Sync`. A clone is another handle to the same account. Its `Debug` output is `FakeBroker { .. }`. A new one has no cash, no prices, no holdings and no orders, and fills orders by itself.
- **TEST-FAKE-27**: `market_data_support` and `trading_support` answer `all()` ([core-support](core-support.md)): the fake broker takes every quote source, candle period, routing and order type. Its default source and default routing are KRX: an order that names no routing gets a reference that says KRX.
- **TEST-FAKE-26**: The time stamped on orders, trades and updates is the one given to `set_time`, and the system clock until it is called.

### Market data

- **TEST-FAKE-3**: A symbol has a price once `set_price`, `trade` or `set_base_price` has given it one. There is one price per symbol: `quote_on` returns the same values for every source, with `source` set to the one asked for. `price` is the last price given, `open` the first, `high` and `low` the highest and lowest, `change` the price less the base price, and `change_rate` that change as a percentage of the base price, rounded to two decimal places (0 when the base price is 0). `volume` and `turnover` are the sums of the quantities and amounts given to `trade`. A symbol without a price is a `NotFound` error.
- **TEST-FAKE-4**: The base price is the first price of the symbol until `set_base_price` sets it. `set_base_price` on a symbol without a price also makes it the price. `upper_limit` is the base price times 1.3 rounded down to a whole number, and `lower_limit` the base price times 0.7 rounded up to one; neither is aligned to a tick size.
- **TEST-FAKE-5**: `order_book_on` returns the order book last given to `set_order_book` for the symbol, with `source` set to the one asked for, and a `NotFound` error when none was given. The order book has no part in filling orders.
- **TEST-FAKE-6**: `candles_on` returns the candles given to `set_candles` for the symbol and period whose date is within the range asked for, in the order they were given; the source is not looked at. `minute_candles_on` returns the candles given to `set_minute_candles` that start on the date asked for in Korean time (UTC+9). Either is empty when nothing was given.
- **TEST-FAKE-7**: `symbols` returns the list given to `set_symbols`, empty by default. The `name` of a position, and of an order record when its row is made, is the name the list has for the symbol, or the symbol's code when the list does not have it.

### The account

- **TEST-FAKE-8**: `portfolio` returns one position per symbol held, in the order the symbols were first held. `average_price` is what the quantity cost divided by the quantity, to four decimal places; `purchase_amount` is what it cost; `price` is the symbol's price, or the average price when it has none; `valuation` is the price times the quantity; `profit_loss` is the valuation less the purchase amount, and `profit_loss_rate` that as a percentage of the purchase amount to two decimal places; `orderable_quantity` is the quantity less the remaining quantities of the open sell orders for the symbol. In the balance, `deposit` and `settled_deposit` are the cash, `purchase_amount`, `valuation` and `profit_loss` are the sums over the positions, and `total_assets` and `net_assets` are the cash plus the valuation. `set_position` replaces what is held of a symbol, and a quantity of 0 removes it.
- **TEST-FAKE-9**: `buying_power` returns the available cash as `cash`, `amount` and `margin_amount`, and that cash divided by `unit_price`, rounded down to a whole number, as `quantity` and `margin_quantity`. The available cash is the cash less what the open buy orders claim (TEST-FAKE-11), and not less than 0. `unit_price` is the price of a limit order and the upper price limit for a market order. A symbol without a price is a `NotFound` error.

### Orders

- **TEST-FAKE-10**: An accepted order gets a number of ten digits, counted from `0000000001` in the order of acceptance; amends and cancels take numbers from the same count. The `OrderRef` carries the order's symbol and routing and no branch. The order history gains a row with `kind` `New`, the time, the order's values, nothing filled and the whole quantity remaining. Every row has `filled_amount`, `canceled_quantity` and `rejected_quantity` as `Some`.
- **TEST-FAKE-11**: `place` refuses an order whose symbol has no price; a buy that costs more than the available cash, where the cost is the quantity at the limit price, or at the last price for a market order, and each open buy order claims its remaining quantity at its price in the same way; and a sell of more than the orderable quantity (TEST-FAKE-8). A refusal is an `OrderRejected` error for which `order_definitely_not_placed` is true; it takes no number, adds no row and sends no update.
- **TEST-FAKE-12**: With automatic fills on, an order is looked at as it is accepted: a market order fills at the last price, and so does a limit order when the last price is at or below the limit of a buy or at or above the limit of a sell. Any other limit order waits. A fill made automatically is always of the whole remaining quantity.
- **TEST-FAKE-13**: With automatic fills on, each `set_price` and `trade` looks at the open orders of the symbol, oldest first. A waiting limit order that the new price reaches (as in TEST-FAKE-12) fills at its limit price; a waiting market order fills at the new price.
- **TEST-FAKE-14**: A fill takes the quantity at the fill price from the cash for a buy and adds it for a sell, and changes the holding at once. A buy adds its quantity and its amount to the holding. A sell removes its quantity and that quantity at the average price, so the average price of what is kept does not change; a holding that reaches 0 is removed. The order's row gains the quantity in `filled_quantity` and the amount in `filled_amount`, loses the quantity from `remaining_quantity`, and has `average_fill_price` equal to the filled amount divided by the filled quantity, to four decimal places.
- **TEST-FAKE-15**: `set_automatic_fills(false)` stops TEST-FAKE-12 and 13; turning it on again applies from the next placement, amend or price change. `fill` fills the given quantity of an open order at the given price, whatever the symbol's price is and whether automatic fills are on or off. It is a `NotFound` error when no open order has the reference's number and symbol, and an `InvalidRequest` error when the quantity is 0 or more than what remains; neither changes anything.
- **TEST-FAKE-16**: `amend` replaces an open order by a new one: a row with `kind` `Amend`, a new number, `original` the number of the order amended, its side, the remaining quantity as its quantity, and the new price. The amended order keeps what it had filled and has nothing remaining. The returned `OrderRef` has the new number and the symbol and routing of the reference given, and it is the one to amend, cancel or fill from then on. With automatic fills on, the new order is looked at as in TEST-FAKE-12. A price of 0 is an `InvalidRequest` error. An amend of a buy that costs more than the available cash plus what the amended order claimed is refused as in TEST-FAKE-11.
- **TEST-FAKE-17**: `cancel` takes the whole remaining quantity of an open order: the order has nothing remaining and gains that quantity in `canceled_quantity`, and a row with `kind` `Cancel` is added, with a new number, `original` the number of the order cancelled, its side, the cancelled quantity as `quantity` and `canceled_quantity`, no price and nothing remaining. What the order claimed is free again.
- **TEST-FAKE-18**: An order is open while it is not a cancel and has a remaining quantity. `amend` and `cancel` find the order by the number and the symbol of the reference; the routing is not compared. When no open order matches (it was filled, amended or cancelled, the number is unknown, or the symbol differs), the result is an `OrderRejected` error for which `order_definitely_not_placed` is true, and nothing changes.
- **TEST-FAKE-19**: `orders` returns every row, most recent first. `find_orders` returns, most recent first, the rows with `kind` `New` whose symbol, side, quantity and price are those of the order given (a market order has no price) and whose time is not more than 60 seconds before `since`. The routing is not compared.

### Realtime

- **TEST-FAKE-20**: Each `order_updates` subscription receives an update for every step that follows it, in the order the steps happen: `Accepted` when an order, amend or cancel gets its row, with the quantity and price of that row; `Confirmed` right after the `Accepted` of an amend or a cancel, with the same values; `Filled` for each fill, with the quantity and price of that fill. An update carries the row's number, `original`, kind, symbol, side and quantity, the time, `open_quantity` as the row's remaining quantity after the step, and `filled_quantity` as what the row has filled after the step. `account` and `branch` are `None`.
- **TEST-FAKE-21**: `trade` sends a `Trade` to every `trades` subscription that asked for the symbol: the symbol, the price and quantity given, the time, the change and change rate of TEST-FAKE-3, and the symbol's volume and turnover including this trade. `source` is the one the subscription asked for, `venue` is that venue or `None` for the consolidated feed, and `side` is `None`. `set_price` sends nothing.
- **TEST-FAKE-22**: `set_order_book` sends the order book to every `order_books` subscription that asked for its symbol, with `source` set to the one the subscription asked for.
- **TEST-FAKE-23**: `trades_on` and `order_books_on` with no symbols are an `InvalidRequest` error. Every subscription holds 1,024 values and drops the oldest when full (`Gap::Dropped`, CORE-RT-31). It ends only when the broker and all its clones are dropped. A subscription that was dropped receives nothing more and does not affect the others.

### Failures

- **TEST-FAKE-24**: `fail_next(call, error)` makes the next call of that kind return the error and do nothing. A short form and its `_on` form are the same kind. Each planned failure is used once; several for one kind are used in the order given, and other kinds are not affected. For `Place`, `Amend` and `Cancel` the error returned is marked so that `order_definitely_not_placed` is true.
- **TEST-FAKE-25**: `lose_next_reply(call)` lets the next call of that kind happen and returns an error in place of its answer; it shares the queue of TEST-FAKE-24. For `Place`, `Amend` and `Cancel` the request is carried out by the rules above, and the error is `OrderOutcomeUnknown` with `order_sent_at` set to the time and `order_definitely_not_placed` false, whether the request was accepted or would have been refused (ADR-0007). For any other kind the error is `Transport` with `is_timeout` true, and a subscription is not made.

## Edge cases

- **A market order with automatic fills off**: it waits like any other and claims cash at the last price. Amending it gives it a price.
- **A manual fill that the account cannot cover**: `fill` does not check the cash or the holding, so a fill at a price above the one the order claimed can leave the cash below 0, and a sell fill takes no more than is held.
- **Changing the account under open orders**: `set_cash` and `set_position` do not look at open orders. An order accepted earlier stays.
- **A poisoned lock**: a test that panics while another thread uses the broker does not make later calls panic.

## Verification

Each requirement is checked by a test named `test_fake_N_…` in `crates/hoga-test/tests/fake.rs`, which uses the broker through `hoga`, as a user's test does.
