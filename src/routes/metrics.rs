//! Prometheus metrics endpoint.
//!
//! The metrics recorder is installed once at startup (see `lib::build_app`),
//! producing a [`PrometheusHandle`]. `GET /metrics` renders the current
//! snapshot in Prometheus text exposition format.

use axum::extract::State;
use metrics_exporter_prometheus::PrometheusHandle;

/// Render the current metrics snapshot.
pub async fn metrics(State(handle): State<PrometheusHandle>) -> String {
    handle.render()
}
