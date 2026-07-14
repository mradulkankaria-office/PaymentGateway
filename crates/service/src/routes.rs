//! Router wiring for the backend service — the Rust port of `Routes/routes.js`.

use axum::routing::{get, post}; // helpers to bind an HTTP method to a handler
use axum::{middleware, Router}; // the router type and middleware adapter
use bmspg_common::metrics::{self as common_metrics}; // `self as` imports the module itself under an alias
use bmspg_common::middleware::correlation_id; // per-request correlation-id middleware
use metrics_exporter_prometheus::PrometheusHandle; // handle that renders metrics text
use tower_http::cors::CorsLayer; // CORS handling as a tower layer

use crate::handlers::payment_gateway as h; // base handlers (getPaymentGateway, events, health)
use crate::handlers::{ccavenue, crud, dynamic_qr}; // the ported handler batches
use crate::state::AppState;

// Builds the fully-wired axum Router. Takes ownership of `state` (moved in) and
// the Prometheus handle, and returns the assembled `Router` ready to serve.
pub fn build(state: AppState, prometheus: PrometheusHandle) -> Router {
    tracing::debug!("building axum router: wiring /api routes, /health and /metrics");
    // Business API under /api — one route per legacy `route.post(...)` in routes.js.
    let api = Router::new()
        // --- core / CRUD ---
        .route("/getpaymentgateway", post(h::get_payment_gateway))
        .route("/getpaymentgatewaypaymode", post(crud::get_payment_gateway_pay_mode))
        .route("/getpaymentgatewayrate", post(crud::get_payment_gateway_rate))
        .route("/insertpaymentgatewayorderp", post(crud::insert_payment_gateway_order_p))
        .route("/updatepaymentgatewayorderp", post(crud::update_payment_gateway_order_p))
        .route("/insertpaymentgatewayordert", post(crud::insert_payment_gateway_order_t))
        .route("/getPaymentGatewayOrderP", post(crud::get_payment_gateway_order_p))
        .route("/getClientRedirectionUrl", post(crud::get_client_redirection_url))
        .route("/getPgMerchantTransactions", post(crud::get_pg_merchant_transactions))
        .route("/getOnlinePaymentsFromPGS", post(crud::get_online_payments_from_pgs))
        .route("/insertPgsClientDetailAndProviderLinking", post(crud::insert_pgs_client_detail_and_provider_linking))
        .route("/insertPgsRate", post(crud::insert_pgs_rate))
        // --- CC-Avenue / SSLCommerz flow ---
        .route("/getCCAvenueParameterDetails", post(ccavenue::get_cc_avenue_parameter_details))
        .route("/getResponseCCAvenuePayment", post(ccavenue::get_response_cc_avenue_payment))
        .route("/insertBmsPgOrderDetails", post(ccavenue::insert_bms_pg_order_details))
        .route("/getPGSOrderStatus", post(ccavenue::get_pgs_order_status))
        .route("/getCCAvenuePaymentStatus", post(ccavenue::get_cc_avenue_payment_status))
        .route("/getPGSOrderStatusSyncService", post(ccavenue::get_pgs_order_status_sync_service))
        .route("/getCCAvenuePaymentStatusHook", post(ccavenue::get_cc_avenue_payment_status_hook))
        .route("/pgsCancelPayment", post(ccavenue::pgs_cancel_payment))
        // --- HDFC UPI / dynamic-QR flow ---
        .route("/upiCallbackResponse", post(dynamic_qr::upi_callback_response))
        .route("/getDynamicQRLinkDetails", post(dynamic_qr::get_dynamic_qr_link_details))
        .route("/getDynamicQRStatusDetails", post(dynamic_qr::get_dynamic_qr_status_details))
        .route("/getSyncDynamicQRTransactionDetails", post(dynamic_qr::get_sync_dynamic_qr_transaction_details))
        .route("/pgsDynamicQrPaymentSyncService", post(dynamic_qr::pgs_dynamic_qr_payment_sync_service))
        .route("/MyNetDataPaymentSyncHook", post(dynamic_qr::my_net_data_payment_sync_hook))
        // --- Server-Sent Events ---
        .route("/events", get(h::events))
        // `.with_state` attaches the shared AppState so handlers can extract it
        // via the `State<AppState>` extractor. This consumes `state`.
        .with_state(state);

    // Top-level router: operational endpoints plus the nested /api sub-router.
    Router::new()
        .route("/health", get(h::health)) // liveness probe (no state needed)
        .route(
            "/metrics",
            // A closure handler: `move ||` takes ownership of `prometheus` so
            // the returned async block can call `.render()` on each request.
            // The inner `async move` produces the future axum awaits.
            get(move || async move { prometheus.render() }),
        )
        // Mount the `api` router under the `/api` prefix, so `/getpaymentgateway`
        // becomes `/api/getpaymentgateway`.
        .nest("/api", api)
        // Layers wrap every request/response. They run outermost-first on the
        // way in; order matters. `from_fn` adapts a plain async fn into a layer.
        .layer(middleware::from_fn(common_metrics::track)) // record request metrics
        .layer(middleware::from_fn(correlation_id)) // attach/propagate a correlation id
        .layer(CorsLayer::permissive()) // allow cross-origin requests (dev-friendly)
}
