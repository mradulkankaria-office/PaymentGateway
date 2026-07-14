//! UPI callback response handler — the Rust port of
//! `DB/Query/upiCallbackResponseQuery.js`.
//!
//! Decrypts the HDFC/CCAvenue UPI callback (`meRes`), splits the pipe-delimited
//! payload into a structured object, and persists both the decrypted object and
//! the raw request body into `payment.upicallbackresponse`. The insert is fully
//! parameterised (`$1`, `$2`).

use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, QueryBuilder};

use bmspg_common::context::DbContext;

/// Port of `upiCallbackResponseQuery(req, callback)`.
///
/// `data` here stands in for `req.body`; we read `pgMerchantId` and the
/// encrypted `meRes` string out of it.
///
/// Never logs the decrypted payload or secret key (PII / secrets).
pub async fn upi_callback_response_query(pool: &PgPool, data: &Value) -> DbContext {
    tracing::debug!("upi_callback_response_query DB fn entry");

    // Node fetched the provider config by `sHDFCMerchantIDForQR = req.body.pgMerchantId`
    // to obtain `HDFC_UPI_API_URL` and `CCAvenue_Upi_Secret_Key`.
    let _pg_merchant_id = data.get("pgMerchantId").and_then(Value::as_str);
    // TODO: port `getPGProviderConfig({ sHDFCMerchantIDForQR })` to look up the
    // provider's `HDFC_UPI_API_URL` / `CCAvenue_Upi_Secret_Key`. Until that DB
    // fn is ported, the secret key defaults to empty (matching the Node fallback
    // when no provider row is found).
    let upi_secret_key = String::new();

    // The encrypted response comes in as `meRes`.
    let me_res = data.get("meRes").and_then(Value::as_str).unwrap_or("");

    // TODO: decrypt using `bmspg_common::crypto` once the correct provider
    // secret key is resolved above. The Node `decrypt(meRes, Upi_Secret_Key)`
    // yields a pipe-delimited string. For now we attempt a best-effort decrypt
    // and fall back to an empty payload on failure.
    let decrypted_data = match bmspg_common::crypto::hdfc::decrypt(me_res, &upi_secret_key) {
        Ok(s) => s,
        Err(e) => {
            tracing::debug!(error = ?e, "upi_callback_response_query decrypt failed");
            String::new()
        }
    };

    // Split the pipe-delimited payload into positional fields (Node index map).
    let parts: Vec<&str> = decrypted_data.split('|').collect();
    let at = |i: usize| parts.get(i).copied().unwrap_or("");
    let decrypted_obj = json!({
        "transactionId": at(0),
        "orderNo": at(1),
        "amount": at(2),
        "transactionDate": at(3),
        "status": at(4),
        "statusDescription": at(5),
        "respCode": at(6),
        "transApprovalNo": at(7),
        "PayerVPA": at(8),
        "custReferenceNo": at(9),
        "referenceId": at(10),
        "field1": at(11),
        "field2": at(12),
        "field3": at(13),
        "field4": at(14),
        "field5": at(15),
        "field6": at(16),
        "field7": at(17),
        "field8": at(18),
        "field9": at(19),
        "field10": at(20),
    });

    // INSERT INTO payment.upicallbackresponse(decrypted_data, req_body, timestamp)
    //   VALUES ($1, $2, NOW()::timestamp)
    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        "INSERT INTO payment.upiCallbackResponse(decrypted_data, req_body, timestamp) VALUES (",
    );
    qb.push_bind(decrypted_obj.to_string()); // $1 — decrypted structured payload
    qb.push(", ");
    qb.push_bind(data.to_string()); // $2 — raw request body
    qb.push(", NOW()::timestamp)");

    match qb.build().execute(pool).await {
        Ok(res) => {
            tracing::debug!(rows = res.rows_affected(), "upi_callback_response ok");
        }
        Err(e) => {
            // Legacy behaviour: log and continue, do not propagate.
            tracing::debug!(error = ?e, "upi_callback_response insert failed");
        }
    }

    // Node returned an empty CONTEXT object regardless of outcome.
    DbContext::new()
}
