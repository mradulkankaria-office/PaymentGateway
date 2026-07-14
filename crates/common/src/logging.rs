//! Structured JSON logging (the Rust counterpart to `@reliablesofttech/nodeapilogger`).
//! Emits Loki-friendly JSON lines and honours the `RUST_LOG` env filter.

// `tracing_subscriber` builds the pipeline that receives `tracing` events.
// `fmt` = formatting layer, `EnvFilter` = level filtering from an env var, and
// `prelude::*` brings in the extension traits (like `.with(...)`) used below.
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

/// Initialise the global tracing subscriber. Call once at process start.
///
/// `service` is attached to every span/event so logs from the gateway and the
/// backend service are distinguishable in Loki.
// `&'static str` means the string lives for the whole program (a string literal),
// which fits since the service name is a compile-time constant.
pub fn init(service: &'static str) {
    // Build the level filter from `RUST_LOG`; if that env var is missing/invalid,
    // `unwrap_or_else` falls back to a subscriber that logs at `info` and above.
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));

    // Compose the subscriber: a registry with the filter plus a JSON fmt layer.
    // `.with(...)` stacks layers; the layered subscriber is then set globally.
    tracing_subscriber::registry()
        .with(filter) // apply the level filter first
        .with(
            fmt::layer()
                .json() // emit one JSON object per log line (machine-parseable)
                .with_current_span(true) // include the active span's fields
                .with_span_list(false), // but not the full ancestor span list (less noise)
        )
        .init(); // register as the process-wide default subscriber (idempotent-once)

    // Now that the subscriber is live, this debug line will actually be captured
    // (anything logged before `.init()` above would have been dropped).
    tracing::debug!(service, "tracing subscriber registered");
    // First line proves logging works and records which service started.
    tracing::info!(service, "logging initialised");
}
