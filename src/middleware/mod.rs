//! Cross-cutting middleware and extractors.
//!
//! - [`jwt`]: `AuthUser` extractor that validates a Bearer JWT, used to guard
//!   protected route groups.
//! - [`api_key`]: a function middleware that checks the `x-api-key` header for
//!   service-to-service routes.
//! - [`request_id`]: helpers for attaching a request id to each trace span.

pub mod api_key;
pub mod body_logging;
pub mod jwt;
pub mod request_id;
