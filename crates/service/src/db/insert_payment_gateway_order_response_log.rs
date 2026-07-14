//! Data access for inserting a payment response log row — the Rust port of
//! `DB/Query/insertPaymentGatewayOrderResponseLog.js`.
//!
//! The Node version string-interpolated the values into SQL; here every value
//! is a bound parameter via `QueryBuilder::push_bind`.

use serde_json::{json, Value}; // dynamic request payload (Node-style `data`)
use sqlx::{PgPool, Postgres, QueryBuilder}; // dynamic, parameterised query building

use bmspg_common::context::DbContext; // shared result envelope

/// Port of `DB/Query/insertPaymentGatewayOrderResponseLog.js`.
///
/// Inserts one row into `payment.reslog` (orderid, recdetails, recdetailsenc)
/// only when both the plain and encrypted response details are present, matching
/// the Node `if (sResponseDetails && sResponseDetailsEncrypted)` guard.
pub async fn insert_payment_gateway_order_response_log(pool: &PgPool, data: &Value) -> DbContext {
    // NOTE: the Node code first runs `validatePGDefaultData(data)`; that validation
    // layer is ported separately. Here we read the fields it would have surfaced.
    let i_order_id = data.get("iOrderId").and_then(Value::as_i64);
    let s_response_details = data.get("sResponseDetails").and_then(Value::as_str);
    let s_response_details_encrypted = data
        .get("sResponseDetailsEncrypted")
        .and_then(Value::as_str);

    tracing::debug!(
        ?i_order_id,
        response_len = s_response_details.map(str::len),
        response_enc_len = s_response_details_encrypted.map(str::len),
        "insert_payment_gateway_order_response_log DB fn entry"
    );

    // Guard: both payloads must be present (mirrors Node truthiness check).
    let (s_response_details, s_response_details_encrypted) =
        match (s_response_details, s_response_details_encrypted) {
            (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => (a, b),
            _ => {
                tracing::debug!("insert response log skipped: response details missing");
                return DbContext::no_data();
            }
        };

    // Parameterised INSERT.
    let mut qb: QueryBuilder<Postgres> =
        QueryBuilder::new("INSERT INTO payment.reslog (orderid, recdetails, recdetailsenc) VALUES (");
    qb.push_bind(i_order_id)
        .push(", ")
        .push_bind(s_response_details)
        .push(", ")
        .push_bind(s_response_details_encrypted)
        .push(")");

    tracing::debug!("insert response log executing INSERT");
    match qb.build().execute(pool).await {
        Ok(res) if res.rows_affected() > 0 => {
            tracing::debug!(rows = res.rows_affected(), "insert response log inserted");
            DbContext::write_ok(json!({ "iOrderId": i_order_id }))
        }
        Ok(_) => {
            tracing::debug!("insert response log affected 0 rows");
            DbContext::no_data()
        }
        Err(e) => {
            tracing::debug!(error = ?e, "insert response log failed");
            DbContext::error(e.to_string())
        }
    }
}
