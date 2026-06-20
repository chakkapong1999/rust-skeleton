//! Application configuration.
//!
//! Configuration is layered: built-in defaults are overlaid by an optional
//! `config/local.toml` file, then overridden by environment variables prefixed
//! with `APP__` (using `__` as the nesting separator). The result is
//! deserialized into [`AppConfig`] and validated at startup, so the process
//! fails fast on missing or malformed values.

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct AppConfig {
    pub server: ServerConfig,
    pub database: DatabaseConfig,
    pub jwt: JwtConfig,
    /// Shared secret for the `x-api-key` service-to-service guard.
    pub api_key: String,
    pub log: LogConfig,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub request_timeout_secs: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DatabaseConfig {
    pub url: String,
    pub max_connections: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JwtConfig {
    pub secret: String,
    pub expiry_secs: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LogConfig {
    /// Tracing env-filter directive, e.g. `info` or `crate=debug,tower_http=info`.
    pub level: String,
    /// `pretty` for human-readable dev logs, `json` for structured prod logs.
    pub format: LogFormat,
    /// When true, log request/response bodies (with sensitive fields masked).
    /// Off by default — buffering bodies has a cost and is best kept to
    /// development or targeted debugging.
    pub bodies: bool,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    Pretty,
    Json,
}

impl AppConfig {
    /// Load configuration from defaults, an optional file, and environment.
    pub fn load() -> Result<Self, config::ConfigError> {
        let builder = config::Config::builder()
            // --- defaults ---
            .set_default("server.host", "0.0.0.0")?
            .set_default("server.port", 8080)?
            .set_default("server.request_timeout_secs", 30)?
            .set_default("database.max_connections", 10)?
            .set_default("jwt.expiry_secs", 3600)?
            .set_default("log.level", "info")?
            .set_default("log.format", "pretty")?
            .set_default("log.bodies", false)?
            // --- optional file overlay ---
            .add_source(config::File::with_name("config/local").required(false))
            // --- environment overrides (APP__SERVER__PORT -> server.port) ---
            .add_source(
                config::Environment::with_prefix("APP")
                    .separator("__")
                    .try_parsing(true),
            );

        builder.build()?.try_deserialize()
    }

    /// `host:port` socket address string for binding the listener.
    pub fn bind_address(&self) -> String {
        format!("{}:{}", self.server.host, self.server.port)
    }
}
