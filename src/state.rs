//! Shared application state.
//!
//! [`AppState`] is cheap to clone (it holds a connection pool handle, an
//! `Arc<AppConfig>`, and a metrics handle) and is injected into handlers and
//! middleware via Axum's `State` extractor.
//!
//! The [`FromRef`] impl lets handlers extract just the [`PrometheusHandle`]
//! sub-state with `State<PrometheusHandle>` while the router carries the full
//! `AppState`.

use std::sync::Arc;

use axum::extract::FromRef;
use metrics_exporter_prometheus::PrometheusHandle;
use sqlx::PgPool;

use crate::config::AppConfig;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: Arc<AppConfig>,
    pub metrics: PrometheusHandle,
}

impl AppState {
    pub fn new(db: PgPool, config: AppConfig, metrics: PrometheusHandle) -> Self {
        Self {
            db,
            config: Arc::new(config),
            metrics,
        }
    }
}

impl FromRef<AppState> for PrometheusHandle {
    fn from_ref(state: &AppState) -> Self {
        state.metrics.clone()
    }
}
