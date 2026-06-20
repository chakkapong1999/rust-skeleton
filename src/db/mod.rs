//! Database access layer.
//!
//! Owns pool creation and migration execution. Concrete queries live in the
//! repository submodules (e.g. [`user_repo`]) — the only place raw SQL appears.

pub mod user_repo;

use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

use crate::config::DatabaseConfig;

/// Create a connection pool from configuration.
pub async fn create_pool(config: &DatabaseConfig) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(config.max_connections)
        .connect(&config.url)
        .await
}

/// Apply all pending migrations from the `migrations/` directory.
///
/// `sqlx::migrate!` embeds the migration files into the binary at compile time,
/// so deployed images carry their own schema history.
pub async fn run_migrations(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!("./migrations").run(pool).await
}
