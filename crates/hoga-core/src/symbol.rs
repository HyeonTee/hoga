//! 종목과 거래소 (ADR-0004, `docs/spec/core-types.md`).

use std::fmt;

use crate::error::{Error, ErrorKind, Result};

/// 종목 코드의 최대 길이. 국내 주식은 6자, ETN은 7자다.
const MAX_CODE_LEN: usize = 12;

/// 종목이 속한 국가 단위의 시장.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Market {
    /// 한국.
    Kr,
}

/// 종목. 거래소를 담지 않는다.
///
/// 같은 주식이 한국거래소와 넥스트레이드 양쪽에서 거래되어도 종목은 하나다. 거래소는
/// 조회하거나 주문할 때 [`Venue`]와 [`QuoteSource`]로 따로 고른다.
///
/// 형식만 검사한다. 실제로 있는 종목인지는 증권사에 물어야 알 수 있다.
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
/// 직렬화는 아직 제공하지 않는다 (CORE-TYPE-6). 시장을 어떻게 적을지 정한 뒤에 더한다.
///
/// ```compile_fail
/// use hoga_core::Symbol;
///
/// fn serializable<T: serde::Serialize>() {}
///
/// serializable::<Symbol>();
/// ```
// 필드 순서가 정렬 순서다. 코드 뒤를 0으로 채우므로 바이트 배열의 비교가 문자열의
// 비교와 같다.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Symbol {
    market: Market,
    /// 앞의 `len`바이트가 종목 코드이고 나머지는 0이다.
    code: [u8; MAX_CODE_LEN],
    len: u8,
}

impl Symbol {
    /// 한국 시장의 종목을 만든다.
    ///
    /// 종목 코드는 받은 그대로 보관한다. 숫자로 바꾸지 않으며 앞의 0을 지우지 않는다.
    ///
    /// # Errors
    ///
    /// 코드가 비어 있거나 12자를 넘거나 ASCII 숫자와 영문 대문자가 아닌 문자를 포함하면
    /// [`ErrorKind::InvalidRequest`]. 오류 메시지에는 받은 값이 들어가지 않는다.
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
                "종목 코드는 1자 이상 12자 이하의 숫자와 영문 대문자여야 합니다",
            ));
        };
        slot.copy_from_slice(bytes);
        Ok(Self {
            market: Market::Kr,
            len,
            code: stored,
        })
    }

    /// 종목이 속한 시장.
    #[must_use]
    pub fn market(&self) -> Market {
        self.market
    }

    /// 종목 코드. 예: `005930`.
    #[must_use]
    pub fn code(&self) -> &str {
        // 만들 때 ASCII만 받았으므로 항상 유효한 문자열이다.
        self.code
            .get(..usize::from(self.len))
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .unwrap_or_default()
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

/// 주문이 체결되는 거래소.
///
/// 거래소는 늘어날 수 있다 (CORE-TYPE-7). 모든 값을 나열한 `match`는 컴파일되지 않으므로
/// `_` 가지를 둔다.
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Venue {
    /// 한국거래소.
    Krx,
    /// 넥스트레이드(대체거래소).
    Nxt,
}

/// 시세가 어느 범위의 거래를 담는지.
///
/// 주문의 라우팅과는 다른 타입이다. 여기에는 자동주문전송(SOR)에 해당하는 값이 없다.
/// 통합 시세는 여러 거래소의 거래를 합친 값이고, SOR은 주문을 어디로 보낼지 증권사에
/// 맡기는 것이다.
///
/// ```
/// use hoga_core::{QuoteSource, Venue};
///
/// assert_eq!(QuoteSource::default(), QuoteSource::Venue(Venue::Krx));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum QuoteSource {
    /// 한 거래소의 시세.
    Venue(Venue),
    /// 여러 거래소를 합친 시세. 거래량과 거래대금은 합계다.
    Consolidated,
}

impl Default for QuoteSource {
    /// 한국거래소 (ADR-0004).
    fn default() -> Self {
        Self::Venue(Venue::Krx)
    }
}

impl From<Venue> for QuoteSource {
    fn from(venue: Venue) -> Self {
        Self::Venue(venue)
    }
}

/// 주문을 어디로 보낼지 (ADR-0004).
///
/// 시세의 범위([`QuoteSource`])와는 다른 타입이다. 둘은 서로 바뀌지 않는다.
///
/// ```
/// use hoga_core::{Routing, Venue};
///
/// assert_eq!(Routing::default(), Routing::Venue(Venue::Krx));
/// assert_eq!(Routing::from(Venue::Nxt), Routing::Venue(Venue::Nxt));
/// ```
///
/// 통합 시세를 고른 값을 주문의 라우팅으로 쓰는 코드는 컴파일되지 않는다 (CORE-TYPE-52).
///
/// ```compile_fail
/// use hoga_core::{QuoteSource, Routing};
///
/// let routing: Routing = QuoteSource::Consolidated.into();
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Routing {
    /// 특정 거래소로 보낸다.
    Venue(Venue),
    /// 증권사의 자동주문전송(SOR)에 맡긴다. 어느 거래소로 갈지는 증권사가 정한다.
    Smart,
}

impl Default for Routing {
    /// 한국거래소 (ADR-0004). 자동주문전송은 명시해야 한다.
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
