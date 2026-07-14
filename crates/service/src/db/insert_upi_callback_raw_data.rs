//! Raw UPI callback capture — the Rust port of
//! `DB/Query/insertUpiCallBackRawData.js`.
//!
//! Stores the entire inbound callback body verbatim into
//! `payment.upicallbackrawdata` for later replay/debugging. The Node version
//! parameterised the payload via `$1`; we do the same through `push_bind`.

use serde_json::Value;
use sqlx::{PgPool, Postgres, QueryBuilder};

use bmspg_common::context::DbContext;

/// Port of `insertUpiCallBackRawDataQuery(req, callback)`.
///
/// The Node signature took `req` and stored `JSON.stringify(req.body)`. Here the
/// caller passes the raw body as `data`; we serialise it to a JSON string and
/// bind it as the single `rawbody` value.
///
/// The legacy function returned an empty CONTEXT `{}` and swallowed errors
/// (log-and-continue). We mirror that: a neutral `DbContext` on success, and we
/// only log — never fail the caller — on a DB error.
pub async fn insert_upi_callback_raw_data_query(pool: &PgPool, data: &Value) -> DbContext {
    tracing::debug!("insert_upi_callback_raw_data DB fn entry");

    // Node stored `JSON.stringify(req.body)`. We take the whole `data` payload as
    // the body. `to_string()` gives the compact JSON representation.
    let raw_body = data.to_string();

    // INSERT INTO payment.upicallbackrawdata(rawbody) VALUES ($1)
    let mut qb: QueryBuilder<Postgres> =
        QueryBuilder::new("INSERT INTO payment.upicallbackrawdata(rawbody) VALUES (");
    qb.push_bind(raw_body); // bound, never string-built
    qb.push(")");

    match qb.build().execute(pool).await {
        Ok(res) => {
            tracing::debug!(rows = res.rows_affected(), "insert_upi_callback_raw_data ok");
        }
        Err(e) => {
            // Legacy behaviour: log and continue, do not propagate.
            tracing::debug!(error = ?e, "insert_upi_callback_raw_data insert failed");
        }
    }

    // Node returned an empty CONTEXT object regardless of outcome.
    DbContext::new()
}
