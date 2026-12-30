//! The messages of the realtime connection (KIWOOM-RT-4, 13, 19 to 23, 28, 60 to 65).
//!
//! Every message is a JSON object told apart by `trnm`. A data message carries entries whose
//! `values` map numeric field IDs to strings; the IDs come from the official field lists and
//! were checked against the paper server (`docs/brokers/kiwoom.md`).

use std::fmt;
use std::str::FromStr;

use hoga_core::jiff::civil::Date;
use hoga_core::{
    Amount, Level, OrderBook, OrderEvent, OrderKind, OrderUpdate, Price, Quantity, QuoteSource,
    Side, Symbol, Trade, Venue,
};
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Serialize};

use crate::kst;
use crate::order::is_number;
use crate::wire::Text;

/// The group every registration of hoga belongs to (KIWOOM-RT-13).
const GROUP: &str = "1";
/// The number of levels on each side of an order book.
const LEVELS: u16 = 10;

/// What a subscription asks for: the realtime type of its entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Trades,
    OrderBooks,
    OrderUpdates,
}

impl Kind {
    /// The realtime type as Kiwoom writes it (KIWOOM-RT-11, KIWOOM-RT-60).
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::Trades => "0B",
            Self::OrderBooks => "0D",
            Self::OrderUpdates => "00",
        }
    }

    /// The kind of a realtime type, if hoga reads it.
    pub(crate) fn of(code: &str) -> Option<Self> {
        match code {
            "0B" => Some(Self::Trades),
            "0D" => Some(Self::OrderBooks),
            "00" => Some(Self::OrderUpdates),
            _ => None,
        }
    }
}

#[derive(Serialize)]
struct Login<'a> {
    trnm: &'static str,
    token: &'a str,
}

/// The login message (KIWOOM-RT-4). The result holds the access token.
pub(crate) fn login(token: &str) -> Option<String> {
    serde_json::to_string(&Login {
        trnm: "LOGIN",
        token,
    })
    .ok()
}

#[derive(Serialize)]
struct Registration<'a> {
    trnm: &'static str,
    grp_no: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    refresh: Option<&'static str>,
    data: Vec<Group<'a>>,
}

#[derive(Serialize)]
struct Group<'a> {
    item: Vec<&'a str>,
    r#type: [&'static str; 1],
}

fn groups<'a, I>(subscriptions: impl IntoIterator<Item = (Kind, I)>) -> Vec<Group<'a>>
where
    I: IntoIterator<Item = &'a str>,
{
    subscriptions
        .into_iter()
        .map(|(kind, items)| Group {
            item: items.into_iter().collect(),
            r#type: [kind.code()],
        })
        .collect()
}

/// A registration message: one `data` element for each kind and its items (KIWOOM-RT-13,
/// KIWOOM-RT-42). Earlier registrations are kept.
pub(crate) fn register<'a, I>(subscriptions: impl IntoIterator<Item = (Kind, I)>) -> Option<String>
where
    I: IntoIterator<Item = &'a str>,
{
    serde_json::to_string(&Registration {
        trnm: "REG",
        grp_no: GROUP,
        refresh: Some("1"),
        data: groups(subscriptions),
    })
    .ok()
}

/// An unregistration message (KIWOOM-RT-19).
pub(crate) fn remove<'a, I>(subscriptions: impl IntoIterator<Item = (Kind, I)>) -> Option<String>
where
    I: IntoIterator<Item = &'a str>,
{
    serde_json::to_string(&Registration {
        trnm: "REMOVE",
        grp_no: GROUP,
        refresh: None,
        data: groups(subscriptions),
    })
    .ok()
}

/// The request an answer belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    Login,
    Register,
    Remove,
}

/// A notice from the server (KIWOOM-RT-45, KIWOOM-RT-48).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Notice {
    /// `R10001`: another connection logged in with the same app key.
    Replaced,
    /// Any other code, kept for the log when it is short and plain.
    Other(Option<String>),
}

/// A text frame, read.
#[derive(Debug)]
pub(crate) enum Message<'a> {
    /// The keepalive, answered with the same text.
    Ping,
    /// A data message and its entries.
    Data(Vec<Entry<'a>>),
    /// The answer to a request.
    Answer {
        to: Asked,
        /// `return_code`, if it was a whole number.
        code: Option<i64>,
        /// Whether the message says the access token was not accepted.
        token_rejected: bool,
    },
    Notice(Notice),
    /// A control message hoga does not know.
    Unknown,
}

impl<'a> Message<'a> {
    /// Reads a text frame. `None` means the text is not JSON of the expected shape
    /// (KIWOOM-RT-20).
    pub(crate) fn parse(text: &'a str) -> Option<Self> {
        let envelope: Envelope<'a> = serde_json::from_str(text).ok()?;
        let trnm = envelope.trnm.as_ref().and_then(Text::as_str);
        let asked = match trnm {
            Some("REAL") => return envelope.data.map(Self::Data),
            Some("PING") => return Some(Self::Ping),
            Some("SYSTEM") => {
                let code = envelope.code.as_ref().and_then(Text::as_str);
                return Some(Self::Notice(match code {
                    Some("R10001") => Notice::Replaced,
                    other => {
                        Notice::Other(other.filter(|code| plain_code(code)).map(str::to_owned))
                    }
                }));
            }
            Some("LOGIN") => Asked::Login,
            Some("REG") => Asked::Register,
            Some("REMOVE") => Asked::Remove,
            Some(_) | None => return Some(Self::Unknown),
        };
        let message = envelope.return_msg.as_ref().and_then(Text::as_str);
        Some(Self::Answer {
            to: asked,
            code: envelope.return_code.and_then(|code| code.0),
            token_rejected: message
                .is_some_and(|text| text.contains("CODE=8005") || text.contains("CODE=8103")),
        })
    }
}

/// Whether a code from the server is safe and short enough to log as it is.
fn plain_code(code: &str) -> bool {
    !code.is_empty() && code.len() <= 16 && code.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(borrow, default)]
    trnm: Option<Text<'a>>,
    #[serde(borrow, default)]
    data: Option<Vec<Entry<'a>>>,
    #[serde(default)]
    return_code: Option<Code>,
    #[serde(borrow, default)]
    return_msg: Option<Text<'a>>,
    #[serde(borrow, default)]
    code: Option<Text<'a>>,
}

/// `return_code`, which Kiwoom writes as a number here and as a string elsewhere. Anything
/// that is not a whole number is kept as `None`.
struct Code(Option<i64>);

impl<'de> Deserialize<'de> for Code {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct CodeVisitor;

        impl<'de> Visitor<'de> for CodeVisitor {
            type Value = Code;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a return code")
            }

            fn visit_i64<E>(self, value: i64) -> Result<Code, E> {
                Ok(Code(Some(value)))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Code, E> {
                Ok(Code(i64::try_from(value).ok()))
            }

            fn visit_str<E>(self, value: &str) -> Result<Code, E> {
                Ok(Code(value.trim().parse().ok()))
            }

            fn visit_f64<E>(self, _: f64) -> Result<Code, E> {
                Ok(Code(None))
            }

            fn visit_bool<E>(self, _: bool) -> Result<Code, E> {
                Ok(Code(None))
            }

            fn visit_unit<E>(self) -> Result<Code, E> {
                Ok(Code(None))
            }
        }

        deserializer.deserialize_any(CodeVisitor)
    }
}

/// One element of the `data` of a data message (KIWOOM-RT-20).
#[derive(Debug, Deserialize)]
pub(crate) struct Entry<'a> {
    #[serde(borrow, default)]
    r#type: Option<Text<'a>>,
    #[serde(borrow, default)]
    item: Option<Text<'a>>,
    #[serde(borrow, default)]
    values: Option<Values<'a>>,
}

impl Entry<'_> {
    /// The realtime type, such as `0B`.
    pub(crate) fn kind(&self) -> Option<&str> {
        self.r#type.as_ref().and_then(Text::as_str)
    }

    /// The registered item: the symbol code with its venue suffix.
    pub(crate) fn item(&self) -> Option<&str> {
        self.item.as_ref().and_then(Text::as_str)
    }

    pub(crate) const fn values(&self) -> Option<&Values<'_>> {
        self.values.as_ref()
    }
}

/// The values of an entry that hoga reads, by field ID. The others are skipped while parsing,
/// so an order book entry of 139 values keeps 42.
#[derive(Debug)]
pub(crate) struct Values<'a>(Vec<(u16, Text<'a>)>);

impl Values<'_> {
    /// The value of a field, if it is there and is a string. A space where a sign would be is
    /// dropped (KIWOOM-RT-23).
    fn get(&self, id: u16) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| *key == id)
            .and_then(|(_, value)| value.as_str())
            .map(|text| text.trim_start_matches(' '))
    }
}

/// Whether hoga reads the field with this ID (KIWOOM-RT-21, KIWOOM-RT-22, KIWOOM-RT-63). The
/// account number, `9201`, is not among them.
const fn wanted(id: u16) -> bool {
    matches!(
        id,
        10..=15 | 20 | 41..=80 | 121 | 125 | 9081
            | 900..=902 | 904..=908 | 913..=915 | 9001 | 9203
    )
}

impl<'de: 'a, 'a> Deserialize<'de> for Values<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ValuesVisitor<'a>(std::marker::PhantomData<&'a ()>);

        impl<'de: 'a, 'a> Visitor<'de> for ValuesVisitor<'a> {
            type Value = Values<'a>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object of realtime values")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Values<'a>, A::Error> {
                let mut kept = Vec::with_capacity(48);
                while let Some(key) = map.next_key::<Text<'_>>()? {
                    let id = key.as_str().and_then(|key| key.parse::<u16>().ok());
                    match id {
                        Some(id) if wanted(id) => kept.push((id, map.next_value::<Text<'a>>()?)),
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(Values(kept))
            }
        }

        deserializer.deserialize_map(ValuesVisitor(std::marker::PhantomData))
    }
}

/// Whether the text begins with a digit, which rules out a second sign and blanks.
fn starts_with_digit(text: &str) -> bool {
    text.bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_digit())
}

/// A value without a sign.
fn plain<T: FromStr>(text: Option<&str>) -> Option<T> {
    text.filter(|text| starts_with_digit(text))?.parse().ok()
}

/// A value whose sign is part of it. A leading `+` is dropped and a leading `-` is kept.
fn signed<T: FromStr>(text: Option<&str>) -> Option<T> {
    let text = text?;
    let text = text.strip_prefix('+').unwrap_or(text);
    starts_with_digit(text.strip_prefix('-').unwrap_or(text))
        .then(|| text.parse().ok())
        .flatten()
}

/// A price. Its direction prefix is not part of the value, so one is dropped (KIWOOM-QUOTE-12).
fn price(text: Option<&str>) -> Option<Price> {
    let text = text?;
    plain(Some(text.strip_prefix(['+', '-']).unwrap_or(text)))
}

/// An amount Kiwoom reports in millions of won. The digits are extended instead of
/// multiplied, so nothing can overflow unnoticed.
fn millions(text: Option<&str>) -> Option<Amount> {
    let text = text.filter(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))?;
    format!("{text}000000").parse().ok()
}

/// Reads a trade entry (KIWOOM-RT-21). `today` is the Korean date on which it arrived.
pub(crate) fn trade(
    values: &Values<'_>,
    symbol: Symbol,
    source: QuoteSource,
    today: Date,
) -> Option<Trade> {
    let venue = match values.get(9081)? {
        "KRX" => Venue::Krx,
        "NXT" => Venue::Nxt,
        _ => return None,
    };
    let traded = values.get(15)?;
    let (side, quantity) = match traded.as_bytes().first()? {
        b'+' => (Some(Side::Buy), traded.get(1..)),
        b'-' => (Some(Side::Sell), traded.get(1..)),
        _ => (None, Some(traded)),
    };
    let trade = Trade::new(
        symbol,
        source,
        kst::at(today, values.get(20)?)?,
        price(values.get(10))?,
        plain::<Quantity>(quantity)?,
    )
    .with_change(signed(values.get(11))?)
    .with_change_rate(signed(values.get(12))?)
    .with_volume(plain(values.get(13))?)
    .with_turnover(millions(values.get(14))?)
    .with_venue(venue);
    Some(match side {
        Some(side) => trade.with_side(side),
        None => trade,
    })
}

/// Reads an order book entry (KIWOOM-RT-22).
pub(crate) fn order_book(
    values: &Values<'_>,
    symbol: Symbol,
    source: QuoteSource,
) -> Option<OrderBook> {
    Some(
        OrderBook::new(
            symbol,
            source,
            levels(values, 41, 61)?,
            levels(values, 51, 71)?,
        )
        .with_totals(plain(values.get(121))?, plain(values.get(125))?),
    )
}

/// The levels of one side, whose prices start at the ID `prices` and quantities at
/// `quantities`. A level with a price of 0 has no order and is left out (KIWOOM-BOOK-12).
fn levels(values: &Values<'_>, prices: u16, quantities: u16) -> Option<Vec<Level>> {
    let mut levels = Vec::with_capacity(usize::from(LEVELS));
    for level in 0..LEVELS {
        let price = price(values.get(prices.checked_add(level)?))?;
        let quantity = plain(values.get(quantities.checked_add(level)?))?;
        if price != Price::ZERO {
            levels.push(Level::new(price, quantity));
        }
    }
    Some(levels)
}

/// Reads an order update entry (KIWOOM-RT-63 to 65). `today` is the Korean date on which it
/// arrived.
pub(crate) fn order_update(values: &Values<'_>, today: Date) -> Option<OrderUpdate> {
    let number = |id| values.get(id).filter(|text| is_number(text));
    let what = values.get(905)?;
    let kind = if what.contains("정정") {
        OrderKind::Amend
    } else if what.contains("취소") {
        OrderKind::Cancel
    } else if what.contains("매수") || what.contains("매도") {
        OrderKind::New
    } else {
        return None;
    };
    let side = match values.get(907)? {
        "1" => Side::Sell,
        "2" => Side::Buy,
        _ => return None,
    };
    let order_quantity: Quantity = plain(values.get(900))?;
    // A market order has no price, and neither has a cancel.
    let ordered = price(values.get(901))?;
    let ordered = (ordered != Price::ZERO && values.get(906) != Some("시장가")).then_some(ordered);
    let event = match values.get(913)? {
        "접수" => OrderEvent::Accepted {
            quantity: order_quantity,
            price: ordered,
        },
        "확인" => OrderEvent::Confirmed {
            quantity: order_quantity,
            price: ordered,
        },
        "체결" => OrderEvent::Filled {
            quantity: plain(values.get(915))?,
            price: price(values.get(914)).filter(|price| *price != Price::ZERO)?,
        },
        "거부" => OrderEvent::Rejected,
        _ => return None,
    };
    let original = number(904)?;
    Some(
        OrderUpdate::new(
            number(9203)?.to_owned(),
            original
                .bytes()
                .any(|byte| byte != b'0')
                .then(|| original.to_owned()),
            kind,
            Symbol::kr(values.get(9001)?).ok()?,
            side,
            order_quantity,
            event,
        )
        .with_time(kst::at(today, values.get(908)?)?)
        .with_open_quantity(plain(values.get(902))?),
    )
}
