//! Symbols and venues (ADR-0004, `docs/spec/core-types.md`).

use std::fmt;

use serde::{Serialize, Serializer};

use crate::error::{Error, ErrorKind, Result};

/// The maximum length of a symbol code. Korean stocks use 6 characters and ETNs use 7.
const MAX_CODE_LEN: usize = 12;

/// The national market a symbol belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Market {
    /// Korea.
    Kr,
}

/// A symbol. It does not carry a venue.
///
/// A stock that trades on both KRX and NXT (Nextrade) is still one symbol. The venue is
/// chosen separately, with [`Venue`] and [`QuoteSource`], when querying or placing an order.
///
/// Only the format is checked. Whether the symbol actually exists can only be learned by
/// asking the broker.
///
/// ```
/// use hoga_core::{Market, Symbol};
///
/// let samsung = Symbol::kr("005930")?;
/// assert_eq!(samsung.code(), "005930");
/// assert_eq!(samsung.market(), Market::Kr);
/// assert_eq!(samsung.to_string(), "005930");
/// assert!(Symbol::kr("삼성전자").is_err());
/// # Ok::<(), hoga_core::Error>(())
/// ```
///
/// A symbol serializes as one string, the market code and the symbol code joined by a colon,
/// so that the same code in another market stays distinguishable (CORE-TYPE-8).
///
/// ```
/// use hoga_core::Symbol;
///
/// let json = serde_json::to_string(&Symbol::kr("005930")?).unwrap_or_default();
/// assert_eq!(json, r#""KR:005930""#);
/// # Ok::<(), hoga_core::Error>(())
/// ```
// The field order is the sort order. The code is padded with zeros, so comparing the byte
// arrays gives the same result as comparing the strings.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Symbol {
    market: Market,
    /// The first `len` bytes are the symbol code; the rest are zero.
    code: [u8; MAX_CODE_LEN],
    len: u8,
}

impl Symbol {
    /// Creates a symbol in the Korean market.
    ///
    /// The symbol code is stored exactly as given. It is not converted to a number, and
    /// leading zeros are kept.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorKind::InvalidRequest`] if the code is empty, is longer than 12
    /// characters, or contains a character other than an ASCII digit or an uppercase ASCII
    /// letter. The error message does not contain the input.
    pub fn kr(code: &str) -> Result<Self> {
        let bytes = code.as_bytes();
        let valid = !bytes.is_empty()
            && bytes
                .iter()
                .all(|byte| byte.is_ascii_digit() || byte.is_ascii_uppercase());
        let mut stored = [0_u8; MAX_CODE_LEN];
        let slot = stored.get_mut(..bytes.len()).filter(|_| valid);
        let (Some(slot), Ok(len)) = (slot, u8::try_from(bytes.len())) else {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "symbol code must be 1 to 12 characters, each a digit or an uppercase letter",
            ));
        };
        slot.copy_from_slice(bytes);
        Ok(Self {
            market: Market::Kr,
            len,
            code: stored,
        })
    }

    /// Returns the market the symbol belongs to.
    #[must_use]
    pub fn market(&self) -> Market {
        self.market
    }

    /// Returns the symbol code, for example `005930`.
    #[must_use]
    pub fn code(&self) -> &str {
        // Only ASCII was accepted on construction, so this is always a valid string.
        self.code
            .get(..usize::from(self.len))
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .unwrap_or_default()
    }
}

impl Serialize for Symbol {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let market = match self.market {
            Market::Kr => "KR",
        };
        serializer.collect_str(&format_args!("{market}:{}", self.code()))
    }
}

impl fmt::Display for Symbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl fmt::Debug for Symbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Symbol")
            .field("market", &self.market)
            .field("code", &self.code())
            .finish()
    }
}

/// A venue where orders are filled.
///
/// More venues may be added (CORE-TYPE-7). A `match` that lists every variant does not
/// compile, so it needs a `_` arm.
///
/// ```compile_fail
/// use hoga_core::Venue;
///
/// fn name(venue: Venue) -> &'static str {
///     match venue {
///         Venue::Krx => "KRX",
///         Venue::Nxt => "NXT",
///     }
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Venue {
    /// KRX.
    Krx,
    /// NXT (Nextrade), an alternative trading system (ATS).
    Nxt,
}

/// The quote source: which trades a quote covers.
///
/// This is a different type from order routing. It has no variant for smart order routing
/// (SOR). Consolidated data combines the trades of several venues, whereas SOR leaves the
/// choice of where to send an order to the broker.
///
/// ```
/// use hoga_core::{QuoteSource, Venue};
///
/// assert_eq!(QuoteSource::default(), QuoteSource::Venue(Venue::Krx));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum QuoteSource {
    /// Data from a single venue.
    Venue(Venue),
    /// Consolidated data from several venues. Volume and turnover are totals.
    Consolidated,
}

impl Serialize for QuoteSource {
    /// Serializes as one string: the venue's name, or `consolidated`.
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Venue(venue) => venue.serialize(serializer),
            Self::Consolidated => serializer.serialize_str("consolidated"),
        }
    }
}

impl Default for QuoteSource {
    /// KRX (ADR-0004).
    fn default() -> Self {
        Self::Venue(Venue::Krx)
    }
}

impl From<Venue> for QuoteSource {
    fn from(venue: Venue) -> Self {
        Self::Venue(venue)
    }
}

/// Where an order is sent (ADR-0004).
///
/// This is a different type from the quote source ([`QuoteSource`]). Neither converts into
/// the other.
///
/// ```
/// use hoga_core::{Routing, Venue};
///
/// assert_eq!(Routing::default(), Routing::Venue(Venue::Krx));
/// assert_eq!(Routing::from(Venue::Nxt), Routing::Venue(Venue::Nxt));
/// ```
///
/// Code that uses a consolidated quote source as an order's routing does not compile
/// (CORE-TYPE-52).
///
/// ```compile_fail
/// use hoga_core::{QuoteSource, Routing};
///
/// let routing: Routing = QuoteSource::Consolidated.into();
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Routing {
    /// Send the order to a specific venue.
    Venue(Venue),
    /// Leave it to the broker's smart order routing (SOR). The broker decides which venue
    /// the order goes to.
    Smart,
}

impl Serialize for Routing {
    /// Serializes as one string: the venue's name, or `smart`.
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Venue(venue) => venue.serialize(serializer),
            Self::Smart => serializer.serialize_str("smart"),
        }
    }
}

impl Default for Routing {
    /// KRX (ADR-0004). Smart order routing must be requested explicitly.
    fn default() -> Self {
        Self::Venue(Venue::Krx)
    }
}

impl From<Venue> for Routing {
    fn from(venue: Venue) -> Self {
        Self::Venue(venue)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn core_type_8_a_symbol_serializes_as_market_and_code() {
        let samsung = Symbol::kr("005930").unwrap();
        let etn = Symbol::kr("Q500001").unwrap();

        assert_eq!(serde_json::to_string(&samsung).unwrap(), r#""KR:005930""#);
        assert_eq!(serde_json::to_string(&etn).unwrap(), r#""KR:Q500001""#);
    }

    #[test]
    fn core_type_9_venues_and_quote_sources_serialize_as_one_word() {
        let json = |source: QuoteSource| serde_json::to_string(&source).unwrap();

        assert_eq!(serde_json::to_string(&Venue::Krx).unwrap(), r#""krx""#);
        assert_eq!(serde_json::to_string(&Venue::Nxt).unwrap(), r#""nxt""#);
        assert_eq!(json(QuoteSource::Venue(Venue::Krx)), r#""krx""#);
        assert_eq!(json(QuoteSource::Venue(Venue::Nxt)), r#""nxt""#);
        assert_eq!(json(QuoteSource::Consolidated), r#""consolidated""#);
    }

    #[test]
    fn core_type_53_a_routing_serializes_as_one_word() {
        let json = |routing: Routing| serde_json::to_string(&routing).unwrap();

        assert_eq!(json(Routing::Venue(Venue::Krx)), r#""krx""#);
        assert_eq!(json(Routing::Venue(Venue::Nxt)), r#""nxt""#);
        assert_eq!(json(Routing::Smart), r#""smart""#);
    }

    #[test]
    fn core_type_50_routing_is_a_venue_or_the_brokers_choice() {
        assert_eq!(Routing::from(Venue::Nxt), Routing::Venue(Venue::Nxt));
        assert_ne!(Routing::Smart, Routing::Venue(Venue::Krx));
    }

    #[test]
    fn core_type_51_orders_go_to_krx_unless_told_otherwise() {
        assert_eq!(Routing::default(), Routing::Venue(Venue::Krx));
    }

    #[test]
    fn core_type_52_routing_is_a_small_plain_value() {
        fn assert_value<T: Copy + std::fmt::Debug + Eq + std::hash::Hash + Send + Sync>() {}
        assert_value::<Routing>();
        let routings: HashSet<_> = [Routing::Smart, Routing::default(), Routing::Smart]
            .into_iter()
            .collect();
        assert_eq!(routings.len(), 2);
    }

    #[test]
    fn core_type_1_ordinary_codes_are_accepted() {
        for code in ["005930", "0000J0", "Q500001", "A", "ABCDEFGHIJ12"] {
            assert_eq!(Symbol::kr(code).unwrap().code(), code);
        }
    }

    #[test]
    fn core_type_1_malformed_codes_are_rejected_without_echoing_them() {
        let malformed = [
            "",
            "ABCDEFGHIJ123",
            "005930 ",
            "00593o",
            "삼성전자",
            "005930\n",
            "00-5930",
            "../etc",
            "005930?x=1",
        ];

        for code in malformed {
            let error = Symbol::kr(code).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidRequest, "{code:?}");
            if !code.is_empty() {
                assert!(!error.to_string().contains(code), "{error}");
            }
        }
    }

    #[test]
    fn core_type_2_the_code_is_kept_as_given() {
        let symbol = Symbol::kr("000660").unwrap();

        assert_eq!(symbol.code(), "000660");
        assert_ne!(symbol, Symbol::kr("660").unwrap());
    }

    #[test]
    fn core_type_3_the_same_code_is_the_same_symbol() {
        let one = Symbol::kr("005930").unwrap();
        let two = Symbol::kr(&String::from("005930")).unwrap();
        let set: HashSet<_> = [one, two, Symbol::kr("000660").unwrap()].into();

        assert_eq!(one, two);
        assert_eq!(set.len(), 2);
    }

    #[test]
    fn core_type_3_symbols_order_by_their_codes() {
        let mut symbols = [
            Symbol::kr("035420").unwrap(),
            Symbol::kr("0000J0").unwrap(),
            Symbol::kr("005930").unwrap(),
            Symbol::kr("0059").unwrap(),
        ];

        symbols.sort();

        let codes: Vec<_> = symbols.iter().map(Symbol::code).collect();
        assert_eq!(codes, ["0000J0", "0059", "005930", "035420"]);
    }

    #[test]
    fn core_type_13_venues_can_be_map_keys() {
        let mut venues = std::collections::BTreeMap::new();
        venues.insert(Venue::Nxt, 2);
        venues.insert(Venue::Krx, 1);

        assert_eq!(
            venues.keys().copied().collect::<Vec<_>>(),
            [Venue::Krx, Venue::Nxt]
        );
    }

    #[test]
    fn core_type_4_display_is_the_code_and_debug_adds_the_market() {
        let symbol = Symbol::kr("005930").unwrap();

        assert_eq!(symbol.to_string(), "005930");
        assert_eq!(
            format!("{symbol:?}"),
            r#"Symbol { market: Kr, code: "005930" }"#
        );
    }

    #[test]
    fn core_type_5_symbol_is_copy_and_small() {
        fn assert_copy<T: Copy + Send + Sync>() {}

        assert_copy::<Symbol>();
        assert!(size_of::<Symbol>() <= 16);
    }

    #[test]
    fn core_type_10_the_venues_are_krx_and_nxt() {
        assert_ne!(Venue::Krx, Venue::Nxt);
        assert_eq!(format!("{:?} {:?}", Venue::Krx, Venue::Nxt), "Krx Nxt");
    }

    #[test]
    fn core_type_11_the_default_source_is_krx() {
        assert_eq!(QuoteSource::default(), QuoteSource::Venue(Venue::Krx));
        assert_eq!(
            QuoteSource::from(Venue::Nxt),
            QuoteSource::Venue(Venue::Nxt)
        );
        assert_ne!(QuoteSource::Consolidated, QuoteSource::default());
    }
}
