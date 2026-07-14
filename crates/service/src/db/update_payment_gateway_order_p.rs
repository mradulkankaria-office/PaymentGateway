//! Port of `DB/Query/updatePaymentGatewayOrderP.js` — update provider/pay-mode/
//! convenience-fee/QR-expiry on an order (used by the UPI QR flow).

use serde_json::Value;
use sqlx::PgPool;

use bmspg_common::context::DbContext;

pub async fn update_payment_gateway_order_p(pool: &PgPool, data: &Value) -> DbContext {
    let i_client_id = data.get("iClientId").and_then(Value::as_i64);
    let i_order_id = data.get("iOrderId").and_then(Value::as_i64);
    let i_pg_provider_id = data.get("iPgProviderId").and_then(Value::as_i64);
    let i_pay_mode_id = data.get("iPayModeId").and_then(Value::as_i64);
    let n_convenience_fee = data
        .get("nConvenienceFee")
        .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
    let dt_expiry_date = data.get("dtExpiryDate").and_then(Value::as_str);
    let s_order_no = data.get("sOrderNo").and_then(Value::as_str);
    tracing::debug!(?i_order_id, ?i_client_id, "updatePaymentGatewayOrderP entry");

    // Fully parameterized (Node interpolated every value). Explicit casts keep the
    // bound Rust types (i64/f64/&str) compatible with the real column types:
    //   pgproviderid int8 | reqpaymodeid int4 | reqconveniencefee numeric(18,2)
    //   qrexpirydate timestamptz | orderid int8 | orderno text | clientid int8
    let sql = r#"UPDATE payment.orderp
        SET pgproviderid = $1,
            reqpaymodeid = $2::int,
            reqconveniencefee = $3::numeric,
            qrexpirydate = $4::timestamptz
        WHERE orderid = $5 AND orderno = $6 AND clientid = $7"#;

    match sqlx::query(sql)
        .bind(i_pg_provider_id)
        .bind(i_pay_mode_id)
        .bind(n_convenience_fee)
        .bind(dt_expiry_date) // Option<&str>; NULL when absent
        .bind(i_order_id)
        .bind(s_order_no)
        .bind(i_client_id)
        .execute(pool)
        .await
    {
        Ok(res) if res.rows_affected() > 0 => DbContext::success(Value::Null),
        Ok(_) => DbContext::no_data(),
        Err(e) => {
            tracing::debug!(error = ?e, "updatePaymentGatewayOrderP failed");
            DbContext::error(e.to_string())
        }
    }
}
