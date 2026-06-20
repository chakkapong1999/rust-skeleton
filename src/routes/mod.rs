//! Router assembly.
//!
//! Builds the full [`Router`] from route groups and global Tower layers.
//! Route groups:
//! - **public**: health/readiness, metrics, and auth (register/login).
//! - **protected**: requires a valid JWT (guarded by the `AuthUser` extractor
//!   inside each handler).
//! - **service**: requires a valid `x-api-key` header (guarded by the
//!   `api_key` middleware layer).
//!
//! Global layers are applied outermost-first: request-id is set before tracing
//! so the id appears in spans; CORS, timeout, and compression wrap the rest.

pub mod auth;
pub mod health;
pub mod metrics;

use std::time::Duration;

use axum::routing::{get, post};
use axum::Router;
use tower_http::compression::CompressionLayer;
use tower_http::cors::CorsLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::timeout::TimeoutLayer;

use crate::error::AppError;
use crate::middleware::api_key::require_api_key;
use crate::middleware::body_logging::log_bodies;
use crate::middleware::request_id::trace_layer;
use crate::state::AppState;

/// Fallback for unmatched routes: a standard `NF404` envelope.
async fn not_found() -> AppError {
    AppError::NotFound("route not found".to_string())
}

/// Assemble the complete application router.
pub fn router(state: AppState) -> Router {
    let request_timeout = Duration::from_secs(state.config.server.request_timeout_secs);

    // Public, unauthenticated routes.
    let public = Router::new()
        .route("/health", get(health::health))
        .route("/ready", get(health::ready))
        .route("/metrics", get(metrics::metrics))
        .route("/auth/register", post(auth::register))
        .route("/auth/login", post(auth::login));

    // JWT-protected routes (the `AuthUser` extractor enforces auth per handler).
    let protected = Router::new().route("/me", get(auth::me));

    // Service-to-service routes guarded by the api-key middleware layer.
    let service = Router::new()
        .route("/internal/ping", get(|| async { "pong" }))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_api_key,
        ));

    Router::new()
        .merge(public)
        .merge(protected)
        .merge(service)
        // Unknown routes return the standard envelope (NF404) rather than an
        // empty default 404.
        .fallback(not_found)
        // Innermost layer: sees the decompressed request body and the
        // pre-compression response body, so masked logging reflects real bytes.
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            log_bodies,
        ))
        .with_state(state)
        // Global layers (outermost first).
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(CompressionLayer::new())
        .layer(TimeoutLayer::with_status_code(
            axum::http::StatusCode::REQUEST_TIMEOUT,
            request_timeout,
        ))
        .layer(CorsLayer::permissive())
        .layer(trace_layer())
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
}
