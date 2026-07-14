//! Postgres connection pool. The Rust equivalent of `@reliablesofttech/bmspgdas`.

// `sqlx` is the async SQL toolkit. `PgPoolOptions` is a builder for configuring
// the pool; `PgPool` is the shareable, cloneable pool handle itself.
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;

use crate::config::DbConfig; // our typed DB settings

/// Build a connection pool. Kept generic so both services share one setup path.
// `async fn` returns a future that must be `.await`ed. It borrows `cfg` immutably
// (`&DbConfig`) since it only reads the settings.
pub async fn make_pool(cfg: &DbConfig) -> Result<PgPool, sqlx::Error> {
    // Entry log: non-sensitive connection coordinates only (never the password).
    tracing::debug!(
        host = %cfg.host,
        port = cfg.port,
        database = %cfg.database,
        user = %cfg.user,
        max_connections = cfg.max_connections,
        "creating database pool"
    );
    // Builder pattern: chain configuration calls, then `connect`. `.await?`
    // suspends until the connection attempt finishes and `?` bubbles up errors.
    let pool = PgPoolOptions::new()
        .max_connections(cfg.max_connections) // cap concurrent DB connections
        .connect(&cfg.url()) // open the pool using the postgres:// URL
        .await?;
    tracing::debug!(host = %cfg.host, "pool connected, running startup healthcheck");

    // Fail fast if the DB is unreachable at boot.
    // Run a trivial query so a bad host/credentials surfaces now, at startup,
    // rather than on the first real request.
    tracing::trace!("executing startup query: SELECT 1");
    sqlx::query("SELECT 1").execute(&pool).await?;
    tracing::debug!("startup healthcheck succeeded");
    // Structured info log: `key = %value` records fields with their `Display`
    // formatting so they appear as separate JSON fields in the log line.
    tracing::info!(
        host = %cfg.host,
        database = %cfg.database,
        max_connections = cfg.max_connections,
        "database pool ready"
    );
    Ok(pool) // hand the ready pool back to the caller
}
