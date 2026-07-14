//! CRUD / pass-through HTTP handlers — the Rust port of the thin
//! `module.exports` wrappers in `Controller/PaymentGatewayController.js`.
//!
//! Each Node wrapper simply forwards `req.body` to a stored-proc-backed query
//! function and returns its context, e.g.
//! ```js
//! getPaymentGatewayPayModeFunction: (req, res) => {
//!   getPaymentGatewayPayMode(req.body, (context) => {
//!     res.status(200).json(erhandler(context.iMessageCode, context));
//!   });
//! }
//! ```
//!
//! Following the HANDLER CONVENTION (see `handlers/payment_gateway.rs`), every
//! function below reads the loosely-typed `body` JSON, calls the matching
//! `db::<query>` function, and returns the resulting `DbContext` (which itself
//! implements `IntoResponse`). The lone exception is
//! [`get_client_redirection_url`], which issues an HTTP redirect.

use axum::extract::{Json, State}; // request extractors: JSON body + shared state
use axum::response::{IntoResponse, Redirect}; // response trait + redirect responder
use serde_json::Value; // dynamic request body (Node contract is loosely-typed)

use crate::state::AppState;

/// POST /api/getpaymentgatewaypaymode
///
/// Port of `getPaymentGatewayPayModeFunction`. Pass-through to the pay-mode query.
pub async fn get_payment_gateway_pay_mode(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    tracing::debug!(
        i_client_id = ?body.get("iClientId"),
        i_pg_id = ?body.get("iPgId"),
        "getpaymentgatewaypaymode start"
    );
    // Forward the body to the query; the returned DbContext IS the response.
    crate::db::get_payment_gateway_pay_mode::get_payment_gateway_pay_mode(&state.pool, &body).await
}

/// POST /api/getpaymentgatewayrate
///
/// Port of `getPaymentGatewayRateFunction`. Pass-through to the rate query.
pub async fn get_payment_gateway_rate(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    tracing::debug!(
        i_client_id = ?body.get("iClientId"),
        i_pg_id = ?body.get("iPgId"),
        "getpaymentgatewayrate start"
    );
    crate::db::get_payment_gateway_rate::get_payment_gateway_rate(&state.pool, &body).await
}

/// POST /api/insertpaymentgatewayorderp
///
/// Port of `insertPaymentGatewayOrderPFunction`. Inserts a PGS order (P) row.
pub async fn insert_payment_gateway_order_p(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    tracing::debug!(
        i_client_id = ?body.get("iClientId"),
        s_order_no = ?body.get("sOrderNo"),
        "insertpaymentgatewayorderp start"
    );
    crate::db::insert_payment_gateway_order_p::insert_payment_gateway_order_p(&state.pool, &body)
        .await
}

/// POST /api/insertpaymentgatewayordert
///
/// Port of `insertPaymentGatewayOrderTFunction`. Inserts a PGS order (T) row.
pub async fn insert_payment_gateway_order_t(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    tracing::debug!(
        s_order_no = ?body.get("sOrderNo"),
        "insertpaymentgatewayordert start"
    );
    crate::db::insert_payment_gateway_order_t::insert_payment_gateway_order_t(&state.pool, &body)
        .await
}

/// POST /api/getpaymentgatewayorderp
///
/// Port of `getPaymentGatewayOrderPFunction`. Fetches PGS order (P) rows.
pub async fn get_payment_gateway_order_p(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    tracing::debug!(
        s_order_no = ?body.get("sOrderNo"),
        "getpaymentgatewayorderp start"
    );
    crate::db::get_payment_gateway_order_p::get_payment_gateway_order_p(&state.pool, &body).await
}

/// POST /api/updatepaymentgatewayorderp
///
/// Port of `updatePaymentGatewayOrderPFunction`. Updates a PGS order (P) row.
pub async fn update_payment_gateway_order_p(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    tracing::debug!(
        s_order_no = ?body.get("sOrderNo"),
        "updatepaymentgatewayorderp start"
    );
    crate::db::update_payment_gateway_order_p::update_payment_gateway_order_p(&state.pool, &body)
        .await
}

/// POST /api/insertpgsclientdetailandproviderlinking
///
/// Port of `insertPgsClientDetailAndProviderLinkingFunction`. Inserts client
/// detail plus the client-to-provider linking rows.
pub async fn insert_pgs_client_detail_and_provider_linking(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    tracing::debug!(
        i_client_id = ?body.get("iClientId"),
        "insertpgsclientdetailandproviderlinking start"
    );
    crate::db::insert_pgs_client_detail_and_provider_linking::insert_pgs_client_detail_and_provider_linking(
        &state.pool,
        &body,
    )
    .await
}

/// POST /api/insertpgsrate
///
/// Port of `insertPgsRateFunction`. Inserts a PGS rate row.
pub async fn insert_pgs_rate(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    tracing::debug!(
        i_client_id = ?body.get("iClientId"),
        i_pg_id = ?body.get("iPgId"),
        "insertpgsrate start"
    );
    crate::db::insert_pgs_rate::insert_pgs_rate(&state.pool, &body).await
}

/// POST /api/getpgmerchanttransactions
///
/// Port of `getPgMerchantTransactionsFunction`. Fetches merchant transactions.
pub async fn get_pg_merchant_transactions(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    tracing::debug!(
        i_client_id = ?body.get("iClientId"),
        i_pg_merchant_id = ?body.get("iPgMerchantId"),
        "getpgmerchanttransactions start"
    );
    crate::db::get_pg_merchant_transactions::get_pg_merchant_transactions(&state.pool, &body).await
}

/// POST /api/getonlinepaymentsfrompgs
///
/// Port of `getOnlinePaymentsFromPGSFunction`. Fetches online payments from PGS.
pub async fn get_online_payments_from_pgs(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    tracing::debug!(
        i_client_id = ?body.get("iClientId"),
        "getonlinepaymentsfrompgs start"
    );
    crate::db::get_online_payments_from_pgs::get_online_payments_from_pgs(&state.pool, &body).await
}

/// POST /api/getclientredirectionurl
///
/// Port of `getClientRedirectionUrlFunction`. Called by QuickPay (or any party)
/// that supplies a URL to redirect to. Reads `redirectURL`, falling back to
/// `alternativeURL` when it is missing/empty, then issues an HTTP redirect —
/// mirroring the Node `res.redirect(redirectURL)`.
pub async fn get_client_redirection_url(
    State(_state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    // Prefer `redirectURL`; treat missing OR empty string as "not provided",
    // matching the Node `if (!redirectURL) redirectURL = alternativeURL;`.
    let redirect_url = body
        .get("redirectURL")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| body.get("alternativeURL").and_then(Value::as_str))
        .unwrap_or("")
        .to_owned();

    tracing::debug!(
        has_redirect_url = body.get("redirectURL").is_some(),
        has_alternative_url = body.get("alternativeURL").is_some(),
        redirect_url_len = redirect_url.len(),
        "getclientredirectionurl start"
    );

    // `Redirect::to` builds a 303-See-Other response to the resolved location.
    Redirect::to(&redirect_url)
}
