//! The messages of the realtime connection (`docs/spec/toss-realtime.md`).
//!
//! The client declares its whole set of subscriptions as one JSON array. The server answers
//! with JSON objects told apart by `type`.

use std::collections::{HashMap, VecDeque};

use hoga_core::rust_decimal::Decimal;
use hoga_core::{
    Amount, OrderBook, OrderEvent, OrderKind, OrderUpdate, Price, Quantity, QuoteSource, Side,
    Symbol, Trade,
};
use serde::Deserialize;
use serde_json::Value;

use crate::kst;
use crate::wire::Fields;

const FIELDS: Fields = Fields("realtime");

/// What a subscription is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Kind {
    Trades,
    OrderBooks,
    Orders,
}

impl Kind {
    pub(crate) const ALL: [Self; 3] = [Self::Trades, Self::OrderBooks, Self::Orders];

    /// The `type` of the declaration (TOSS-RT-12).
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Trades => "trade:kr",
            Self::OrderBooks => "orderbook:kr",
            Self::Orders => "personal:order",
        }
    }
}

/// One item of the declaration: a kind and a code. The code is a symbol code, or an account
/// sequence for order events.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Topic {
    pub(crate) kind: Kind,
    pub(crate) code: String,
}

impl Topic {
    /// Reads the name the server gives a topic: the type, a colon and the code
    /// (TOSS-RT-31). `None` for a type hoga does not subscribe to.
    pub(crate) fn parse(name: &str) -> Option<Self> {
        Kind::ALL.into_iter().find_map(|kind| {
            let code = name.strip_prefix(kind.name())?.strip_prefix(':')?;
            (!code.is_empty()).then(|| Self {
                kind,
                code: code.to_owned(),
            })
        })
    }
}

/// The declaration of a whole set (TOSS-RT-12). An empty set is an empty array, which the
/// server takes as "nothing"; it carries no `id`, and nobody waits for its answer.
pub(crate) fn declaration<'a>(id: &str, topics: impl Iterator<Item = &'a Topic>) -> String {
    let mut codes: [Vec<&str>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for topic in topics {
        let slot = match topic.kind {
            Kind::Trades => 0,
            Kind::OrderBooks => 1,
            Kind::Orders => 2,
        };
        if let Some(codes) = codes.get_mut(slot) {
            codes.push(topic.code.as_str());
        }
    }
    let mut elements = Vec::new();
    for (kind, mut codes) in Kind::ALL.into_iter().zip(codes) {
        if !codes.is_empty() {
            codes.sort_unstable();
            elements.push(serde_json::json!({"type": kind.name(), "codes": codes}));
        }
    }
    if !elements.is_empty() {
        elements.insert(0, serde_json::json!({"id": id}));
    }
    Value::Array(elements).to_string()
}

/// An item the server did not accept (TOSS-RT-14).
pub(crate) struct Rejected {
    pub(crate) topic: Option<Topic>,
    pub(crate) code: String,
    pub(crate) message: String,
}

/// A frame of the server (TOSS-RT-30).
pub(crate) enum Frame {
    /// The answer to a declaration.
    Subscriptions {
        id: Option<String>,
        rejected: Vec<Rejected>,
    },
    /// Data of one topic.
    Message {
        topic: Topic,
        data: Value,
    },
    /// Data of a topic hoga does not read.
    OtherTopic,
    /// A refused declaration (with an `id`) or a notice about the connection (without).
    Error {
        id: Option<String>,
        code: String,
        message: String,
    },
    Pong,
}

#[derive(Deserialize)]
struct WireFrame {
    #[serde(default, rename = "type")]
    kind: Option<Value>,
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    topic: Option<Value>,
    #[serde(default)]
    data: Option<Value>,
    #[serde(default)]
    rejected: Option<Value>,
    #[serde(default)]
    error: Option<Value>,
}

impl Frame {
    /// Reads a text frame. `None` for anything that is not a frame hoga knows.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let wire: WireFrame = serde_json::from_str(text).ok()?;
        let text_of = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
        let id = text_of(wire.id.as_ref());
        match wire.kind.as_ref().and_then(Value::as_str)? {
            "subscriptions" => {
                let rejected = wire
                    .rejected
                    .as_ref()
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .map(|item| Rejected {
                                topic: item
                                    .get("target")
                                    .and_then(Value::as_str)
                                    .and_then(Topic::parse),
                                code: text_of(item.get("code")).unwrap_or_default(),
                                message: text_of(item.get("message")).unwrap_or_default(),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Some(Self::Subscriptions { id, rejected })
            }
            "message" => {
                let name = wire.topic.as_ref().and_then(Value::as_str)?;
                Some(match Topic::parse(name) {
                    Some(topic) => Self::Message {
                        topic,
                        data: wire.data.unwrap_or(Value::Null),
                    },
                    None => Self::OtherTopic,
                })
            }
            "error" => {
                let error = wire.error.as_ref();
                Some(Self::Error {
                    id,
                    code: text_of(error.and_then(|error| error.get("code")))?,
                    message: text_of(error.and_then(|error| error.get("message")))
                        .unwrap_or_default(),
                })
            }
            "pong" => Some(Self::Pong),
            _ => None,
        }
    }
}

/// A trade of the consolidated feed (TOSS-RT-32).
pub(crate) fn trade(data: &Value, symbol: Symbol) -> Option<Trade> {
    FIELDS.expect_won(data.get("currency")).ok()?;
    let time = data
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(kst::instant)?;
    Some(Trade::new(
        symbol,
        QuoteSource::Consolidated,
        time,
        FIELDS.won("price", data.get("price")).ok()?,
        FIELDS.shares("volume", data.get("volume")).ok()?,
    ))
}

/// A whole order book (TOSS-RT-33).
pub(crate) fn order_book(data: &Value, symbol: Symbol) -> Option<OrderBook> {
    crate::order_book::Wire::deserialize(data)
        .ok()?
        .book(symbol)
        .ok()
}

/// What an order event turned out to be.
pub(crate) enum Event {
    Update(Box<OrderUpdate>),
    /// Nothing to deliver, and nothing was missed: an order that is not in won, or a fill
    /// event without a new fill (TOSS-RT-60, 65).
    Nothing,
    Unreadable,
}

/// The most orders whose fills are remembered on a connection (TOSS-RT-68).
const MAX_REMEMBERED: usize = 10_000;

/// What was filled of an order at its last snapshot.
#[derive(Clone, Copy)]
struct Filled {
    quantity: Quantity,
    /// `None` when the snapshot had no amount.
    amount: Option<Amount>,
}

/// The filled totals of the orders seen on a connection. An order event is the order as it
/// stands, so a fill is the difference between two snapshots (TOSS-RT-64).
#[derive(Default)]
pub(crate) struct Fills {
    seen: HashMap<String, Filled>,
    /// The order IDs in the order they were first seen, to forget the oldest first.
    oldest: VecDeque<String>,
}

impl Fills {
    /// Forgets everything: the events of a lost connection are not sent again
    /// (TOSS-RT-66).
    pub(crate) fn clear(&mut self) {
        self.seen.clear();
        self.oldest.clear();
    }

    fn remember(&mut self, id: &str, filled: Filled) {
        if let Some(known) = self.seen.get_mut(id) {
            *known = filled;
            return;
        }
        while self.seen.len() >= MAX_REMEMBERED {
            match self.oldest.pop_front() {
                Some(oldest) => {
                    self.seen.remove(&oldest);
                }
                None => self.seen.clear(),
            }
        }
        self.seen.insert(id.to_owned(), filled);
        self.oldest.push_back(id.to_owned());
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.seen.len()
    }

    /// Reads an order event (TOSS-RT-60 to 68).
    pub(crate) fn event(&mut self, data: &Value) -> Event {
        let Some(order) = data.get("order") else {
            return Event::Unreadable;
        };
        match order.get("currency").and_then(Value::as_str) {
            Some("KRW") => {}
            Some(_) => return Event::Nothing,
            None => return Event::Unreadable,
        }
        let Some(snapshot) = Snapshot::read(order) else {
            return Event::Unreadable;
        };
        let before = self.seen.get(snapshot.id).copied().unwrap_or(Filled {
            quantity: Quantity::from(0_u32),
            amount: Some(Amount::new(Decimal::ZERO)),
        });
        // Every snapshot updates the totals, whatever its event (TOSS-RT-67).
        if snapshot.ended() {
            self.seen.remove(snapshot.id);
        } else {
            self.remember(
                snapshot.id,
                Filled {
                    quantity: snapshot.filled,
                    // An order with nothing filled has no amount; it is zero.
                    amount: if snapshot.filled.as_decimal().is_zero() {
                        Some(Amount::new(Decimal::ZERO))
                    } else {
                        snapshot.filled_amount
                    },
                },
            );
        }

        let Some(name) = data.get("event").and_then(Value::as_str) else {
            return Event::Unreadable;
        };
        let unfilled = snapshot.unfilled();
        let (kind, event) = match name {
            "PENDING" => (
                OrderKind::New,
                OrderEvent::Accepted {
                    quantity: snapshot.quantity,
                    price: snapshot.price,
                },
            ),
            "PARTIAL_FILL" | "FILL" => match snapshot.fill_since(before) {
                Some(Some((quantity, price))) => {
                    (OrderKind::New, OrderEvent::Filled { quantity, price })
                }
                Some(None) => return Event::Nothing,
                None => return Event::Unreadable,
            },
            "CANCELING" => (
                OrderKind::Cancel,
                OrderEvent::Accepted {
                    quantity: snapshot.open(),
                    price: None,
                },
            ),
            "CANCELED" => (
                OrderKind::Cancel,
                OrderEvent::Confirmed {
                    quantity: unfilled,
                    price: None,
                },
            ),
            "REPLACING" => (
                OrderKind::Amend,
                OrderEvent::Accepted {
                    quantity: snapshot.open(),
                    price: snapshot.price,
                },
            ),
            "REPLACED" => (
                OrderKind::Amend,
                OrderEvent::Confirmed {
                    quantity: unfilled,
                    price: snapshot.price,
                },
            ),
            "REJECTED" => (OrderKind::New, OrderEvent::Rejected),
            "CANCEL_REJECTED" => (OrderKind::Cancel, OrderEvent::Rejected),
            "REPLACE_REJECTED" => (OrderKind::Amend, OrderEvent::Rejected),
            // The events can grow (TOSS-RT-63).
            _ => return Event::Unreadable,
        };
        let update = OrderUpdate::new(
            snapshot.id.to_owned(),
            None,
            kind,
            snapshot.symbol,
            snapshot.side,
            snapshot.quantity,
            event,
        )
        .with_open_quantity(snapshot.open())
        .with_filled_quantity(snapshot.filled);
        Event::Update(Box::new(update))
    }
}

/// The order of an event, as it stands.
struct Snapshot<'a> {
    id: &'a str,
    symbol: Symbol,
    side: Side,
    status: &'a str,
    quantity: Quantity,
    price: Option<Price>,
    filled: Quantity,
    average: Option<Price>,
    filled_amount: Option<Amount>,
}

impl<'a> Snapshot<'a> {
    fn read(order: &'a Value) -> Option<Self> {
        let text = |key: &str| order.get(key).and_then(Value::as_str);
        let nullable = |value: Option<&'a Value>| value.filter(|value| !value.is_null());
        let execution = order.get("execution")?;
        let quantity = FIELDS.shares("quantity", order.get("quantity")).ok()?;
        let filled = FIELDS
            .shares("filledQuantity", execution.get("filledQuantity"))
            .ok()?;
        // More filled than ordered is not an order hoga can describe.
        quantity.checked_sub(filled)?;
        Some(Self {
            id: text("orderId").filter(|id| !id.is_empty())?,
            symbol: Symbol::kr(text("symbol")?).ok()?,
            side: match text("side")? {
                "BUY" => Side::Buy,
                "SELL" => Side::Sell,
                _ => return None,
            },
            status: text("status")?,
            quantity,
            price: match nullable(order.get("price")) {
                Some(value) => Some(FIELDS.price("price", Some(value)).ok()?),
                None => None,
            },
            filled,
            average: match nullable(execution.get("averageFilledPrice")) {
                Some(value) => Some(FIELDS.price("averageFilledPrice", Some(value)).ok()?),
                None => None,
            },
            filled_amount: match nullable(execution.get("filledAmount")) {
                Some(value) => Some(FIELDS.amount("filledAmount", Some(value)).ok()?),
                None => None,
            },
        })
    }

    /// The quantity that has not been filled.
    fn unfilled(&self) -> Quantity {
        self.quantity
            .checked_sub(self.filled)
            .unwrap_or(Quantity::from(0_u32))
    }

    /// The quantity that can still be filled (TOSS-RT-61).
    fn open(&self) -> Quantity {
        match self.status {
            "PENDING" | "PARTIAL_FILLED" | "PENDING_CANCEL" | "PENDING_REPLACE" => self.unfilled(),
            _ => Quantity::from(0_u32),
        }
    }

    /// Whether the order has reached a status that ends it (TOSS-RT-66).
    fn ended(&self) -> bool {
        matches!(self.status, "FILLED" | "CANCELED" | "REJECTED" | "REPLACED")
    }

    /// The fill since the totals `before`: its quantity and price. `Some(None)` when nothing
    /// new was filled; `None` when no price can be given (TOSS-RT-64, 65).
    fn fill_since(&self, before: Filled) -> Option<Option<(Quantity, Price)>> {
        let Some(quantity) = self
            .filled
            .checked_sub(before.quantity)
            .filter(|quantity| !quantity.as_decimal().is_zero())
        else {
            return Some(None);
        };
        let exact = self
            .filled_amount
            .zip(before.amount)
            .and_then(|(now, then)| now.as_decimal().checked_sub(then.as_decimal()))
            .and_then(|amount| amount.checked_div(quantity.as_decimal()))
            .filter(|price| price.is_integer() && price.is_sign_positive() && !price.is_zero())
            .and_then(|price| Price::new(price).ok());
        exact.or(self.average).map(|price| Some((quantity, price)))
    }
}
