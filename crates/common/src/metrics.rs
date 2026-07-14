//! Prometheus metrics. Installs a recorder and exposes a `/metrics` renderer,
//! replacing the Node `prom-client` setup.

use std::time::Instant; // monotonic clock for measuring request latency

// Axum extractors/types used by the middleware below. `MatchedPath` gives the
// route *template* (e.g. `/order/:id`) rather than the concrete URL, keeping
// metric label cardinality bounded.
use axum::extract::{MatchedPath, Request};
use axum::middleware::Next; // represents "the rest of the handler chain"
use axum::response::Response;
// The Prometheus exporter: `PrometheusBuilder` installs the recorder,
// `PrometheusHandle` renders the collected metrics into the text exposition format.
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};

/// Install the global Prometheus recorder and return a handle used to render
/// `/metrics`. Call once per process.
pub fn install() -> PrometheusHandle {
    tracing::debug!("installing Prometheus recorder");
    PrometheusBuilder::new()
        .install_recorder() // register as the global metrics sink
        // `.expect(...)` panics with this message if installation fails — acceptable
        // because a process that cannot record metrics should not start.
        .expect("failed to install Prometheus recorder")
}

/// Axum middleware: count requests and record latency, labelled by method,
/// matched route template and status code.
// Middleware signature: takes the incoming `Request` and `Next`, and must return
// a `Response`. `async` because it awaits the downstream handler.
pub async fn track(req: Request, next: Next) -> Response {
    let start = Instant::now(); // start the latency timer
    let method = req.method().clone(); // clone the HTTP method (owned copy for the label)
    // Pull the matched route template out of the request extensions. If no route
    // matched (e.g. a 404), default the label to "unmatched".
    let path = req
        .extensions() // per-request typed storage bag
        .get::<MatchedPath>() // returns `Option<&MatchedPath>`
        .map(|p| p.as_str().to_owned()) // if present, copy the template into a `String`
        .unwrap_or_else(|| "unmatched".to_owned()); // else use a fixed fallback

    // Trace the request being measured (labels only; no bodies/headers).
    tracing::trace!(method = %method, route = %path, "metrics: entering handler");

    // Run the rest of the stack (inner middleware + the handler) and await it.
    // Everything above ran before the handler; everything below runs after.
    let response = next.run(req).await;
    let status = response.status().as_u16().to_string(); // numeric status as a label string
    let elapsed = start.elapsed().as_secs_f64(); // duration in fractional seconds
    // Record the measured labels/latency; `status`/`elapsed` are read by reference.
    tracing::debug!(
        method = %method,
        route = %path,
        status = %status,
        elapsed_secs = elapsed,
        "metrics: request measured"
    );

    // Increment a counter labelled by method/route/status. `.clone()` on the
    // labels is needed because the histogram below reuses the same values (each
    // label consumes its `String`).
    metrics::counter!(
        "http_requests_total",
        "method" => method.to_string(),
        "route" => path.clone(),
        "status" => status.clone(),
    )
    .increment(1);
    // Record the latency into a histogram with the same label set, enabling
    // percentile/latency queries in Prometheus. These values are moved (not cloned)
    // since this is their last use.
    metrics::histogram!(
        "http_request_duration_seconds",
        "method" => method.to_string(),
        "route" => path,
        "status" => status,
    )
    .record(elapsed);

    response // pass the handler's response back up the chain unchanged
}
