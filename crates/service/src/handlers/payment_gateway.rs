//! HTTP handlers — the Rust port of `Controller/PaymentGatewayController.js`.
//!
//! `get_payment_gateway` is the reference handler. Every other endpoint follows
//! the same shape and lives in its own module under `handlers/`.
//!
//! HANDLER CONVENTION:
//!   pub async fn <name>(State(state): State<AppState>, Json(body): Json<Value>)
//!       -> impl IntoResponse
//! Read inputs from the dynamic `body` JSON, call the matching `db::<query>`
//! function, and return the resulting `DbContext` (it implements `IntoResponse`).

use axum::extract::{Query, State}; // extractors: query-string params and shared state
use axum::response::sse::{Event, KeepAlive, Sse}; // Server-Sent-Events response types
use axum::response::IntoResponse; // trait for "anything that can become an HTTP response"
use axum::Json; // extractor (request) + responder (response) for JSON bodies
use bmspg_common::context::DbContext; // dynamic result envelope
use bmspg_common::AppResult; // alias for Result<T, AppError> used by handlers
use futures::stream::{Stream, StreamExt}; // async Stream trait + combinators like `.map`
use serde::Deserialize;
use serde_json::Value; // dynamic request body
use std::convert::Infallible; // the "error that can never happen" type
use tokio_stream::wrappers::BroadcastStream; // adapts a broadcast Receiver into a Stream

use crate::db::payment_gateway::get_payment_gateway as query_payment_gateway;
use crate::state::AppState;

/// POST /api/getpaymentgateway
// `Json(body)` parses the request body into a dynamic `Value` (the Node contract
// is loosely-typed). We hand it straight to the db layer and return its context.
pub async fn get_payment_gateway(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    tracing::info!(
        i_client_id = ?body.get("iClientId"),
        i_pg_id = ?body.get("iPgId"),
        "getpaymentgateway start"
    );
    // Run the parameterized query; the returned DbContext IS the HTTP response.
    query_payment_gateway(&state.pool, &body).await
}

// Query-string schema for the /events endpoint (e.g. ?sEncryptedOrderNo=...).
#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    #[serde(rename = "sEncryptedOrderNo")]
    pub s_encrypted_order_no: Option<String>,
}

/// GET /api/events — Server-Sent Events stream for live order status.
// The return type uses `impl Stream<..>`: we promise "some concrete Stream type"
// without naming it (it's an unnameable closure/combinator chain). The item is
// `Result<Event, Infallible>` — `Infallible` signals this stream never errors.
pub async fn events(
    State(state): State<AppState>,
    Query(q): Query<EventsQuery>, // extracted from the URL query string
) -> AppResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    tracing::debug!(
        has_encrypted = q.s_encrypted_order_no.is_some(),
        "events handler entry"
    );
    // `ok_or_else` turns `None` into an error; the `?` then returns a 400. The
    // closure builds the error only when actually needed. `.into()` converts the
    // &str literal into the owned String the variant expects.
    let encrypted = q
        .s_encrypted_order_no
        .ok_or_else(|| bmspg_common::AppError::BadRequest("missing sEncryptedOrderNo".into()))?;

    // Legacy transport encodes the order number as hex.
    // `map_err` rewrites the `()` error from hex_to_string into a 400 response.
    let order_no = hex_to_string(&encrypted)
        .map_err(|_| bmspg_common::AppError::BadRequest("invalid sEncryptedOrderNo".into()))?;
    tracing::debug!(
        order_no,
        encrypted_len = encrypted.len(),
        "SSE order number hex-decoded"
    );

    tracing::info!(order_no, "SSE client connected");
    // Register this client as a subscriber and get a broadcast Receiver.
    let rx = state.sse.subscribe(&order_no);
    tracing::debug!(order_no, "SSE receiver obtained; building event stream");
    // Adapt the Receiver into a Stream, then map each broadcast message into an
    // SSE `Event`. `.map` is a lazy combinator applied per item as it arrives.
    // `msg` is a `Result`; `unwrap_or_default()` falls back to "" if the receiver
    // lagged. We wrap in `Ok(..)` to satisfy the `Result<Event, Infallible>` item.
    let stream = BroadcastStream::new(rx)
        .map(|msg| Ok(Event::default().data(msg.unwrap_or_default())));
    tracing::debug!(order_no, "SSE stream configured; returning response");

    // Wrap in an Sse response; the keep-alive sends periodic comments so proxies
    // don't drop the idle connection.
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

/// GET /health — liveness probe.
// `impl IntoResponse` means "returns something axum knows how to turn into a
// response" — here a JSON body built inline with the `json!` macro.
pub async fn health() -> impl IntoResponse {
    tracing::trace!("health probe hit");
    Json(serde_json::json!({ "status": "up", "service": "bmspg-service" }))
}

// Decode a hex string (two chars per byte) back into the original UTF-8 text.
// Returns `Err(())` — the unit error type — on any malformed input.
fn hex_to_string(hex: &str) -> Result<String, ()> {
    // Iterate byte-pair start indices 0,2,4,... over the string length.
    let bytes = (0..hex.len())
        .step_by(2)
        // For each index, slice out the 2-char pair and parse it as base-16.
        // `hex.get(i..i+2)` returns an Option (None if out of range / not on a
        // char boundary); `.ok_or(())?` converts None to Err and bails early.
        .map(|i| u8::from_str_radix(hex.get(i..i + 2).ok_or(())?, 16).map_err(|_| ()))
        // `collect` into a `Result<Vec<u8>, ()>`: the first Err short-circuits
        // the whole collection to Err; `?` then propagates it.
        .collect::<Result<Vec<u8>, ()>>()?;
    // Interpret the decoded bytes as UTF-8, mapping invalid sequences to Err(()).
    String::from_utf8(bytes).map_err(|_| ())
}
