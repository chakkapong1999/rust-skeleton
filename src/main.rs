//! Service entrypoint.
//!
//! Bootstraps the process in a deliberate order: load environment → load
//! config → init tracing → install metrics → connect database → run
//! migrations → build app → serve with graceful shutdown. Each step fails fast
//! with context so misconfiguration is obvious at startup.

use anyhow::Context;
use tokio::net::TcpListener;
use tokio::signal;

use skeleton::state::AppState;
use skeleton::{build_app, config::AppConfig, db, install_metrics_recorder, telemetry};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Load .env if present (no-op in environments that inject real env vars).
    let _ = dotenvy::dotenv();

    let config = AppConfig::load().context("failed to load configuration")?;

    telemetry::init(&config.log);
    tracing::info!(
        address = %config.bind_address(),
        log_format = ?config.log.format,
        "configuration loaded"
    );

    let metrics = install_metrics_recorder().context("failed to install metrics recorder")?;

    let pool = db::create_pool(&config.database)
        .await
        .context("failed to connect to the database")?;
    tracing::info!("database pool established");

    db::run_migrations(&pool)
        .await
        .context("failed to run database migrations")?;
    tracing::info!("database migrations applied");

    let bind_address = config.bind_address();
    let state = AppState::new(pool, config, metrics);
    let app = build_app(state.clone());

    let listener = TcpListener::bind(&bind_address)
        .await
        .with_context(|| format!("failed to bind to {bind_address}"))?;
    tracing::info!(address = %bind_address, "server listening");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal(state))
        .await
        .context("server error")?;

    tracing::info!("server shut down cleanly");
    Ok(())
}

/// Resolve when the process receives SIGINT (Ctrl-C) or SIGTERM, triggering a
/// graceful drain of in-flight requests.
async fn shutdown_signal(state: AppState) {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("failed to install Ctrl-C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => tracing::info!("received Ctrl-C, shutting down"),
        _ = terminate => tracing::info!("received SIGTERM, shutting down"),
    }

    // Close the pool so connections drain before exit.
    state.db.close().await;
}
