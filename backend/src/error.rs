//! API errors rendered in the same `{"detail": ...}` shape the frontend expects.

use axum::Json;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::logging;

#[derive(Debug)]
pub enum ApiError {
    Status(StatusCode, String),
    NotAuthenticated,
    Validation(Vec<Value>),
    Internal(String),
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(status: StatusCode, detail: &str) -> Self {
        Self::Status(status, detail.to_string())
    }

    pub fn not_found(detail: &str) -> Self {
        Self::new(StatusCode::NOT_FOUND, detail)
    }

    pub fn invalid(loc: &[&str], kind: &str, msg: &str) -> Self {
        Self::Validation(vec![json!({"type": kind, "loc": loc, "msg": msg})])
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        Self::Internal(error.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            Self::Status(status, detail) => (status, Json(json!({"detail": detail}))).into_response(),
            Self::NotAuthenticated => (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, "Bearer")],
                Json(json!({"detail": "Not authenticated"})),
            )
                .into_response(),
            Self::Validation(errors) => {
                (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"detail": errors}))).into_response()
            }
            Self::Internal(error) => {
                logging::log("ERROR", "college_planner", "request failed", &[("error", error.into())]);
                (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
            }
        }
    }
}
