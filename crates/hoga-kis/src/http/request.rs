//! 요청의 표현. 조회와 변경을 타입으로 구분한다 (KIS-HTTP-40).

use std::marker::PhantomData;

use hoga_core::{Error, ErrorKind, Result};
use serde::Serialize;

/// 조회 요청의 표시. 값이 없는 타입이다.
#[derive(Debug)]
pub(crate) enum Query {}

/// 변경 요청(주문, 정정, 취소)의 표시. 값이 없는 타입이다.
#[derive(Debug)]
pub(crate) enum Mutation {}

/// 요청 하나.
///
/// `K`는 [`Query`]이거나 [`Mutation`]이다. 재시도하는 경로는 `Request<Query>`만 받으므로
/// 변경 요청을 그 경로에 넘기는 코드는 컴파일되지 않는다.
#[derive(Debug)]
pub(crate) struct Request<K> {
    pub(super) parts: Parts,
    kind: PhantomData<fn() -> K>,
}

/// 조회와 변경에 공통인 내용.
#[derive(Debug, Clone)]
pub(super) struct Parts {
    pub(super) path: &'static str,
    pub(super) tr_id: &'static str,
    pub(super) payload: Payload,
}

#[derive(Debug, Clone)]
pub(super) enum Payload {
    /// `GET`의 쿼리 문자열로 보내는 파라미터.
    Query(Vec<(&'static str, String)>),
    /// `POST`의 본문으로 보내는 JSON.
    Body(Vec<u8>),
}

impl Request<Query> {
    /// `GET` 조회 요청을 만든다.
    pub(crate) fn get(path: &'static str, tr_id: &'static str) -> Self {
        Self {
            parts: Parts {
                path,
                tr_id,
                payload: Payload::Query(Vec::new()),
            },
            kind: PhantomData,
        }
    }

    /// 쿼리 파라미터를 더한다.
    #[must_use]
    pub(crate) fn param(mut self, name: &'static str, value: impl Into<String>) -> Self {
        match &mut self.parts.payload {
            Payload::Query(params) => params.push((name, value.into())),
            // 조회 요청은 `get`으로만 만들어지므로 본문을 가진 조회는 없다.
            Payload::Body(_) => {}
        }
        self
    }
}

impl Request<Mutation> {
    /// `POST` 변경 요청을 만든다. 파라미터는 JSON 본문으로 보낸다.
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
            .with_order_not_placed()
        })?;
        Ok(Self {
            parts: Parts {
                path,
                tr_id,
                payload: Payload::Body(body),
            },
            kind: PhantomData,
        })
    }
}
