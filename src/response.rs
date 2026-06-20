//! Standard API response envelope.
//!
//! Every API response — success or error — serializes to a consistent shape:
//! ```json
//! {
//!   "status": { "code": "SU200", "message": "Success", "description": "" },
//!   "data": { } | [ ] | null
//! }
//! ```
//!
//! `code` is a two-letter category prefix followed by the HTTP status number:
//!
//! | Prefix | Meaning              | Examples        |
//! |--------|----------------------|-----------------|
//! | `SU`   | success (2xx)        | `SU200` `SU201` |
//! | `BR`   | bad request          | `BR400`         |
//! | `UN`   | unauthorized         | `UN401`         |
//! | `FB`   | forbidden            | `FB403`         |
//! | `NF`   | not found            | `NF404`         |
//! | `CF`   | conflict             | `CF409`         |
//! | `VA`   | validation error     | `VA422`         |
//! | `IE`   | internal error       | `IE500`         |
//!
//! Successes use [`ApiResponse`]; errors are produced by `AppError`'s
//! `IntoResponse` impl, which builds the same [`Envelope`].

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;

/// The `status` object of the envelope.
#[derive(Debug, Serialize)]
pub struct StatusInfo {
    pub code: String,
    pub message: String,
    pub description: String,
}

/// The full response envelope: a `status` plus typed `data`.
#[derive(Debug, Serialize)]
pub struct Envelope<T> {
    pub status: StatusInfo,
    pub data: T,
}

/// A successful API response carrying typed `data`, rendered as an [`Envelope`].
pub struct ApiResponse<T> {
    http: StatusCode,
    status: StatusInfo,
    data: T,
}

impl<T: Serialize> ApiResponse<T> {
    /// Build a response with an explicit status, code, and message.
    pub fn new(
        http: StatusCode,
        code: impl Into<String>,
        message: impl Into<String>,
        data: T,
    ) -> Self {
        Self {
            http,
            status: StatusInfo {
                code: code.into(),
                message: message.into(),
                description: String::new(),
            },
            data,
        }
    }

    /// `200 OK` with code `SU200`.
    pub fn ok(data: T) -> Self {
        Self::new(StatusCode::OK, "SU200", "Success", data)
    }

    /// `201 Created` with code `SU201`.
    pub fn created(data: T) -> Self {
        Self::new(StatusCode::CREATED, "SU201", "Created", data)
    }

    /// Set the human-readable description (builder style).
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.status.description = description.into();
        self
    }

    /// Override the message (builder style).
    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.status.message = message.into();
        self
    }
}

impl<T: Serialize> IntoResponse for ApiResponse<T> {
    fn into_response(self) -> Response {
        let body = Envelope {
            status: self.status,
            data: self.data,
        };
        (self.http, Json(body)).into_response()
    }
}
