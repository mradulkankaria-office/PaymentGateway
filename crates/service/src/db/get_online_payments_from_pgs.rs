//! Port of `DB/Query/getOnlinePaymentsFromPGS.js` — online payments in a period
//! for a pg / sub-account, with a from/to date validation.

use serde::Serialize;
use serde_json::Value;
use sqlx::{FromRow, PgPool, Postgres, QueryBuilder};

use bmspg_common::context::DbContext;

#[derive(Debug, Serialize, FromRow)]
pub struct OnlinePaymentRow {
    #[sqlx(rename = "pgautomaxid")]
    #[serde(rename = "pgAutoMaxID")]
    pub pg_auto_max_id: Option<String>,
    pub clientorderid: Option<String>,
    // orderp.ordertxndate is `timestamp with time zone` -> DateTime<Utc>, not NaiveDateTime.
    pub ordertxndate: Option<chrono::DateTime<chrono::Utc>>,
    pub amount: Option<f64>,
    pub reqconveniencefee: Option<f64>,
    pub amtwithconventfee: Option<f64>,
    pub paymentmode: Option<String>,
    pub orderstatus: Option<String>,
    // TODO: confirm ordert.updatedatetime is also timestamptz (pending ordert schema).
    pub updatedatetime: Option<chrono::DateTime<chrono::Utc>>,
    pub merchantid: Option<String>,
}

pub async fn get_online_payments_from_pgs(pool: &PgPool, data: &Value) -> DbContext {
    let i_pg_id = data.get("iPgId").and_then(Value::as_i64);
    let s_sub_account_id = data.get("sSubAccountId").and_then(Value::as_str);
    let t_from = data.get("tFromPeriod").and_then(Value::as_str);
    let t_to = data.get("tToPeriod").and_then(Value::as_str);
    tracing::debug!(?i_pg_id, has_sub_account = s_sub_account_id.is_some(), "getOnlinePaymentsFromPGS entry");

    // Basic presence validation (Node also checked date validity / ordering).
    let (Some(from), Some(to)) = (t_from, t_to) else {
        return DbContext::error("From Period / To Period are required");
    };

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        r#"SELECT orderno AS pgautomaxid, clientorderid, ordertxndate,
            amount::float8 AS amount, reqconveniencefee::float8 AS reqconveniencefee,
            (amount + reqconveniencefee)::float8 AS amtwithconventfee,
            paymode.paymode AS paymentmode, status.status AS orderstatus,
            t.updatedatetime, COALESCE(plink.uniquemerchantid, '') AS merchantid
        FROM payment.orderp o
        INNER JOIN payment.ordert t ON t.orderid = o.orderid AND t.ordersrno = o.maxordersrno
        INNER JOIN payment.istatus AS status ON status.statusid = o.orderstatusid
        INNER JOIN payment.mclientdetails AS mClient ON mclient.clientid = o.clientid AND mclient.isactive = true
        LEFT JOIN payment.mclientpgproviderlink AS plink ON plink.clientid = mclient.clientid AND plink.pgproviderid = o.pgproviderid
        LEFT JOIN payment.ipaymode AS paymode ON paymode.paymodeid = COALESCE(o.reqpaymodeid, 0)
        WHERE 0 = 0"#,
    );
    if let Some(v) = i_pg_id {
        if v > 0 {
            // orderp.pgid is int4.
            qb.push(" AND o.pgid = ").push_bind(v as i32);
        }
    }
    if let Some(v) = s_sub_account_id {
        qb.push(" AND mclient.clientkey = ").push_bind(v.to_string());
    }
    qb.push(" AND o.ordertxndate::timestamp > ").push_bind(from.to_string()).push("::timestamp");
    qb.push(" AND o.ordertxndate::timestamp <= ").push_bind(to.to_string()).push("::timestamp");
    qb.push(" ORDER BY orderno ASC");

    match qb.build_query_as::<OnlinePaymentRow>().fetch_all(pool).await {
        Ok(rows) if rows.is_empty() => DbContext::no_data(),
        Ok(rows) => DbContext::success(serde_json::to_value(&rows).unwrap_or(Value::Null)),
        Err(e) => DbContext::error(e.to_string()),
    }
}
