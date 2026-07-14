//! Port of `DB/Query/getPaymentGatewayOrderStatus.js` — map internal status ⇄
//! gateway status via the status link tables.

use serde::Serialize;
use serde_json::Value;
use sqlx::{FromRow, PgPool, Postgres, QueryBuilder};

use bmspg_common::context::DbContext;

// Schema: istatus.statusid, ipgstatus.pgstatusid and ipgstatus.pgid are ALL int4.
// (`iTotalCount` stays i64 — COUNT(*) OVER () returns bigint.)
#[derive(Debug, Serialize, FromRow)]
pub struct OrderStatusRow {
    #[sqlx(rename = "iStatusId")]
    #[serde(rename = "iStatusId")]
    pub i_status_id: i32,
    #[sqlx(rename = "sStatus")]
    #[serde(rename = "sStatus")]
    pub s_status: Option<String>,
    #[sqlx(rename = "iPgStatusId")]
    #[serde(rename = "iPgStatusId")]
    pub i_pg_status_id: Option<i32>,
    #[sqlx(rename = "sPgStatus")]
    #[serde(rename = "sPgStatus")]
    pub s_pg_status: Option<String>,
    #[sqlx(rename = "iPgId")]
    #[serde(rename = "iPgId")]
    pub i_pg_id: Option<i32>,
    #[sqlx(rename = "iTotalCount")]
    #[serde(rename = "iTotalCount")]
    pub i_total_count: Option<i64>,
}

pub async fn get_payment_gateway_order_status(pool: &PgPool, data: &Value) -> DbContext {
    let i_limit = data.get("iLimit").and_then(Value::as_i64).unwrap_or(-1);
    let i_page_no = data.get("iPageNo").and_then(Value::as_i64).unwrap_or(0);
    let i_status_id = data.get("iStatusId").and_then(Value::as_i64);
    let s_status = data.get("sStatus").and_then(Value::as_str);
    let i_pg_status_id = data.get("iPgStatusId").and_then(Value::as_i64);
    let s_pg_status = data.get("sPgStatus").and_then(Value::as_str);
    let i_pg_id = data.get("iPgId").and_then(Value::as_i64);
    tracing::debug!(?i_pg_id, has_pg_status = s_pg_status.is_some(), "getPaymentGatewayOrderStatus entry");

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        r#"SELECT Row_Number() OVER (ORDER BY istatus.statusid DESC) AS "iRowIndex",
            istatus.statusid AS "iStatusId",
            istatus.status AS "sStatus",
            ipgstatus.pgstatusid AS "iPgStatusId",
            ipgstatus.pgstatus AS "sPgStatus",
            ipgstatus.pgid AS "iPgId",
            COUNT(*) OVER () AS "iTotalCount"
        FROM payment.istatus AS istatus
        INNER JOIN payment.ipgstatuslink AS ipgstatuslink ON istatus.statusid = ipgstatuslink.statusid
        INNER JOIN payment.ipgstatus AS ipgstatus ON ipgstatuslink.pgstatusid = ipgstatus.pgstatusid
        WHERE 0 = 0"#,
    );
    // All three id columns are int4 — bind as i32 so sqlx's strict type check passes.
    if let Some(v) = i_status_id {
        qb.push(" AND istatus.statusid = ").push_bind(v as i32);
    }
    if let Some(v) = s_status {
        qb.push(" AND istatus.status = ").push_bind(v.to_string());
    }
    if let Some(v) = i_pg_status_id {
        qb.push(" AND ipgstatus.pgstatusid = ").push_bind(v as i32);
    }
    if let Some(v) = s_pg_status {
        // Node compared against upper(sPgStatus); bind and uppercase in SQL.
        qb.push(" AND ipgstatus.pgstatus = upper(").push_bind(v.to_string()).push(")");
    }
    if let Some(v) = i_pg_id {
        qb.push(" AND ipgstatus.pgid = ").push_bind(v as i32);
    }
    qb.push(" ORDER BY istatus.statusid LIMIT ");
    if i_limit < 0 {
        qb.push("ALL");
    } else {
        qb.push_bind(i_limit);
    }
    qb.push(" OFFSET ").push_bind(i_page_no.max(0));

    match qb.build_query_as::<OrderStatusRow>().fetch_all(pool).await {
        Ok(rows) if rows.is_empty() => DbContext::no_data(),
        Ok(rows) => DbContext::success(serde_json::to_value(&rows).unwrap_or(Value::Null)),
        Err(e) => DbContext::error(e.to_string()),
    }
}
