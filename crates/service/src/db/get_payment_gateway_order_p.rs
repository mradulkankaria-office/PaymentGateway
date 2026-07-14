//! Port of `DB/Query/getPaymentGatewayOrderP.js` — fetch PGS order(s) from
//! `payment.orderp` with the derived status / mark-failed columns.
//!
//! Every legacy filter that was string-interpolated is now a bound parameter.

use serde::Serialize;
use serde_json::Value;
use sqlx::{FromRow, PgPool, Postgres, QueryBuilder};

use bmspg_common::context::DbContext;

/// One order row. Numeric columns are cast to `float8` in SQL so they map to f64
/// without needing sqlx's decimal feature.
#[derive(Debug, Serialize, FromRow)]
pub struct OrderPRow {
    #[sqlx(rename = "iOrderId")]
    #[serde(rename = "iOrderId")]
    pub i_order_id: i64,
    #[sqlx(rename = "sOrderNo")]
    #[serde(rename = "sOrderNo")]
    pub s_order_no: Option<String>,
    #[sqlx(rename = "sClientOrderId")]
    #[serde(rename = "sClientOrderId")]
    pub s_client_order_id: Option<String>,
    #[sqlx(rename = "nPayAmount")]
    #[serde(rename = "nPayAmount")]
    pub n_pay_amount: Option<f64>,
    #[sqlx(rename = "nConvenienceFee")]
    #[serde(rename = "nConvenienceFee")]
    pub n_convenience_fee: Option<f64>,
    #[sqlx(rename = "iClientId")]
    #[serde(rename = "iClientId")]
    pub i_client_id: Option<i64>,
    #[sqlx(rename = "sEmailId")]
    #[serde(rename = "sEmailId")]
    pub s_email_id: Option<String>,
    #[sqlx(rename = "sMobileNo")]
    #[serde(rename = "sMobileNo")]
    pub s_mobile_no: Option<String>,
    #[sqlx(rename = "nResponseAmount")]
    #[serde(rename = "nResponseAmount")]
    pub n_response_amount: Option<f64>,
    #[sqlx(rename = "sResponsePayMode")]
    #[serde(rename = "sResponsePayMode")]
    pub s_response_pay_mode: Option<String>,
    #[sqlx(rename = "sPgRefTxnId")]
    #[serde(rename = "sPgRefTxnId")]
    pub s_pg_ref_txn_id: Option<String>,
    #[sqlx(rename = "sBankRefTxnId")]
    #[serde(rename = "sBankRefTxnId")]
    pub s_bank_ref_txn_id: Option<String>,
    // orderstatusid is int4 in the schema -> i32 (sqlx is strict about int width).
    #[sqlx(rename = "iOrderStatusId")]
    #[serde(rename = "iOrderStatusId")]
    pub i_order_status_id: Option<i32>,
    #[sqlx(rename = "sOrderStatus")]
    #[serde(rename = "sOrderStatus")]
    pub s_order_status: Option<String>,
    // pgid is int4; pgproviderid is int8.
    #[sqlx(rename = "iPgId")]
    #[serde(rename = "iPgId")]
    pub i_pg_id: Option<i32>,
    #[sqlx(rename = "iPgProviderId")]
    #[serde(rename = "iPgProviderId")]
    pub i_pg_provider_id: Option<i64>,
    #[sqlx(rename = "bIsDynamicQr")]
    #[serde(rename = "bIsDynamicQr")]
    pub b_is_dynamic_qr: Option<bool>,
    #[sqlx(rename = "sPgName")]
    #[serde(rename = "sPgName")]
    pub s_pg_name: Option<String>,
    #[sqlx(rename = "sExtraParam")]
    #[serde(rename = "sExtraParam")]
    pub s_extra_param: Option<String>,
    #[sqlx(rename = "sClientName")]
    #[serde(rename = "sClientName")]
    pub s_client_name: Option<String>,
    #[sqlx(rename = "sClientLogo")]
    #[serde(rename = "sClientLogo")]
    pub s_client_logo: Option<String>,
    #[sqlx(rename = "sClientCompName")]
    #[serde(rename = "sClientCompName")]
    pub s_client_comp_name: Option<String>,
    #[sqlx(rename = "sClientConfigJson")]
    #[serde(rename = "sClientConfigJson")]
    pub s_client_config_json: Option<String>,
    // reqpaymodeid is int4 in the schema.
    #[sqlx(rename = "iReqPayModeId")]
    #[serde(rename = "iReqPayModeId")]
    pub i_req_pay_mode_id: Option<i32>,
    #[sqlx(rename = "bMarkFailed")]
    #[serde(rename = "bMarkFailed")]
    pub b_mark_failed: Option<bool>,
    #[sqlx(rename = "iTotalCount")]
    #[serde(rename = "iTotalCount")]
    pub i_total_count: Option<i64>,
    // Present as NULL unless `checkIsEntryExist` requested it (see below).
    #[sqlx(rename = "sRecDetailsEnc")]
    #[serde(rename = "sRecDetailsEnc")]
    pub s_rec_details_enc: Option<String>,
}

fn env_i64(name: &str, default: i64) -> i64 {
    std::env::var(name).ok().and_then(|s| s.parse().ok()).unwrap_or(default)
}

pub async fn get_payment_gateway_order_p(pool: &PgPool, data: &Value) -> DbContext {
    let i_limit = data.get("iLimit").and_then(Value::as_i64).unwrap_or(-1);
    let i_page_no = data.get("iPageNo").and_then(Value::as_i64).unwrap_or(0);
    let i_client_id = data.get("iClientId").and_then(Value::as_i64);
    let i_order_id = data.get("iOrderId").and_then(Value::as_i64);
    let s_client_order_id = data.get("sClientOrderId").and_then(Value::as_str);
    let s_order_no = data.get("sOrderNo").and_then(Value::as_str);
    let s_pg_ref_txn_id = data.get("sPgRefTxnId").and_then(Value::as_str);
    let i_order_status_id = data.get("iOrderStatusId").and_then(Value::as_i64);
    let b_is_dynamic_qr = data.get("bIsDynamicQr").and_then(Value::as_bool);
    let is_call_by_sync = data.get("isCallBySyncService").and_then(Value::as_bool).unwrap_or(false);
    let check_is_entry_exist = data.get("checkIsEntryExist").and_then(Value::as_bool).unwrap_or(false);
    let arr_order_no: Vec<String> = data
        .get("arrOrderNo")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();

    tracing::debug!(?i_client_id, ?i_order_id, has_order_no = s_order_no.is_some(), is_call_by_sync, "getPaymentGatewayOrderP entry");

    let created_timeout = env_i64("CREATED_TIMEOUT", 60);
    let initiated_timeout = env_i64("INITIATED_TIMEOUT", 60);
    let failed_check_time = env_i64("FAILED_CHECK_TIME", 60);

    // Build the SELECT. The bMarkFailed CASE and the optional reslog column vary,
    // so we assemble the projection dynamically (but bind all values).
    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        r#"SELECT
            ROW_NUMBER() OVER (ORDER BY orderp.orderid DESC) AS "iRowIndex",
            orderp.orderid AS "iOrderId",
            orderno AS "sOrderNo",
            clientorderid AS "sClientOrderId",
            amount::float8 AS "nPayAmount",
            reqconveniencefee::float8 AS "nConvenienceFee",
            orderp.clientid AS "iClientId",
            emailid AS "sEmailId",
            mobileno AS "sMobileNo",
            resamount::float8 AS "nResponseAmount",
            COALESCE(respaymode, ipaymode.paymode) AS "sResponsePayMode",
            pgreftxnid AS "sPgRefTxnId",
            bankreftxnid AS "sBankRefTxnId",
            orderstatusid AS "iOrderStatusId",
            CASE WHEN orderstatusid = 5 THEN 'Success'
                 WHEN orderstatusid IN (2,3,6) THEN 'Failed'
                 ELSE 'Pending' END AS "sOrderStatus",
            orderp.pgid AS "iPgId",
            orderp.pgproviderid AS "iPgProviderId",
            isdynamicqr AS "bIsDynamicQr",
            pgname AS "sPgName",
            extraparam AS "sExtraParam",
            clientname AS "sClientName",
            clientlogo AS "sClientLogo",
            clientcompname AS "sClientCompName",
            clientconfigjson AS "sClientConfigJson",
            reqpaymodeid AS "iReqPayModeId",
            CASE orderstatusid
                 WHEN 1 THEN EXTRACT(EPOCH FROM NOW() - ordertxndate) / 60 > "#,
    );
    qb.push_bind(created_timeout);
    qb.push(" WHEN 4 THEN EXTRACT(EPOCH FROM NOW() - ordertxndate) / 60 > ");
    qb.push_bind(initiated_timeout);
    qb.push(r#" ELSE false END AS "bMarkFailed", COUNT(*) OVER () AS "iTotalCount", "#);
    // Optional reslog column — always projected (NULL when not requested) so the
    // FromRow struct shape is stable.
    if check_is_entry_exist {
        qb.push(r#" reslog.recdetailsenc AS "sRecDetailsEnc" "#);
    } else {
        qb.push(r#" NULL::text AS "sRecDetailsEnc" "#);
    }
    qb.push(
        r#" FROM payment.orderp AS orderp
            INNER JOIN payment.mclientdetails AS mclientdetails
                ON orderp.clientid = mclientdetails.clientid AND mclientdetails.isactive = true
            LEFT JOIN payment.ipaymentgateway ON orderp.pgid = ipaymentgateway.pgid
            LEFT JOIN payment.ipaymode ipaymode ON ipaymode.paymodeid = orderp.reqpaymodeid "#,
    );
    if check_is_entry_exist {
        qb.push(" INNER JOIN payment.reslog reslog ON reslog.orderid = orderp.orderid AND reslog.srno = 1 ");
    }
    qb.push(" WHERE 0 = 0");

    if let Some(dyn_qr) = b_is_dynamic_qr {
        qb.push(" AND COALESCE(orderp.isdynamicqr, false) = ").push_bind(dyn_qr);
    }
    if let Some(v) = i_client_id {
        qb.push(" AND orderp.clientid = ").push_bind(v);
    }
    if let Some(v) = i_order_id {
        qb.push(" AND orderp.orderid = ").push_bind(v);
    }
    if let Some(v) = s_client_order_id {
        qb.push(" AND orderp.clientorderid = ").push_bind(v.to_string());
    }
    if let Some(v) = s_order_no {
        qb.push(" AND orderp.orderno = ").push_bind(v.to_string());
    }
    if let Some(v) = s_pg_ref_txn_id {
        qb.push(" AND orderp.pgreftxnid = ").push_bind(v.to_string());
    }
    if !arr_order_no.is_empty() {
        qb.push(" AND orderp.orderno = ANY(").push_bind(arr_order_no).push(")");
    }
    if is_call_by_sync {
        qb.push(
            " AND (orderp.orderstatusid IN (4,1) OR (orderp.orderstatusid = 6 AND CAST(orderp.ordertxndate AS DATE) = CURRENT_DATE AND CURRENT_TIMESTAMP >= (CURRENT_DATE + INTERVAL '1 day' - make_interval(mins => ",
        )
        .push_bind(failed_check_time as i32)
        .push("))))");
    }
    if let Some(v) = i_order_status_id {
        // orderstatusid is int4 — bind as i32 so the types line up.
        qb.push(" AND orderp.orderstatusid = ").push_bind(v as i32);
    }
    qb.push(" ORDER BY orderp.orderid LIMIT ");
    // -1 => unbounded (use a large bound); OFFSET clamped to >= 0.
    if i_limit < 0 {
        qb.push("ALL");
    } else {
        qb.push_bind(i_limit);
    }
    qb.push(" OFFSET ").push_bind(i_page_no.max(0));

    match qb.build_query_as::<OrderPRow>().fetch_all(pool).await {
        Ok(rows) if rows.is_empty() => {
            // Legacy used code 247 for "no order rows"; map to no_data envelope.
            tracing::debug!("getPaymentGatewayOrderP no rows");
            DbContext::no_data()
        }
        Ok(rows) => {
            tracing::debug!(rows = rows.len(), "getPaymentGatewayOrderP rows");
            DbContext::success(serde_json::to_value(&rows).unwrap_or(Value::Null))
        }
        Err(e) => {
            tracing::debug!(error = ?e, "getPaymentGatewayOrderP failed");
            DbContext::error(e.to_string())
        }
    }
}
