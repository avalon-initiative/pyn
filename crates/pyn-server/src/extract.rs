//! Path and query extractors. One that does not parse is answered with the usual error body, naming what was wrong.
#![allow(clippy::disallowed_types)]

use axum::extract::FromRequestParts;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use pyn_core::PynError;

use crate::ApiError;

/// A request axum could not extract: its status and what was wrong.
#[derive(Debug)]
pub(crate) struct Rejected {
    pub(crate) status: StatusCode,
    pub(crate) message: String,
}

impl Rejected {
    pub(crate) fn new(status: StatusCode, message: String) -> Self {
        Self { status, message }
    }
}

/// Keeps axum's status with an `invalid_request` body; a server fault is reported as any other internal error.
impl IntoResponse for Rejected {
    fn into_response(self) -> Response {
        let error = if self.status.is_server_error() {
            PynError::Storage(self.message)
        } else {
            PynError::InvalidRequest(self.message)
        };
        let mut res = ApiError(error).into_response();
        *res.status_mut() = self.status;
        res
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Query<T>(pub(crate) T);

impl<T, S> FromRequestParts<S> for Query<T>
where
    axum::extract::Query<T>: FromRequestParts<S, Rejection = QueryRejection>,
    S: Send + Sync,
{
    type Rejection = Rejected;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match axum::extract::Query::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Query(value)) => Ok(Self(value)),
            Err(r) => Err(Rejected::new(r.status(), r.body_text())),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Path<T>(pub(crate) T);

impl<T, S> FromRequestParts<S> for Path<T>
where
    axum::extract::Path<T>: FromRequestParts<S, Rejection = PathRejection>,
    S: Send + Sync,
{
    type Rejection = Rejected;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match axum::extract::Path::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Path(value)) => Ok(Self(value)),
            Err(r) => Err(Rejected::new(r.status(), r.body_text())),
        }
    }
}
