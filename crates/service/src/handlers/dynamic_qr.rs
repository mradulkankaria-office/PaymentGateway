//! HDFC UPI / dynamic-QR handlers — ports of the corresponding controller
//! functions.
//!
//! ⚠️ STATUS: `get_sync_dynamic_qr_transaction_details` is a real pass-through;
//! the rest are compiling STUBS (`// TODO`) because the porting agent for this
//! batch was cut off by an account limit. The DB layer and `bmspg_common::crypto::hdfc`
//! (AES-128-ECB) they depend on are in place, so completing them is mechanical.

use axum::extract::{Json, State};
use axum::response::IntoResponse;
use serde_json::Value;

use bmspg_common::context::DbContext;

use crate::db;
use crate::state::AppState;

// POST /api/upiCallbackResponse — HDFC UPI async callback. Core split out so the
// CC-Avenue sync path can invoke it internally (as the Node mockReq/mockRes did).
pub async fn upi_callback_response(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let out = upi_callback_response_core(&state, &body).await;
    axum::Json(out)
}

/// Core callback logic, callable without an HTTP response.
pub async fn upi_callback_response_core(_state: &AppState, _body: &Value) -> Value {
    tracing::warn!("upi_callback_response_core: STUB");
    // TODO: port controller lines 1864-2395 (decrypt meRes via crypto::hdfc,
    // insert_upi_callback_raw_data, map status, insert_payment_gateway_order_t).
    serde_json::json!({ "status": "pending" })
}

// POST /api/getDynamicQRLinkDetails — create a dynamic-QR order + UPI link.
pub async fn get_dynamic_qr_link_details(
    State(_state): State<AppState>,
    Json(_body): Json<Value>,
) -> impl IntoResponse {
    tracing::warn!("get_dynamic_qr_link_details: STUB");
    // TODO: port controller lines 2396-2542 (insert_order_p_for_dynamic_link +
    // UPI link build + HDFC pay-initiate call).
    DbContext::error("get_dynamic_qr_link_details not yet ported (stub)")
}

// POST /api/getDynamicQRStatusDetails — poll a dynamic-QR order's status.
pub async fn get_dynamic_qr_status_details(
    State(_state): State<AppState>,
    Json(_body): Json<Value>,
) -> impl IntoResponse {
    tracing::warn!("get_dynamic_qr_status_details: STUB");
    // TODO: port controller lines 2587-2706.
    DbContext::error("get_dynamic_qr_status_details not yet ported (stub)")
}

// POST /api/getSyncDynamicQRTransactionDetails — pass-through to the DB query.
pub async fn get_sync_dynamic_qr_transaction_details(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    tracing::debug!("getSyncDynamicQRTransactionDetails handler");
    db::get_sync_dynamic_qr_transaction_details::get_sync_dynamic_qr_transaction_details(
        &state.pool,
        &body,
    )
    .await
}

// POST /api/pgsDynamicQrPaymentSyncService — batch dynamic-QR status sync.
pub async fn pgs_dynamic_qr_payment_sync_service(
    State(_state): State<AppState>,
    Json(_body): Json<Value>,
) -> impl IntoResponse {
    tracing::warn!("pgs_dynamic_qr_payment_sync_service: STUB");
    // TODO: port controller lines 2707-2786.
    DbContext::error("pgs_dynamic_qr_payment_sync_service not yet ported (stub)")
}

// POST /api/MyNetDataPaymentSyncHook — MyNetData settlement webhook.
pub async fn my_net_data_payment_sync_hook(
    State(_state): State<AppState>,
    Json(_body): Json<Value>,
) -> impl IntoResponse {
    tracing::warn!("my_net_data_payment_sync_hook: STUB");
    // TODO: port controller lines 2803-2815.
    DbContext::error("my_net_data_payment_sync_hook not yet ported (stub)")
}
