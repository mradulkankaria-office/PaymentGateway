//! Cross-cutting HTTP middleware shared by both services.

use axum::extract::Request;
use axum::http::HeaderValue; // a validated HTTP header value
use axum::middleware::Next; // the remainder of the handler chain
use axum::response::Response;
use uuid::Uuid; // for generating a fresh correlation id when none is supplied

/// Header used to correlate a request across the gateway and the backend service.
pub const CORRELATION_HEADER: &str = "x-correlation-id";

/// Ensure every request carries a correlation id, propagate it onto the response,
/// and open a tracing span so all downstream logs are tagged with it.
// `mut req` — the binding is mutable because we insert an extension and header
// into the request before passing it on.
pub async fn correlation_id(mut req: Request, next: Next) -> Response {
    // Try to reuse an incoming correlation id; otherwise mint a new UUID v4.
    let correlation_id = req
        .headers()
        .get(CORRELATION_HEADER) // `Option<&HeaderValue>`
        .and_then(|v| v.to_str().ok()) // header bytes -> &str, dropping non-ASCII values
        .map(str::to_owned) // borrowed &str -> owned `String`
        // Closure runs only when no valid header was found: generate a new id.
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    // The correlation id is a non-sensitive trace token; safe to log.
    tracing::debug!(correlation_id = %correlation_id, "correlation id resolved for request");

    // Make it available to handlers and re-inject for upstream propagation.
    // Store a typed copy in extensions so handlers can pull it via `Extension<CorrelationId>`.
    // `.clone()` because we also need the id for the header and the span below.
    req.extensions_mut().insert(CorrelationId(correlation_id.clone()));
    // Header values must be valid; `from_str` returns `Result`. On success, set the
    // header so the id flows to the backend service on proxied calls.
    if let Ok(value) = HeaderValue::from_str(&correlation_id) {
        req.headers_mut().insert(CORRELATION_HEADER, value.clone());
    }

    // Open a tracing span tagged with the id; every log emitted while the guard is
    // alive inherits `correlation_id`, tying a request's logs together.
    let span = tracing::info_span!("request", correlation_id = %correlation_id);
    // Entering returns a guard; the span stays active until `_guard` is dropped at
    // function end. The leading `_` says "keep it alive but I won't reference it".
    let _guard = span.enter();

    // Run the downstream handler chain and await the response.
    tracing::trace!("entering downstream handler chain");
    let mut response = next.run(req).await;
    tracing::debug!(status = %response.status(), "downstream handler returned; echoing correlation id");
    // Echo the correlation id back on the response so clients can see/trace it.
    if let Ok(value) = HeaderValue::from_str(&correlation_id) {
        response.headers_mut().insert(CORRELATION_HEADER, value);
    }
    response
}

/// Extractable correlation id (via `Extension<CorrelationId>`).
// A newtype wrapper around `String`. `pub String` field makes the inner value
// accessible as `.0`. `Clone` is required so axum can extract copies of it.
#[derive(Clone, Debug)]
pub struct CorrelationId(pub String);
