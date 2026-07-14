//! Data-access layer. One module per legacy `DB/Query/*.js` file; every module
//! exposes `pub async fn <name>(pool: &PgPool, data: &Value) -> DbContext`
//! (except the validators). `pub mod` both declares and re-exports each.

// --- SELECT / read queries ---
pub mod payment_gateway; // getPaymentGateway
pub mod get_payment_gateway_pay_mode;
pub mod get_payment_gateway_rate;
pub mod get_payment_gateway_order_p;
pub mod get_payment_gateway_order_status;
pub mod get_pg_provider_config;
pub mod get_order_bifurcation;
pub mod get_online_payments_from_pgs;
pub mod get_pg_merchant_transactions;
pub mod get_sync_dynamic_qr_transaction_details;

// --- INSERT / UPDATE queries ---
pub mod insert_payment_gateway_order_p; // fully ported (sequence + orderno + bifurcation + reqlog)
pub mod insert_payment_gateway_order_t;
pub mod update_payment_gateway_order_p;
pub mod insert_payment_gateway_order_request_log;
pub mod insert_payment_gateway_order_response_log;
pub mod insert_res_log;
pub mod make_payment_cc_avenue; // legacy demo no-op
pub mod insert_pgs_rate; // fully ported (rate slab CTE)
pub mod insert_pgs_client_detail_and_provider_linking; // fully ported (salt alloc + insert/update CTEs)
pub mod insert_order_p_for_dynamic_link; // fully ported (QR order + HDFC arm + shortlink + rollback)
pub mod upi_callback_response_query;
pub mod insert_upi_callback_raw_data;

// --- validators ---
pub mod validate_pg_default_data; // pass-through stub (see file)
pub mod validate_pg_queries;
