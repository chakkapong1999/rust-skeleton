//! Crate root for the all-in-one service.
//!
//! Exposes the building blocks (`config`, `db`, `domain`, `middleware`,
//! `routes`, `services`, ...) and the [`build_app`] router factory. Keeping the
//! router construction in the library (rather than `main`) means integration
//! tests can build the app in-process without binding a socket.

pub mod config;
pub mod db;
pub mod domain;
pub mod error;
pub mod middleware;
pub mod response;
pub mod routes;
pub mod services;
pub mod state;
pub mod telemetry;

use axum::Router;
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};

use crate::state::AppState;

/// Install the global Prometheus metrics recorder and return its render handle.
///
/// Must be called once. The returned handle is stored in [`AppState`] and used
/// by the `/metrics` endpoint.
pub fn install_metrics_recorder() -> anyhow::Result<PrometheusHandle> {
    let handle = PrometheusBuilder::new()
        .install_recorder()
        .map_err(|e| anyhow::anyhow!("failed to install metrics recorder: {e}"))?;
    Ok(handle)
}

/// Build the application router from a fully-constructed [`AppState`].
pub fn build_app(state: AppState) -> Router {
    routes::router(state)
}
