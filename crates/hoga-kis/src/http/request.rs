//! 요청의 표현. 조회와 변경을 타입으로 구분한다 (KIS-HTTP-40).

use hoga_core::broker::ErrorExt;
use hoga_core::{Error, ErrorKind, Result};
use serde::Serialize;

use super::RequestClass;

/// 요청의 종류. [`Query`]와 [`Mutation`]만 구현한다.
///
/// 종류마다 담는 내용, 우선순위, HTTP 메서드가 정해져 있다. 조회의 쿼리 파라미터를 변경
/// 요청에 붙이거나 그 반대로 하는 코드는 컴파일되지 않는다.
pub(crate) trait Kind {
    /// 요청에 담는 내용.
    type Payload: std::fmt::Debug + Send;
    /// 제한기와 기록에 쓰는 구분.
    const CLASS: RequestClass;
    /// HTTP 메서드의 이름.
    const METHOD: &'static str;
}

/// 조회 요청의 표시. 값이 없는 타입이다.
#[derive(Debug)]
pub(crate) enum Query {}

/// 변경 요청(주문, 정정, 취소)의 표시. 값이 없는 타입이다.
#[derive(Debug)]
pub(crate) enum Mutation {}

impl Kind for Query {
    type Payload = QueryPayload;
    const CLASS: RequestClass = RequestClass::Query;
    const METHOD: &'static str = "GET";
}

impl Kind for Mutation {
    /// `POST`의 본문으로 보내는 JSON.
    type Payload = Vec<u8>;
    const CLASS: RequestClass = RequestClass::Mutation;
    const METHOD: &'static str = "POST";
}

/// 조회 요청에 담는 내용.
#[derive(Debug, Default)]
pub(crate) struct QueryPayload {
    /// `GET`의 쿼리 문자열로 보내는 파라미터.
    pub(super) params: Vec<(&'static str, String)>,
    /// 연속 조회의 다음 쪽을 요청하는지 (KIS-HTTP-39).
    pub(super) next_page: bool,
}

/// 요청 하나.
///
/// `K`는 [`Query`]이거나 [`Mutation`]이다. 재시도하는 경로는 `Request<Query>`만 받으므로
/// 변경 요청을 그 경로에 넘기는 코드는 컴파일되지 않는다.
#[derive(Debug)]
pub(crate) struct Request<K: Kind> {
    pub(super) path: &'static str,
    pub(super) tr_id: &'static str,
    pub(super) payload: K::Payload,
}

impl Request<Query> {
    /// `GET` 조회 요청을 만든다.
    pub(crate) fn get(path: &'static str, tr_id: &'static str) -> Self {
        Self {
            path,
            tr_id,
            payload: QueryPayload::default(),
        }
    }

    /// 쿼리 파라미터를 더한다.
    #[must_use]
    pub(crate) fn param(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.payload.params.push((name, value.into()));
        self
    }

    /// 연속 조회의 다음 쪽을 요청한다 (KIS-HTTP-39).
    #[must_use]
    pub(crate) fn next_page(mut self) -> Self {
        self.payload.next_page = true;
        self
    }
}

impl Request<Mutation> {
    /// `POST` 변경 요청을 만든다. 파라미터는 JSON 본문으로 보낸다.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "주문 기능이 붙기 전이라 쓰는 곳이 테스트뿐이다")
    )]
    pub(crate) fn post(
        path: &'static str,
        tr_id: &'static str,
        body: &impl Serialize,
    ) -> Result<Self> {
        let body = serde_json::to_vec(body).map_err(|_| {
            Error::new(
                ErrorKind::InvalidRequest,
                "요청 본문을 JSON으로 바꿀 수 없습니다",
            )
            .order_not_placed()
        })?;
        Ok(Self {
            path,
            tr_id,
            payload: body,
        })
    }
}
