//! 주문, 정정, 취소 (`docs/spec/kis-order.md`).

use hoga_core::broker::ErrorExt;
use hoga_core::jiff::Timestamp;
use hoga_core::{
    AccountId, Error, ErrorKind, Market, OrdersAllowed, Price, Quantity, Result, Routing, Symbol,
    Venue,
};
use serde::{Deserialize, Serialize};

use crate::client::Kis;
use crate::environment::Site;
use crate::http::{Mutation, Request};
use crate::portfolio::split;

mod history;

pub use history::{OrderKind, OrderRecord};

const PLACE_PATH: &str = "/uapi/domestic-stock/v1/trading/order-cash";
const REVISE_PATH: &str = "/uapi/domestic-stock/v1/trading/order-rvsecncl";

/// 주문의 방향.
///
/// 매수와 매도뿐이며 늘어나지 않는다 (KIS-ORDER-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// 매수.
    Buy,
    /// 매도.
    Sell,
}

/// 주문 유형.
///
/// 지정가는 가격을 반드시 가지고 시장가는 가격을 가질 수 없다 (KIS-ORDER-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OrderType {
    /// 지정가. 이 가격이나 그보다 유리한 가격에만 체결된다.
    Limit(Price),
    /// 시장가. 가격을 정하지 않고 지금 체결되는 가격에 낸다.
    Market,
}

/// 보낼 주문.
///
/// [`Order::buy`]나 [`Order::sell`]로 시작해 [`OrderBuilder::limit`]이나
/// [`OrderBuilder::market`]으로 끝낸다. 만들 때 검사를 마치므로, 이 값이 있으면 수량과
/// 가격은 규칙에 맞는다.
///
/// ```
/// use hoga_kis::{Order, OrderType, Price, Quantity, Routing, Side, Symbol, Venue};
///
/// # fn main() -> hoga_kis::Result<()> {
/// let samsung = Symbol::kr("005930")?;
/// let order = Order::buy(samsung, Quantity::from(10_u32)).limit(Price::from(70_000_u32))?;
///
/// assert_eq!(order.side(), Side::Buy);
/// assert_eq!(order.order_type(), OrderType::Limit(Price::from(70_000_u32)));
/// // 따로 고르지 않으면 한국거래소로 간다.
/// assert_eq!(order.routing(), Routing::Venue(Venue::Krx));
///
/// let anywhere = Order::sell(samsung, Quantity::from(10_u32)).market()?.smart();
/// assert_eq!(anywhere.routing(), Routing::Smart);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    symbol: Symbol,
    side: Side,
    quantity: Quantity,
    order_type: OrderType,
    routing: Routing,
}

impl Order {
    /// 매수 주문을 만들기 시작한다.
    pub const fn buy(symbol: Symbol, quantity: Quantity) -> OrderBuilder {
        OrderBuilder {
            symbol,
            side: Side::Buy,
            quantity,
        }
    }

    /// 매도 주문을 만들기 시작한다.
    pub const fn sell(symbol: Symbol, quantity: Quantity) -> OrderBuilder {
        OrderBuilder {
            symbol,
            side: Side::Sell,
            quantity,
        }
    }

    /// 특정 거래소로 보낸다. 고르지 않으면 한국거래소다 (ADR-0004).
    #[must_use]
    pub const fn on(mut self, venue: Venue) -> Self {
        self.routing = Routing::Venue(venue);
        self
    }

    /// 증권사의 자동주문전송(SOR)에 맡긴다. 어느 거래소에서 체결될지는 증권사가 정한다.
    #[must_use]
    pub const fn smart(mut self) -> Self {
        self.routing = Routing::Smart;
        self
    }

    /// 종목.
    #[must_use]
    pub const fn symbol(&self) -> Symbol {
        self.symbol
    }

    /// 매수인지 매도인지.
    #[must_use]
    pub const fn side(&self) -> Side {
        self.side
    }

    /// 수량. 1 이상의 정수다.
    #[must_use]
    pub const fn quantity(&self) -> Quantity {
        self.quantity
    }

    /// 주문 유형.
    #[must_use]
    pub const fn order_type(&self) -> OrderType {
        self.order_type
    }

    /// 어디로 보낼지.
    #[must_use]
    pub const fn routing(&self) -> Routing {
        self.routing
    }
}

/// 주문 유형을 아직 고르지 않은 주문.
///
/// 이것은 주문이 아니다. 주문 유형을 고르지 않은 채 보내는 코드는 컴파일되지 않는다
/// (KIS-ORDER-1).
///
/// ```compile_fail
/// use hoga_kis::{AccountId, Kis, Order, Paper, Quantity, Symbol};
///
/// async fn example(kis: &Kis<Paper>, account: &AccountId, symbol: Symbol) {
///     let unfinished = Order::buy(symbol, Quantity::from(1_u32));
///     let _ = kis.place(account, &unfinished).await;
/// }
/// ```
#[derive(Debug, Clone)]
#[must_use = "limit이나 market으로 끝내야 주문이 됩니다"]
pub struct OrderBuilder {
    symbol: Symbol,
    side: Side,
    quantity: Quantity,
}

impl OrderBuilder {
    /// 지정가 주문으로 끝낸다.
    ///
    /// 호가 단위와 상·하한가는 검사하지 않는다. 어긋나면 증권사가 거부한다.
    ///
    /// # Errors
    ///
    /// 수량이 1 이상의 정수가 아니거나 가격이 0이면 [`ErrorKind::InvalidRequest`].
    pub fn limit(self, price: Price) -> Result<Order> {
        positive(price)?;
        self.finish(OrderType::Limit(price))
    }

    /// 시장가 주문으로 끝낸다.
    ///
    /// # Errors
    ///
    /// 수량이 1 이상의 정수가 아니면 [`ErrorKind::InvalidRequest`].
    pub fn market(self) -> Result<Order> {
        self.finish(OrderType::Market)
    }

    fn finish(self, order_type: OrderType) -> Result<Order> {
        let quantity = self.quantity.as_decimal();
        if quantity.is_zero() || !quantity.fract().is_zero() {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "주문 수량은 1 이상의 정수여야 합니다",
            ));
        }
        Ok(Order {
            symbol: self.symbol,
            side: self.side,
            quantity: self.quantity,
            order_type,
            routing: Routing::default(),
        })
    }
}

/// 접수된 주문을 가리키는 값.
///
/// 정정과 취소에 필요한 것을 모두 담는다. 계좌, 주문 지점 번호, 주문번호, 라우팅이다.
/// [`Kis::place`]와 [`Kis::amend`]가 돌려주고, [`Kis::orders`]의 결과에도 들어 있다.
/// 프로그램을 다시 시작한 뒤에도 쓰려면 조각을 저장해 두었다가 [`OrderRef::new`]로
/// 되살린다.
///
/// ```
/// use hoga_kis::{AccountId, OrderRef, Routing};
///
/// # fn main() -> hoga_kis::Result<()> {
/// let account = AccountId::new("12345678-01")?;
/// let order = OrderRef::new(account, "00950", "0000012345", Routing::default())?;
///
/// assert_eq!(order.number(), "0000012345");
/// // 계좌번호는 뒤 네 자리만 출력된다.
/// assert!(format!("{order:?}").contains("****7801"));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OrderRef {
    account: AccountId,
    branch: Box<str>,
    number: Box<str>,
    routing: Routing,
}

impl OrderRef {
    /// 저장해 둔 조각으로 되살린다.
    ///
    /// # Errors
    ///
    /// 계좌번호가 숫자 10자가 아니거나, 두 번호가 숫자 1자 이상 20자 이하가 아니면
    /// [`ErrorKind::InvalidRequest`]. 메시지에 받은 값은 들어가지 않는다.
    pub fn new(account: AccountId, branch: &str, number: &str, routing: Routing) -> Result<Self> {
        split(&account)?;
        if !is_number(branch) || !is_number(number) {
            return Err(Error::new(
                ErrorKind::InvalidRequest,
                "주문 지점 번호와 주문번호는 숫자 1자 이상 20자 이하여야 합니다",
            ));
        }
        Ok(Self {
            account,
            branch: branch.into(),
            number: number.into(),
            routing,
        })
    }

    /// 주문을 낸 계좌.
    #[must_use]
    pub const fn account(&self) -> &AccountId {
        &self.account
    }

    /// 주문 지점 번호. 주문번호와 함께 주문을 가리킨다.
    #[must_use]
    pub fn branch(&self) -> &str {
        &self.branch
    }

    /// 주문번호. 증권사가 준 표기 그대로이며 앞이 0으로 채워져 있다.
    #[must_use]
    pub fn number(&self) -> &str {
        &self.number
    }

    /// 주문이 접수된 곳. 정정과 취소는 이곳으로 보낸다.
    #[must_use]
    pub const fn routing(&self) -> Routing {
        self.routing
    }
}

impl<M: OrdersAllowed> Kis<M> {
    /// 주문을 낸다.
    ///
    /// 성공은 접수를 뜻하며 체결이 아니다. 시장가 주문도 마찬가지다. 체결은
    /// [`Kis::orders`]로 확인한다.
    ///
    /// 주문은 한 번만 보내고 어떤 경우에도 다시 보내지 않는다. 오류가 나면
    /// [`Error::order_definitely_not_placed`]로 주문이 접수되지 않은 것이 확실한지 묻는다.
    /// 거짓이면 접수됐을 수도 있으니, 다시 주문하기 전에 [`Kis::find_orders`]로 확인한다.
    ///
    /// ```no_run
    /// use hoga_kis::{AccountId, ErrorKind, Kis, Order, Price, Quantity, Symbol};
    ///
    /// # async fn example() -> hoga_kis::Result<()> {
    /// let kis = Kis::builder()
    ///     .credentials_from_env()?
    ///     .token_cache_dir(".hoga")?
    ///     .build()
    ///     .await?;
    /// let account = AccountId::new("12345678-01")?;
    /// let samsung = Symbol::kr("005930")?;
    ///
    /// let order = Order::buy(samsung, Quantity::from(1_u32)).limit(Price::from(70_000_u32))?;
    /// match kis.place(&account, &order).await {
    ///     Ok(placed) => println!("접수: {}", placed.number()),
    ///     Err(error) if error.order_definitely_not_placed() => println!("접수되지 않음: {error}"),
    ///     Err(error) => {
    ///         // 접수됐을 수 있다. 다시 주문하기 전에 주문 내역에서 찾아본다.
    ///         let since = error.order_sent_at().unwrap_or_else(hoga_kis::jiff::Timestamp::now);
    ///         let candidates = kis.find_orders(&account, &order, since).await?;
    ///         println!("결과를 모름. 같은 조건의 주문 {}건이 있음", candidates.len());
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// 주문 권한이 없는 클라이언트로는 부를 수 없다 (KIS-ORDER-10).
    ///
    /// ```compile_fail
    /// use hoga_kis::{AccountId, Kis, LiveReadOnly, Order};
    ///
    /// async fn example(kis: &Kis<LiveReadOnly>, account: &AccountId, order: &Order) {
    ///     let _ = kis.place(account, order).await;
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`]: 계좌번호가 숫자 10자가 아니다. 요청은 나가지
    ///   않는다.
    /// - [`ErrorKind::Unsupported`]: 한국 시장의 종목이 아니거나 이 버전이 모르는
    ///   라우팅이다. 요청은 나가지 않는다.
    /// - [`ErrorKind::OrderRejected`]: 증권사가 주문을 거부했다. 사유는
    ///   [`Error::broker`]에 있다.
    /// - [`ErrorKind::OrderOutcomeUnknown`]: 보냈으나 접수됐는지 모른다.
    /// - 그 밖에 요청이 실패한 이유. 호출 제한과 인증 실패도 다시 보내지 않는다.
    pub async fn place(&self, account: &AccountId, order: &Order) -> Result<OrderRef> {
        let request = place_request(Site::of::<M::Environment>(), account, order)
            .map_err(ErrorExt::order_not_placed)?;
        let accepted = self.mutate::<Accepted>(request).await?;
        accepted
            .value
            .order_ref(account, order.routing, accepted.sent_at)
    }

    /// 주문의 남은 수량 전부의 가격을 바꾼다.
    ///
    /// 증권사는 정정에 새 주문번호를 준다. 돌려받은 값이 그 주문을 가리키며, 다음 정정과
    /// 취소는 그 값으로 한다. 넘긴 값은 정정이 접수되면 더 쓸 수 없다.
    ///
    /// ```no_run
    /// use hoga_kis::{Kis, OrderRef, Paper, Price};
    ///
    /// # async fn example(kis: &Kis<Paper>, placed: OrderRef) -> hoga_kis::Result<()> {
    /// let amended = kis.amend(&placed, Price::from(70_100_u32)).await?;
    /// kis.cancel(&amended).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::InvalidRequest`]: 가격이 0이다. 요청은 나가지 않는다.
    /// - [`ErrorKind::OrderRejected`]: 증권사가 거부했다. 남은 수량이 없거나(모두
    ///   체결됨, 취소됨, 이미 정정됨) 가격이 원주문과 같은 경우가 그렇다.
    /// - [`ErrorKind::OrderOutcomeUnknown`]: 보냈으나 접수됐는지 모른다. 접수됐다면
    ///   [`Kis::orders`]에 [`original`](OrderRecord::original)이 이 주문의 번호인 정정의
    ///   줄이 있다.
    /// - 그 밖은 [`Kis::place`]와 같다.
    pub async fn amend(&self, order: &OrderRef, price: Price) -> Result<OrderRef> {
        let request = positive(price)
            .and_then(|()| {
                let site = Site::of::<M::Environment>();
                revise_request(site, order, Revision::Amend(price))
            })
            .map_err(ErrorExt::order_not_placed)?;
        let accepted = self.mutate::<Accepted>(request).await?;
        accepted
            .value
            .order_ref(&order.account, order.routing, accepted.sent_at)
    }

    /// 주문의 남은 수량 전부를 취소한다.
    ///
    /// # Errors
    ///
    /// - [`ErrorKind::OrderRejected`]: 증권사가 거부했다. 남은 수량이 없는 경우(모두
    ///   체결됨, 이미 취소됨, 정정되어 번호가 바뀜)가 그렇다.
    /// - [`ErrorKind::OrderOutcomeUnknown`]: 보냈으나 접수됐는지 모른다. 접수됐다면
    ///   [`Kis::orders`]에 [`original`](OrderRecord::original)이 이 주문의 번호인 취소의
    ///   줄이 있다.
    /// - 그 밖은 [`Kis::place`]와 같다.
    pub async fn cancel(&self, order: &OrderRef) -> Result<()> {
        let request = revise_request(Site::of::<M::Environment>(), order, Revision::Cancel)
            .map_err(ErrorExt::order_not_placed)?;
        // 취소가 받는 번호로는 할 수 있는 일이 없다. 접수됐다는 판정이면 충분하다
        // (KIS-ORDER-41, 43).
        self.mutate::<Ignored>(request).await?;
        Ok(())
    }
}

/// 가격이 0보다 큰지 (KIS-ORDER-3, 30).
fn positive(price: Price) -> Result<()> {
    if price.as_decimal().is_zero() {
        return Err(Error::new(
            ErrorKind::InvalidRequest,
            "지정가의 가격은 0보다 커야 합니다",
        ));
    }
    Ok(())
}

fn is_number(text: &str) -> bool {
    (1..=20).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

const fn place_tr_id(site: Site, side: Side) -> &'static str {
    match (site, side) {
        (Site::Paper, Side::Buy) => "VTTC0012U",
        (Site::Paper, Side::Sell) => "VTTC0011U",
        (Site::Live, Side::Buy) => "TTTC0012U",
        (Site::Live, Side::Sell) => "TTTC0011U",
    }
}

const fn revise_tr_id(site: Site) -> &'static str {
    match site {
        Site::Paper => "VTTC0013U",
        Site::Live => "TTTC0013U",
    }
}

/// 라우팅을 한국투자증권의 거래소 구분 코드로 바꾼다.
fn venue_code(routing: Routing) -> Result<&'static str> {
    match routing {
        Routing::Venue(Venue::Krx) => Ok(KRX),
        Routing::Venue(Venue::Nxt) => Ok(NXT),
        Routing::Smart => Ok(SOR),
        // 거래소와 라우팅은 늘어날 수 있다. 모르는 값은 보내지 않는다.
        _ => Err(Error::new(
            ErrorKind::Unsupported,
            "이 버전의 hoga-kis가 모르는 라우팅입니다",
        )),
    }
}

const KRX: &str = "KRX";
const NXT: &str = "NXT";
const SOR: &str = "SOR";

/// 거래소 구분 코드를 라우팅으로 바꾼다. 모르는 코드는 `None`이다.
fn routing_of(code: &str) -> Option<Routing> {
    match code {
        KRX => Some(Routing::Venue(Venue::Krx)),
        NXT => Some(Routing::Venue(Venue::Nxt)),
        SOR => Some(Routing::Smart),
        _ => None,
    }
}

/// 주문 요청의 본문 (KIS-ORDER-12). 값은 모두 문자열로 보낸다.
#[derive(Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
struct PlaceBody<'a> {
    cano: &'a str,
    acnt_prdt_cd: &'a str,
    pdno: &'a str,
    ord_dvsn: &'static str,
    ord_qty: String,
    ord_unpr: String,
    excg_id_dvsn_cd: &'static str,
    sll_type: &'static str,
    cndt_pric: &'static str,
}

fn place_request(site: Site, account: &AccountId, order: &Order) -> Result<Request<Mutation>> {
    let (cano, acnt_prdt_cd) = split(account)?;
    match order.symbol.market() {
        Market::Kr => {}
        _ => {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "한국 시장의 종목만 주문할 수 있습니다",
            ));
        }
    }
    let (ord_dvsn, ord_unpr) = match order.order_type {
        OrderType::Limit(price) => (LIMIT, price.to_string()),
        OrderType::Market => (MARKET, ZERO.to_owned()),
    };
    let body = PlaceBody {
        cano,
        acnt_prdt_cd,
        pdno: order.symbol.code(),
        ord_dvsn,
        ord_qty: order.quantity.to_string(),
        ord_unpr,
        excg_id_dvsn_cd: venue_code(order.routing)?,
        sll_type: "",
        cndt_pric: "",
    };
    Request::post(PLACE_PATH, place_tr_id(site, order.side), &body)
}

const LIMIT: &str = "00";
const MARKET: &str = "01";
const ZERO: &str = "0";

/// 접수된 주문에 하려는 일.
#[derive(Clone, Copy)]
enum Revision {
    /// 남은 수량 전부의 가격을 바꾼다.
    Amend(Price),
    /// 남은 수량 전부를 취소한다.
    Cancel,
}

/// 정정과 취소 요청의 본문 (KIS-ORDER-31).
#[derive(Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
struct ReviseBody<'a> {
    cano: &'a str,
    acnt_prdt_cd: &'a str,
    krx_fwdg_ord_orgno: &'a str,
    orgn_odno: &'a str,
    ord_dvsn: &'static str,
    rvse_cncl_dvsn_cd: &'static str,
    ord_qty: &'static str,
    ord_unpr: String,
    qty_all_ord_yn: &'static str,
    excg_id_dvsn_cd: &'static str,
}

fn revise_request(site: Site, order: &OrderRef, revision: Revision) -> Result<Request<Mutation>> {
    let (cano, acnt_prdt_cd) = split(&order.account)?;
    let (rvse_cncl_dvsn_cd, ord_unpr) = match revision {
        Revision::Amend(price) => ("01", price.to_string()),
        Revision::Cancel => ("02", ZERO.to_owned()),
    };
    let body = ReviseBody {
        cano,
        acnt_prdt_cd,
        krx_fwdg_ord_orgno: &order.branch,
        orgn_odno: &order.number,
        ord_dvsn: LIMIT,
        rvse_cncl_dvsn_cd,
        // 수량 0과 `Y`는 남은 수량 전부를 뜻한다.
        ord_qty: ZERO,
        ord_unpr,
        qty_all_ord_yn: "Y",
        excg_id_dvsn_cd: venue_code(order.routing)?,
    };
    Request::post(REVISE_PATH, revise_tr_id(site), &body)
}

/// 접수 응답. 모양이 달라도 해석에는 실패하지 않고, 번호가 없으면 그때 알린다.
#[derive(Deserialize)]
struct Accepted {
    output: Option<serde_json::Value>,
}

impl Accepted {
    /// 접수된 주문을 가리키는 값 (KIS-ORDER-14, 15).
    fn order_ref(
        &self,
        account: &AccountId,
        routing: Routing,
        sent_at: Option<Timestamp>,
    ) -> Result<OrderRef> {
        let number = |name: &str| {
            self.output
                .as_ref()
                .and_then(|output| output.get(name))
                .and_then(serde_json::Value::as_str)
                .filter(|text| is_number(text))
        };
        match (number("KRX_FWDG_ORD_ORGNO"), number("ODNO")) {
            (Some(branch), Some(number)) => Ok(OrderRef {
                account: account.clone(),
                branch: branch.into(),
                number: number.into(),
                routing,
            }),
            // 접수는 됐다. 접수되지 않았다는 표시를 붙이지 않는다 (ADR-0007).
            _ => {
                let error = Error::new(
                    ErrorKind::OrderOutcomeUnknown,
                    "주문은 접수됐으나 응답에서 주문번호를 읽지 못했습니다. 주문 내역으로 확인하세요",
                );
                Err(match sent_at {
                    Some(at) => error.with_order_sent_at(at),
                    None => error,
                })
            }
        }
    }
}

/// 내용을 읽지 않는 응답.
#[derive(Deserialize)]
struct Ignored {}

#[cfg(test)]
mod tests;
