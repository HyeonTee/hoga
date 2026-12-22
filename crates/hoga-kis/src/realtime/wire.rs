//! The messages of the realtime connection (KIS-RT-13, 20 to 23, 27, 28).
//!
//! Data messages carry no field names; a record is read by position. The positions come from
//! the official examples and were checked against the paper server (`docs/brokers/kis.md`).

use hoga_core::{Price, Quantity, QuoteSource, Symbol};
use serde::{Deserialize, Serialize};

use super::Trade;
use crate::kst;
use crate::order_book::{Level, OrderBook};

/// The fewest fields a trade record can have: the business date is at position 33.
const TRADE_FIELDS: usize = 34;
/// The fewest fields an order book record can have: the total bid quantity is at position 44.
const BOOK_FIELDS: usize = 45;
/// The number of levels on each side of an order book.
const LEVELS: usize = 10;

/// The `header.tr_id` of the keepalive message.
pub(crate) const PINGPONG: &str = "PINGPONG";

/// A data message split into its parts (KIS-RT-20).
pub(crate) struct Data<'a> {
    pub(crate) encrypted: bool,
    pub(crate) tr_id: &'a str,
    fields: Vec<&'a str>,
    width: usize,
}

impl<'a> Data<'a> {
    /// Splits a data message. Returns the `tr_id`, if it could be read, when the rest does not
    /// have the expected shape.
    pub(crate) fn parse(text: &'a str) -> Result<Self, Option<&'a str>> {
        let mut parts = text.splitn(4, '|');
        let flag = parts.next().ok_or(None)?;
        let tr_id = parts.next().ok_or(None)?;
        let count = parts.next().ok_or(Some(tr_id))?;
        let body = parts.next().ok_or(Some(tr_id))?;
        let count: usize = count.parse().map_err(|_| Some(tr_id))?;
        let fields: Vec<&str> = body.split('^').collect();
        if count == 0 || !fields.len().is_multiple_of(count) {
            return Err(Some(tr_id));
        }
        Ok(Self {
            encrypted: flag != "0",
            tr_id,
            width: fields.len() / count,
            fields,
        })
    }

    /// The records, each a slice of fields.
    pub(crate) fn records(&self) -> impl Iterator<Item = &[&'a str]> {
        self.fields.chunks_exact(self.width)
    }

    /// The number of records.
    pub(crate) fn len(&self) -> usize {
        self.fields.len() / self.width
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
}
