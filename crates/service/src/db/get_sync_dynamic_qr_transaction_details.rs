//! Port of `DB/Query/getSyncDynamicQRTransactionDetails.js` — encrypted response
//! logs for settled/failed dynamic-QR orders, for the sync service.

use serde::Serialize;
use serde_json::Value;
use sqlx::{FromRow, PgPool, Postgres, QueryBuilder};

use bmspg_common::context::DbContext;

#[derive(Debug, Serialize, FromRow)]
pub struct SyncQrRow {
    #[sqlx(rename = "sRecDetailsEncrypted")]
    #[serde(rename = "sRecDetailsEncrypted")]
    pub s_rec_details_encrypted: Option<String>,
    #[sqlx(rename = "mClientConfigJSON")]
    #[serde(rename = "mClientConfigJSON")]
    pub m_client_config_json: Option<String>,
}

pub async fn get_sync_dynamic_qr_transaction_details(pool: &PgPool, data: &Value) -> DbContext {
    let from_date = data.get("fromDate").and_then(Value::as_str);
    let to_date = data.get("toDate").and_then(Value::as_str);
    let client_order_id = data.get("clientOrderId").and_then(Value::as_i64);
    tracing::debug!(has_range = from_date.is_some() && to_date.is_some(), ?client_order_id, "getSyncDynamicQRTransactionDetails entry");

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        r#"SELECT reslog.recdetailsenc AS "sRecDetailsEncrypted",
            mclientdetails.clientconfigjson AS "mClientConfigJSON"
        FROM payment.orderp orderp
        INNER JOIN payment.ordert ordert ON orderp.orderid = ordert.orderid AND orderp.maxordersrno = ordert.ordersrno
        INNER JOIN payment.reslog reslog ON orderp.orderid = reslog.orderid AND orderp.maxordersrno = reslog.srno AND reslog.srno != 1
        INNER JOIN payment.mclientdetails ON orderp.clientid = mclientdetails.clientid
        WHERE orderp.orderstatusid IN (5,6) AND orderp.isdynamicqr = true"#,
    );
    if client_order_id.is_none() {
        if let (Some(f), Some(t)) = (from_date, to_date) {
            qb.push(" AND ordert.updatedatetime >= ").push_bind(f.to_string()).push("::timestamp");
            qb.push(" AND ordert.updatedatetime <= ").push_bind(t.to_string()).push("::timestamp");
        }
    }
    if let Some(oid) = client_order_id {
        qb.push(" AND orderp.orderid = ").push_bind(oid);
    }
    qb.push(" ORDER BY ordert.updatedatetime");

    match qb.build_query_as::<SyncQrRow>().fetch_all(pool).await {
        Ok(rows) if rows.is_empty() => DbContext::no_data(),
        Ok(rows) => DbContext::success(serde_json::to_value(&rows).unwrap_or(Value::Null)),
        Err(e) => DbContext::error(e.to_string()),
    }
}
