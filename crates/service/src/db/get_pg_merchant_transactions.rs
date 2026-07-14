//! Port of `DB/Query/getPgMerchantTransactions.js` — merchant transaction report
//! for a client key over a date range, optionally filtered by status bucket.

use serde::Serialize;
use serde_json::Value;
use sqlx::{FromRow, PgPool, Postgres, QueryBuilder};

use bmspg_common::context::DbContext;

#[derive(Debug, Serialize, FromRow)]
pub struct MerchantTxnRow {
    #[sqlx(rename = "sClientName")]
    #[serde(rename = "sClientName")]
    pub s_client_name: Option<String>,
    #[sqlx(rename = "sOrderNo")]
    #[serde(rename = "sOrderNo")]
    pub s_order_no: Option<String>,
    #[sqlx(rename = "dtOrderTxnDate")]
    #[serde(rename = "dtOrderTxnDate")]
    pub dt_order_txn_date: Option<String>,
    #[sqlx(rename = "sClientOrderId")]
    #[serde(rename = "sClientOrderId")]
    pub s_client_order_id: Option<String>,
    #[sqlx(rename = "sOrderStatus")]
    #[serde(rename = "sOrderStatus")]
    pub s_order_status: Option<String>,
    #[sqlx(rename = "nPayAmount")]
    #[serde(rename = "nPayAmount")]
    pub n_pay_amount: Option<f64>,
    #[sqlx(rename = "sRequestPayMode")]
    #[serde(rename = "sRequestPayMode")]
    pub s_request_pay_mode: Option<String>,
    #[sqlx(rename = "nResponseAmount")]
    #[serde(rename = "nResponseAmount")]
    pub n_response_amount: Option<f64>,
    #[sqlx(rename = "Payment Status")]
    #[serde(rename = "Payment Status")]
    pub payment_status: Option<String>,
    #[sqlx(rename = "sResponsePayMode")]
    #[serde(rename = "sResponsePayMode")]
    pub s_response_pay_mode: Option<String>,
    #[sqlx(rename = "sPgRefTxnId")]
    #[serde(rename = "sPgRefTxnId")]
    pub s_pg_ref_txn_id: Option<String>,
    #[sqlx(rename = "sBankRefTxnId")]
    #[serde(rename = "sBankRefTxnId")]
    pub s_bank_ref_txn_id: Option<String>,
    #[sqlx(rename = "sPgName")]
    #[serde(rename = "sPgName")]
    pub s_pg_name: Option<String>,
    #[sqlx(rename = "sClientKey")]
    #[serde(rename = "sClientKey")]
    pub s_client_key: Option<String>,
    #[sqlx(rename = "iTotalCount")]
    #[serde(rename = "iTotalCount")]
    pub i_total_count: Option<i64>,
}

pub async fn get_pg_merchant_transactions(pool: &PgPool, data: &Value) -> DbContext {
    // These come from validatePGDefaultData("GetTransactions") in Node; read directly.
    let s_client_key = data.get("sClientKey").and_then(Value::as_str);
    let d_from = data.get("dFromDate").and_then(Value::as_str);
    let d_to = data.get("dToDate").and_then(Value::as_str);
    let s_status = data.get("sStatus").and_then(Value::as_str);
    tracing::debug!(has_client_key = s_client_key.is_some(), has_status = s_status.is_some(), "getPgMerchantTransactions entry");

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        r#"SELECT Row_Number() OVER (ORDER BY orderp.orderid DESC) AS "iRowIndex",
            clientname AS "sClientName",
            orderno AS "sOrderNo",
            to_char(ordertxndate, 'DD-Mon-yyyy hh:MI AM') AS "dtOrderTxnDate",
            clientorderid AS "sClientOrderId",
            CASE WHEN orderstatusid = 5 THEN 'Success' WHEN orderstatusid IN (2,3,6) THEN 'Failed' ELSE 'Pending' END AS "sOrderStatus",
            amount::float8 AS "nPayAmount",
            paymode AS "sRequestPayMode",
            resamount::float8 AS "nResponseAmount",
            status AS "Payment Status",
            respaymode AS "sResponsePayMode",
            pgreftxnid AS "sPgRefTxnId",
            bankreftxnid AS "sBankRefTxnId",
            pgname AS "sPgName",
            clientkey AS "sClientKey",
            COUNT(*) OVER () AS "iTotalCount"
        FROM payment.orderp AS orderp
        INNER JOIN payment.mclientdetails AS mclientdetails ON orderp.clientid = mclientdetails.clientid AND mclientdetails.isactive = true
        INNER JOIN payment.istatus AS istatus ON istatus.statusid = orderp.orderstatusid
        INNER JOIN payment.ipaymode ON reqpaymodeid = paymodeid
        LEFT JOIN payment.ipaymentgateway ON orderp.pgid = ipaymentgateway.pgid
        WHERE 0 = 0"#,
    );
    if let Some(v) = s_client_key {
        qb.push(" AND mclientdetails.clientkey = ").push_bind(v.to_string());
    }
    if let Some(v) = d_from {
        qb.push(" AND ordertxndate >= ").push_bind(format!("{v} 12:00:00 AM")).push("::timestamp");
    }
    if let Some(v) = d_to {
        qb.push(" AND ordertxndate <= ").push_bind(format!("{v} 11:59:59 PM")).push("::timestamp");
    }
    if let Some(v) = s_status {
        // Map the status bucket to concrete status ids and bind as an array.
        // istatus.statusid is int4 — the array element type must match (i32).
        let ids: Vec<i32> = match v {
            "Success" => vec![5],
            "Failed" => vec![2, 3, 6],
            "Pending" => vec![1, 4],
            _ => vec![99999],
        };
        qb.push(" AND statusid = ANY(").push_bind(ids).push(")");
    }
    qb.push(" ORDER BY orderp.orderid DESC");

    match qb.build_query_as::<MerchantTxnRow>().fetch_all(pool).await {
        Ok(rows) if rows.is_empty() => DbContext::no_data(),
        Ok(rows) => DbContext::success(serde_json::to_value(&rows).unwrap_or(Value::Null)),
        Err(e) => DbContext::error(e.to_string()),
    }
}
