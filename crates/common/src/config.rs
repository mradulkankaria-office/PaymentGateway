//! Strongly-typed configuration loaded from the environment.
//!
//! Mirrors the variable names used by the legacy Node `.env` files so ops can
//! reuse existing deployment tooling.

// `std::env` is the standard-library module for reading process environment
// variables (`env::var`) — the Rust equivalent of Node's `process.env`.
use std::env;

/// Database connection settings (maps to the `DB_*` env vars).
// `#[derive(...)]` is a derive macro: the compiler auto-generates trait impls.
// `Clone` lets us duplicate the struct with `.clone()`; `Debug` lets it be
// printed with the `{:?}` formatter (handy for logging config at boot).
#[derive(Clone, Debug)]
pub struct DbConfig {
    pub host: String, // DB server hostname/IP
    pub port: u16, // TCP port (u16 because ports are 0..=65535)
    pub user: String, // login role
    pub password: String, // login password
    pub database: String, // database name to connect to
    pub max_connections: u32, // upper bound for the connection pool
}

// `impl DbConfig { ... }` attaches methods/associated functions to the struct.
impl DbConfig {
    /// Build a `postgres://` connection URL. The password is URL-safe here only
    /// for the common cases; a production loader should percent-encode it.
    // `&self` borrows the struct immutably — the method reads fields but does not
    // consume or mutate the value it is called on.
    pub fn url(&self) -> String {
        // Log non-sensitive connection coordinates only; never the password or the
        // assembled URL (which embeds the password).
        tracing::debug!(
            host = %self.host,
            port = self.port,
            database = %self.database,
            user = %self.user,
            "building DB connection url"
        );
        // `format!` builds a `String` from a template, filling `{}` positionally
        // in argument order (like a type-checked `sprintf`).
        format!(
            "postgres://{}:{}@{}:{}/{}",
            self.user, self.password, self.host, self.port, self.database
        )
    }

    // An "associated function" (no `self`) — called as `DbConfig::from_env()`,
    // acting as a constructor. Returns `Result` so a missing/invalid var is a
    // recoverable error rather than a panic.
    pub fn from_env() -> Result<Self, ConfigError> {
        // Note: this may run before the logger is initialised, so the log is a
        // harmless no-op in that case.
        tracing::debug!("loading DbConfig from environment");
        // `Ok(Self { ... })` wraps the successfully built struct in the success
        // variant of `Result`. Each `?` below propagates an error early: if the
        // helper returns `Err`, the whole function returns that `Err` here.
        Ok(Self {
            host: require("DB_SERVERIP")?, // mandatory — no default
            port: parse_or("DB_PORT", 5432)?, // default to Postgres' standard port
            user: require("DB_USERID")?,
            password: require("DB_PASSWORD")?,
            database: require("DB_DATABASE_BMSDEV")?,
            max_connections: parse_or("DB_MAX_CONNECTIONS", 10)?, // default pool size
        })
    }
}

/// Configuration for the backend REST service (`BMSPGService`).
#[derive(Clone, Debug)]
pub struct ServiceConfig {
    pub port: u16, // port the backend service listens on
    pub db: DbConfig, // nested DB settings, reused from above
}

impl ServiceConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        tracing::debug!("loading ServiceConfig from environment");
        Ok(Self {
            port: parse_or("SERVICE_PORT", 13601)?, // legacy default backend port
            db: DbConfig::from_env()?, // build nested config; `?` bubbles up any error
        })
    }
}

/// Configuration for the GraphQL gateway (`BMSPGApiGateway`).
#[derive(Clone, Debug)]
pub struct GatewayConfig {
    pub port: u16, // port the gateway listens on
    pub service_url: String, // URL of the backend service it proxies to
}

impl GatewayConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        tracing::debug!("loading GatewayConfig from environment");
        Ok(Self {
            port: parse_or("GATEWAY_PORT", 13600)?, // legacy default gateway port
            // Read the var directly; `unwrap_or_else` supplies a fallback closure
            // that runs only when the var is absent (`Err`). The `|_|` ignores the
            // error value and returns a sensible localhost default.
            service_url: env::var("BMSPG_SERVICE_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:13601".to_string()),
        })
    }
}

// A custom error enum. `thiserror::Error` derives the `std::error::Error` trait
// and, via the `#[error(...)]` attributes, a `Display` impl for each variant.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    // `{0}` interpolates the first (tuple) field into the error message.
    #[error("missing required environment variable: {0}")]
    Missing(String), // a required var was not set

    // Struct-style variant; `{var}` / `{source}` interpolate named fields.
    #[error("invalid value for {var}: {source}")]
    Invalid {
        var: String, // which variable failed to parse
        // `#[source]` marks the underlying cause, enabling error-chain reporting
        // (`err.source()`), so tooling can walk to the root ParseIntError.
        #[source]
        source: std::num::ParseIntError,
    },
}

// Fetch a required var, converting the absence into our own `Missing` error.
fn require(var: &str) -> Result<String, ConfigError> {
    // Log the variable name and whether it was present — never the value, which
    // may itself be a secret (e.g. DB_PASSWORD).
    let present = env::var(var).is_ok();
    tracing::trace!(var, present, "reading required env var");
    if !present {
        tracing::debug!(var, "required env var missing");
    }
    // `map_err` transforms the `Err` case: `env::var` returns `VarError`, and the
    // `|_|` closure discards it and builds a `ConfigError::Missing` instead.
    env::var(var).map_err(|_| ConfigError::Missing(var.to_string()))
}

// A generic helper: read a var and parse it to type `T`, or use `default`.
// The trait bound `T: FromStr<Err = ParseIntError>` means "T must be parseable
// from a string, and parsing must fail specifically with ParseIntError" — this
// lets one function serve both `u16` and `u32` targets above.
fn parse_or<T: std::str::FromStr<Err = std::num::ParseIntError>>(
    var: &str,
    default: T,
) -> Result<T, ConfigError> {
    tracing::trace!(var, "parsing env var with default");
    // `match` on the `Result` from `env::var` handles both cases explicitly.
    match env::var(var) {
        // Var present: attempt to parse; on failure, wrap the cause in `Invalid`.
        Ok(v) => {
            tracing::debug!(var, value_len = v.len(), "env var present, parsing");
            v.parse().map_err(|source| ConfigError::Invalid {
                var: var.to_string(),
                source,
            })
        }
        // Var absent: fall back to the caller-supplied default (not an error).
        Err(_) => {
            tracing::debug!(var, "env var absent, using default");
            Ok(default)
        }
    }
}
