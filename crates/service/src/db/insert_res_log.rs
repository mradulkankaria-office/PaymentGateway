//! Data access for inserting a decrypted/encrypted response-log row — the Rust
//! port of `DB/Query/insertResLog.js`.
//!
//! The Node version string-interpolated every value straight into the SQL. Here
//! each value is a bound parameter via `QueryBuilder::push_bind` (no injection).

use serde_json::{json, Value}; // dynamic request payload (Node-style `data`)
use sqlx::{PgPool, Postgres, QueryBuilder}; // dynamic, parameterised query building

use bmspg_common::context::DbContext; // shared result envelope

/// Port of `DB/Query/insertResLog.js`.
///
/// Inserts one row into `payment.reslog` (orderid, recdetails, recdetailsenc,
/// srno) — but only when both the plain and encrypted response details are
/// present, mirroring the Node `if (sResponseDetails && sResponseDetailsEncrypted)`
/// guard.
pub async fn insert_res_log(pool: &PgPool, data: &Value) -> DbContext {
    // Read inputs out of the dynamic body (like Node's `req.body`).
    let i_order_id = data.get("iOrderId").and_then(Value::as_i64);
    let sr_no = data.get("SrNo").and_then(Value::as_i64);
    let s_response_details = data.get("sResponseDetails").and_then(Value::as_str);
    let s_response_details_encrypted = data
        .get("sResponseDetailsEncrypted")
        .and_then(Value::as_str);

    tracing::debug!(
        ?i_order_id,
        ?sr_no,
        response_len = s_response_details.map(str::len),
        response_enc_len = s_response_details_encrypted.map(str::len),
        "insert_res_log DB fn entry"
    );

    // Guard: nothing to do unless both response payloads are present (mirrors Node).
    let (s_response_details, s_response_details_encrypted) =
        match (s_response_details, s_response_details_encrypted) {
            (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => (a, b),
            _ => {
                // Node leaves CONTEXT.iMessageCode at 0 and returns nothing here;
                // we surface an explicit "no data" instead of a silent no-op.
                tracing::debug!("insert_res_log skipped: response details missing");
                return DbContext::no_data();
            }
        };

    // Build the parameterised INSERT — every value is bound, never interpolated.
    let mut qb: QueryBuilder<Postgres> =
        QueryBuilder::new("INSERT INTO payment.reslog (orderid, recdetails, recdetailsenc, srno) VALUES (");
    qb.push_bind(i_order_id)
        .push(", ")
        .push_bind(s_response_details)
        .push(", ")
        .push_bind(s_response_details_encrypted)
        .push(", ")
        .push_bind(sr_no)
        .push(")");

    tracing::debug!("insert_res_log executing INSERT");
    match qb.build().execute(pool).await {
        Ok(res) if res.rows_affected() > 0 => {
            tracing::debug!(rows = res.rows_affected(), "insert_res_log inserted");
            DbContext::write_ok(json!({ "iOrderId": i_order_id }))
        }
        Ok(_) => {
            tracing::debug!("insert_res_log affected 0 rows");
            DbContext::no_data()
        }
        Err(e) => {
            tracing::debug!(error = ?e, "insert_res_log failed");
            DbContext::error(e.to_string())
        }
    }
}
