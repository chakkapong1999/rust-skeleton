//! Service layer — reusable business logic shared across handlers and
//! middleware. Services are transport-agnostic and return [`AppError`] on
//! failure.
//!
//! [`AppError`]: crate::error::AppError

pub mod auth_service;
