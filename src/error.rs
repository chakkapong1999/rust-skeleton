//! Centralized application error type.
//!
//! Every fallible handler returns `Result<_, AppError>`. `AppError` implements
//! [`IntoResponse`], rendering the same [`Envelope`] shape used by successful
//! responses, with a prefixed status code (e.g. `UN401`, `VA422`) and
//! `data: null`.
//!
//! [`Envelope`]: crate::response::Envelope

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::Value;

use crate::response::{Envelope, StatusInfo};

pub type AppResult<T> = Result<T, AppError>;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("authentication required")]
    Unauthorized,

    #[error("access forbidden")]
    Forbidden,

    #[error("{0}")]
    NotFound(String),

    #[error("{0}")]
    BadRequest(String),

    #[error("resource already exists")]
    Conflict,

    /// Validation failure on request input.
    #[error(transparent)]
    Validation(#[from] validator::ValidationErrors),

    /// Database / persistence failure. Logged in detail, surfaced generically.
    #[error("database error")]
    Database(#[from] sqlx::Error),

    /// Any other unexpected internal failure.
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl AppError {
    /// HTTP status, prefixed envelope code, and short message for each variant.
    fn status_info(&self) -> (StatusCode, &'static str, &'static str) {
        match self {
            AppError::Unauthorized => (StatusCode::UNAUTHORIZED, "UN401", "Unauthorized"),
            AppError::Forbidden => (StatusCode::FORBIDDEN, "FB403", "Forbidden"),
            AppError::NotFound(_) => (StatusCode::NOT_FOUND, "NF404", "Not Found"),
            AppError::BadRequest(_) => (StatusCode::BAD_REQUEST, "BR400", "Bad Request"),
            AppError::Conflict => (StatusCode::CONFLICT, "CF409", "Conflict"),
            AppError::Validation(_) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "VA422",
                "Validation Error",
            ),
            AppError::Database(_) | AppError::Internal(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "IE500",
                "Internal Server Error",
            ),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code, message) = self.status_info();

        // Internal failures never leak details; client faults surface their message.
        let description = match self {
            AppError::Database(_) | AppError::Internal(_) => {
                "an internal error occurred".to_string()
            }
            ref other => other.to_string(),
        };

        // Log server-side faults with full detail; client faults at debug level.
        if status.is_server_error() {
            tracing::error!(error = ?self, %status, "request failed");
        } else {
            tracing::debug!(error = %self, %status, "request rejected");
        }

        let body = Envelope {
            status: StatusInfo {
                code: code.to_string(),
                message: message.to_string(),
                description,
            },
            data: Value::Null,
        };
        (status, Json(body)).into_response()
    }
}
