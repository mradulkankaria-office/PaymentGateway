//! BMSPGService — backend REST service (port 13601).
//! Owns all database access, payment-provider integrations and the SSE stream.

// Declare the crate's internal modules. Each `mod` maps to a file/directory
// under `src/` (e.g. `mod db;` -> `src/db/mod.rs`). Rust has no implicit file
// discovery: a file is only part of the build if it is declared here.
mod db; // database access layer (SQL queries)
mod handlers; // axum HTTP request handlers (the "controllers")
mod providers; // payment-provider integrations (e.g. CC-Avenue)
mod routes; // axum Router construction / URL wiring
mod sse; // Server-Sent-Events broadcast manager
mod state; // shared application state passed to every handler

// `use` brings items into scope so we can refer to them by short name.
// These come from the shared `bmspg-common` crate (workspace dependency).
use bmspg_common::config::ServiceConfig; // typed config loaded from env vars
use bmspg_common::{db as common_db, logging, metrics as common_metrics}; // `as` renames on import to avoid clashing with our local `db` module
use state::AppState; // our own shared-state struct
use tokio::net::TcpListener; // async TCP listener from the Tokio runtime

// `#[tokio::main]` is a macro that rewrites `main` into a synchronous entry
// point which starts the Tokio async runtime and then runs this async body on
// it. Without it, an `async fn main` could not actually be executed.
#[tokio::main]
// `-> anyhow::Result<()>` lets us use the `?` operator below: any error is
// converted into `anyhow::Error` and returned, aborting startup with a message.
async fn main() -> anyhow::Result<()> {
    // Load .env if present (ignored in production where env is injected).
    // `let _ =` deliberately discards the Result — a missing .env is not fatal.
    let _ = dotenvy::dotenv();
    // Initialise structured logging/tracing, tagged with this service's name.
    logging::init("bmspg-service");

    tracing::debug!("bmspg-service starting up; loading configuration from env");
    // Read and validate configuration from environment variables. The trailing
    // `?` unwraps the Ok value or returns early on error (propagating it up).
    let config = ServiceConfig::from_env()?;
    tracing::debug!(port = config.port, "configuration loaded; building DB pool");
    // Build the async Postgres connection pool. `.await` suspends until the
    // pool is ready; `?` propagates any connection error.
    let pool = common_db::make_pool(&config.db).await?;
    tracing::debug!("DB pool ready; installing metrics recorder");
    // Install the Prometheus metrics recorder and get a handle to render them.
    let prometheus = common_metrics::install();

    // Wrap the pool (and a fresh SSE manager) in the shared AppState.
    let state = AppState::new(pool);
    tracing::debug!("AppState constructed; building router");
    // Construct the axum Router, injecting state and the metrics handle.
    let app = routes::build(state, prometheus);

    // Bind to all interfaces on the configured port (13601 for this service).
    let addr = format!("0.0.0.0:{}", config.port);
    // Start listening; `?` fails fast if the port is already in use.
    let listener = TcpListener::bind(&addr).await?;
    // `%addr` records `addr` using its Display impl as a structured log field.
    tracing::info!(%addr, "PG Service UP");

    // Serve requests until the shutdown signal fires. `with_graceful_shutdown`
    // stops accepting new connections and drains in-flight ones on Ctrl-C.
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    // `Ok(())` is the success value of `Result<()>` — unit `()` means "no data".
    Ok(())
}

// A future that resolves once the OS sends an interrupt (Ctrl-C), used as the
// graceful-shutdown trigger above.
async fn shutdown_signal() {
    // Await the Ctrl-C signal; discard the Result (we don't care why it woke).
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutdown signal received");
}
