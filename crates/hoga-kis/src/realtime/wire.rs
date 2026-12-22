//! The messages of the realtime connection (KIS-RT-13, 20 to 23, 27, 28).
//!
//! Data messages carry no field names; a record is read by position. The positions come from
//! the official examples and were checked against the paper server (`docs/brokers/kis.md`).

use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockModeDecrypt, KeyIvInit};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hoga_core::jiff::civil::Date;
use hoga_core::{Price, Quantity, QuoteSource, Symbol};
use serde::{Deserialize, Serialize};

use super::{OrderEvent, OrderUpdate, Trade};
use crate::kst;
use crate::order::{OrderKind, Side};
use crate::order_book::{Level, OrderBook};

/// The fewest fields a trade record can have: the business date is at position 33.
const TRADE_FIELDS: usize = 34;
/// The fewest fields an order book record can have: the total bid quantity is at position 44.
const BOOK_FIELDS: usize = 45;
/// The number of levels on each side of an order book.
const LEVELS: usize = 10;

/// The `header.tr_id` of the keepalive message.
pub(crate) const PINGPONG: &str = "PINGPONG";

/// A data message split into its four parts (KIS-RT-20).
pub(crate) struct Frame<'a> {
    pub(crate) encrypted: bool,
    pub(crate) tr_id: &'a str,
    /// The number of records. Never 0.
    pub(crate) count: usize,
    /// The fields, or their encrypted form.
    pub(crate) body: &'a str,
}

impl<'a> Frame<'a> {
    /// Splits a data message. Returns the `tr_id`, if it could be read, when the rest does not
    /// have the expected shape.
    pub(crate) fn parse(text: &'a str) -> Result<Self, Option<&'a str>> {
        let mut parts = text.splitn(4, '|');
        let flag = parts.next().ok_or(None)?;
        let tr_id = parts.next().ok_or(None)?;
        let count = parts.next().ok_or(Some(tr_id))?;
        let body = parts.next().ok_or(Some(tr_id))?;
        let count: usize = count.parse().map_err(|_| Some(tr_id))?;
        if count == 0 {
            return Err(Some(tr_id));
        }
        Ok(Self {
            encrypted: flag != "0",
            tr_id,
            count,
            body,
        })
    }
}

/// The fields of a data message, divided evenly among its records.
pub(crate) struct Records<'a> {
    fields: Vec<&'a str>,
    width: usize,
}

impl<'a> Records<'a> {
    /// Divides the fields among `count` records. Returns `None` if they do not divide evenly.
    pub(crate) fn split(body: &'a str, count: usize) -> Option<Self> {
        let fields: Vec<&str> = body.split('^').collect();
        if count == 0 || !fields.len().is_multiple_of(count) {
            return None;
        }
        Some(Self {
            width: fields.len() / count,
            fields,
        })
    }

    /// The records, each a slice of fields.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &[&'a str]> {
        self.fields.chunks_exact(self.width)
    }
}

/// The key that the records of one subscription are encrypted with (KIS-RT-62). It is a
/// secret: it has no `Debug` output.
pub(crate) struct Cipher {
    key: [u8; 32],
    iv: [u8; 16],
}

impl Cipher {
    /// Decrypts the body of a data message: base64 of AES-256-CBC with PKCS#7 padding.
    pub(crate) fn decrypt(&self, body: &str) -> Option<String> {
        let mut bytes = BASE64.decode(body).ok()?;
        let length = cbc::Decryptor::<aes::Aes256>::new(&self.key.into(), &self.iv.into())
            .decrypt_padded::<Pkcs7>(&mut bytes)
            .ok()?
            .len();
        bytes.truncate(length);
        String::from_utf8(bytes).ok()
    }
}

/// The symbol code of a record: its first field.
pub(crate) fn code<'a>(record: &[&'a str]) -> Option<&'a str> {
    record.first().copied()
}

/// Reads a trade record (KIS-RT-21).
pub(crate) fn trade(record: &[&str], symbol: Symbol, source: QuoteSource) -> Option<Trade> {
    if record.len() < TRADE_FIELDS {
        return None;
    }
    let date = kst::date(record.get(33)?)?;
    Some(Trade {
        symbol,
        source,
        time: kst::timestamp(date, record.get(1)?)?,
        price: record.get(2)?.parse().ok()?,
        change: record.get(4)?.parse().ok()?,
        change_rate: record.get(5)?.parse().ok()?,
        quantity: record.get(12)?.parse().ok()?,
        volume: record.get(13)?.parse().ok()?,
        turnover: record.get(14)?.parse().ok()?,
    })
}

/// Reads an order book record (KIS-RT-22).
pub(crate) fn order_book(
    record: &[&str],
    symbol: Symbol,
    source: QuoteSource,
) -> Option<OrderBook> {
    if record.len() < BOOK_FIELDS {
        return None;
    }
    let side = |prices: usize, quantities: usize| -> Option<Vec<Level>> {
        let mut levels = Vec::with_capacity(LEVELS);
        for level in 0..LEVELS {
            let price: Price = record.get(prices.checked_add(level)?)?.parse().ok()?;
            let quantity: Quantity = record.get(quantities.checked_add(level)?)?.parse().ok()?;
            // A level with a price of 0 holds no order (KIS-BOOK-12).
            if !price.as_decimal().is_zero() {
                levels.push(Level { price, quantity });
            }
        }
        Some(levels)
    };
    Some(OrderBook {
        symbol,
        source,
        asks: side(3, 23)?,
        bids: side(13, 33)?,
        total_ask_quantity: record.get(43)?.parse().ok()?,
        total_bid_quantity: record.get(44)?.parse().ok()?,
    })
}

/// The fewest fields an order update can have: the order quantity is at position 16.
const UPDATE_FIELDS: usize = 17;

/// Reads an order update (KIS-RT-63 to 66). `today` is the date in Korean time when the record
/// arrived: the record carries a time of day and no date.
pub(crate) fn order_update(record: &[&str], today: Date) -> Option<OrderUpdate> {
    if record.len() < UPDATE_FIELDS {
        return None;
    }
    let number = |position: usize| -> Option<&str> {
        let text = *record.get(position)?;
        (!text.is_empty() && text.len() <= 20 && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then_some(text)
    };
    let side = match *record.get(4)? {
        "01" => Side::Sell,
        "02" => Side::Buy,
        _ => return None,
    };
    let kind = match *record.get(5)? {
        "0" => OrderKind::New,
        "1" => OrderKind::Amend,
        "2" => OrderKind::Cancel,
        _ => return None,
    };
    let quantity: Quantity = record.get(9)?.parse().ok()?;
    let price: Price = record.get(10)?.parse().ok()?;
    let priced = !price.as_decimal().is_zero();
    let event = match (*record.get(12)?, *record.get(13)?) {
        ("1", _) => OrderEvent::Rejected,
        // An acceptance carries a price of 0 for a market order and for a cancel.
        ("0", "1") => OrderEvent::Accepted {
            quantity,
            price: priced.then_some(price),
        },
        ("0", "2") if priced => OrderEvent::Filled { quantity, price },
        _ => return None,
    };
    let original = *record.get(3)?;
    Some(OrderUpdate {
        // KIS writes the account as 10 digits: the number and the product code.
        account: record
            .get(1)
            .filter(|text| kst::digits(text, 10))?
            .parse()
            .ok()?,
        branch: number(15)?.to_owned(),
        order_number: number(2)?.to_owned(),
        original: if original.is_empty() {
            None
        } else {
            Some(number(3)?.to_owned())
        },
        kind,
        symbol: Symbol::kr(record.get(8)?).ok()?,
        side,
        order_quantity: record.get(16)?.parse().ok()?,
        time: kst::timestamp(today, record.get(11)?)?,
        event,
    })
}

/// A subscription or unsubscription message (KIS-RT-13).
#[derive(Serialize)]
struct Request<'a> {
    header: RequestHeader<'a>,
    body: RequestBody<'a>,
}

#[derive(Serialize)]
struct RequestHeader<'a> {
    approval_key: &'a str,
    custtype: &'static str,
    tr_type: &'static str,
    #[serde(rename = "content-type")]
    content_type: &'static str,
}

#[derive(Serialize)]
struct RequestBody<'a> {
    input: RequestInput<'a>,
}

#[derive(Serialize)]
struct RequestInput<'a> {
    tr_id: &'a str,
    tr_key: &'a str,
}

/// Whether a message starts or stops a subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Subscribe,
    Unsubscribe,
}

/// Writes a subscription or unsubscription message. Returns `None` only if serialization
/// fails, which these plain strings cannot cause.
pub(crate) fn request(
    approval_key: &str,
    action: Action,
    tr_id: &str,
    tr_key: &str,
) -> Option<String> {
    serde_json::to_string(&Request {
        header: RequestHeader {
            approval_key,
            custtype: "P",
            tr_type: match action {
                Action::Subscribe => "1",
                Action::Unsubscribe => "2",
            },
            content_type: "utf-8",
        },
        body: RequestBody {
            input: RequestInput { tr_id, tr_key },
        },
    })
    .ok()
}

/// A control message (KIS-RT-28). Every part is optional so that an unexpected shape is not an
/// error here.
#[derive(Deserialize)]
pub(crate) struct Control {
    header: Option<ControlHeader>,
    body: Option<ControlBody>,
}

#[derive(Deserialize)]
struct ControlHeader {
    tr_id: Option<String>,
    tr_key: Option<String>,
}

/// Only the code is read. The message is not, because Korea Investment & Securities (KIS)
/// repeats the connection key in it (KIS-RT-7).
#[derive(Deserialize)]
struct ControlBody {
    msg_cd: Option<String>,
    output: Option<ControlOutput>,
}

/// The key of the records, sent with the answer to a subscription.
#[derive(Deserialize)]
struct ControlOutput {
    iv: Option<String>,
    key: Option<String>,
}

impl Control {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    pub(crate) fn tr_id(&self) -> Option<&str> {
        self.header.as_ref()?.tr_id.as_deref()
    }

    pub(crate) fn tr_key(&self) -> Option<&str> {
        self.header.as_ref()?.tr_key.as_deref()
    }

    pub(crate) fn code(&self) -> Option<&str> {
        self.body.as_ref()?.msg_cd.as_deref()
    }

    /// The key of the records: the characters of `key` and `iv`, used as bytes as they are.
    pub(crate) fn cipher(&self) -> Option<Cipher> {
        let output = self.body.as_ref()?.output.as_ref()?;
        Some(Cipher {
            key: output.key.as_deref()?.as_bytes().try_into().ok()?,
            iv: output.iv.as_deref()?.as_bytes().try_into().ok()?,
        })
    }
}
