//! Data access for inserting a payment request log row — the Rust port of
//! `DB/Query/insertPaymentGatewayOrderRequestLog.js`.
//!
//! The Node version string-interpolated the values into SQL; here every value
//! is a bound parameter via `QueryBuilder::push_bind`.

use serde_json::{json, Value}; // dynamic request payload (Node-style `data`)
use sqlx::{PgPool, Postgres, QueryBuilder}; // dynamic, parameterised query building

use bmspg_common::context::DbContext; // shared result envelope

/// Port of `DB/Query/insertPaymentGatewayOrderRequestLog.js`.
///
/// Inserts one row into `payment.reqlog` (orderid, senddetails, senddetailsenc)
/// only when both the plain and encrypted request details are present, matching
/// the Node `if (sRequestDetails && sRequestDetailsEncrypted)` guard.
pub async fn insert_payment_gateway_order_request_log(pool: &PgPool, data: &Value) -> DbContext {
    // NOTE: the Node code first runs `validatePGDefaultData(data)`; that validation
    // layer is ported separately. Here we read the fields it would have surfaced.
    let i_order_id = data.get("iOrderId").and_then(Value::as_i64);
    let s_request_details = data.get("sRequestDetails").and_then(Value::as_str);
    let s_request_details_encrypted = data
        .get("sRequestDetailsEncrypted")
        .and_then(Value::as_str);

    tracing::debug!(
        ?i_order_id,
        request_len = s_request_details.map(str::len),
        request_enc_len = s_request_details_encrypted.map(str::len),
        "insert_payment_gateway_order_request_log DB fn entry"
    );

    // Guard: both payloads must be present (mirrors Node truthiness check).
    let (s_request_details, s_request_details_encrypted) =
        match (s_request_details, s_request_details_encrypted) {
            (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => (a, b),
            _ => {
                tracing::debug!("insert request log skipped: request details missing");
                return DbContext::no_data();
            }
        };

    // Parameterised INSERT.
    let mut qb: QueryBuilder<Postgres> =
        QueryBuilder::new("INSERT INTO payment.reqlog (orderid, senddetails, senddetailsenc) VALUES (");
    qb.push_bind(i_order_id)
        .push(", ")
        .push_bind(s_request_details)
        .push(", ")
        .push_bind(s_request_details_encrypted)
        .push(")");

    tracing::debug!("insert request log executing INSERT");
    match qb.build().execute(pool).await {
        Ok(res) if res.rows_affected() > 0 => {
            tracing::debug!(rows = res.rows_affected(), "insert request log inserted");
            DbContext::write_ok(json!({ "iOrderId": i_order_id }))
        }
        Ok(_) => {
            tracing::debug!("insert request log affected 0 rows");
            DbContext::no_data()
        }
        Err(e) => {
            tracing::debug!(error = ?e, "insert request log failed");
            DbContext::error(e.to_string())
        }
    }
}
