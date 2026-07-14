//! Data access for the pay-mode lookup — the Rust port of
//! `DB/Query/getPaymentGatewayPayMode.js`.
//!
//! The Node version string-concatenated filter values straight into SQL. Here
//! every dynamic value is a bound parameter via `QueryBuilder::push_bind`, which
//! removes the legacy SQL-injection risk. The `WHERE 0 = 0` seed is preserved so
//! each optional filter can be appended as ` AND ...`.

use serde::Serialize; // JSON serialization derive trait
use serde_json::Value; // dynamic request/response payloads (Node-style)
use sqlx::{FromRow, PgPool, Postgres, QueryBuilder}; // row mapping + dynamic query building

use bmspg_common::context::DbContext; // shared result envelope
use bmspg_common::criteria::j_criteria_handler; // jCriteriaHandler stand-in

/// A single pay-mode / rate row. Mirrors the SELECT aliases of the Node query.
#[derive(Debug, Serialize, FromRow)]
pub struct PayModeRow {
    // `Row_Number()` / `COUNT(*) OVER ()` are bigint -> i64.
    #[sqlx(rename = "iRowIndex")]
    #[serde(rename = "iRowIndex")]
    pub i_row_index: i64,
    #[sqlx(rename = "iPayModeId")]
    #[serde(rename = "iPayModeId")]
    pub i_pay_mode_id: i32,
    #[sqlx(rename = "sPayMode")]
    #[serde(rename = "sPayMode")]
    pub s_pay_mode: Option<String>,
    #[sqlx(rename = "sPayModeDescription")]
    #[serde(rename = "sPayModeDescription")]
    pub s_pay_mode_description: Option<String>,
    #[sqlx(rename = "sIconName")]
    #[serde(rename = "sIconName")]
    pub s_icon_name: Option<String>,
    // mpaymodepgproviderlink.pgproviderid is int8, NOT int4.
    #[sqlx(rename = "iPgProviderId")]
    #[serde(rename = "iPgProviderId")]
    pub i_pg_provider_id: Option<i64>,
    #[sqlx(rename = "sPayModeCode")]
    #[serde(rename = "sPayModeCode")]
    pub s_pay_mode_code: Option<String>,
    #[sqlx(rename = "sPayModeIcon")]
    #[serde(rename = "sPayModeIcon")]
    pub s_pay_mode_icon: Option<String>,
    #[sqlx(rename = "sMobPayModeCode")]
    #[serde(rename = "sMobPayModeCode")]
    pub s_mob_pay_mode_code: Option<String>,
    // pgratep.rateid is int8 NOT NULL.
    #[sqlx(rename = "iRateId")]
    #[serde(rename = "iRateId")]
    pub i_rate_id: i64,
    // pgratep.creationdate is `timestamp with time zone`.
    #[sqlx(rename = "tCreationDate")]
    #[serde(rename = "tCreationDate")]
    pub t_creation_date: Option<chrono::DateTime<chrono::Utc>>,
    // pgratep.clientid is int8.
    #[sqlx(rename = "iClientId")]
    #[serde(rename = "iClientId")]
    pub i_client_id: Option<i64>,
    #[sqlx(rename = "iSeqNo")]
    #[serde(rename = "iSeqNo")]
    pub i_seq_no: Option<i32>,
    #[sqlx(rename = "bIsActive")]
    #[serde(rename = "bIsActive")]
    pub b_is_active: Option<bool>,
    #[sqlx(rename = "iTotalCount")]
    #[serde(rename = "iTotalCount")]
    pub i_total_count: i64,
}

// Static SELECT skeleton. `r#"..."#` keeps the double-quoted SQL aliases readable.
// The trailing `WHERE 0 = 0 AND pgratep.isactive = true` is the always-true seed
// so optional filters below can simply be appended as ` AND ...`.
const BASE_SQL: &str = r#"
    SELECT
        Row_Number() OVER (ORDER BY mpaymodepgproviderlink.pgproviderid DESC) AS "iRowIndex",
        ipaymode.paymodeid                     AS "iPayModeId",
        ipaymode.paymode                       AS "sPayMode",
        ipaymode.paymodedescription            AS "sPayModeDescription",
        ipaymode.iconname                      AS "sIconName",
        mpaymodepgproviderlink.pgproviderid    AS "iPgProviderId",
        mpaymodepgproviderlink.paymodecode     AS "sPayModeCode",
        mpaymodepgproviderlink.paymodeicon     AS "sPayModeIcon",
        mpaymodepgproviderlink.mobpaymodecode  AS "sMobPayModeCode",
        pgratep.rateid                         AS "iRateId",
        pgratep.creationdate                   AS "tCreationDate",
        pgratep.clientid                       AS "iClientId",
        pgratep.seqno                          AS "iSeqNo",
        pgratep.isactive                       AS "bIsActive",
        COUNT(*) OVER ()                       AS "iTotalCount"
    FROM payment.ipaymode AS ipaymode
    INNER JOIN payment.mpaymodepgproviderlink AS mpaymodepgproviderlink
        ON ipaymode.paymodeid = mpaymodepgproviderlink.paymodeid
    INNER JOIN payment.pgratep AS pgratep
        ON ipaymode.paymodeid = pgratep.paymodeid
    INNER JOIN payment.pgratet
        ON pgratep.rateid = pgratet.rateid
        AND pgratep.pgproviderid = mpaymodepgproviderlink.pgproviderid
    WHERE 0 = 0 AND pgratep.isactive = true
"#;

/// Port of `DB/Query/getPaymentGatewayPayMode.js`.
pub async fn get_payment_gateway_pay_mode(pool: &PgPool, data: &Value) -> DbContext {
    // Read optional filters out of the dynamic body (like Node's `DefaultData`).
    let i_pg_provider_id = data.get("iPgProviderId").and_then(Value::as_i64);
    let i_client_id = data.get("iClientId").and_then(Value::as_i64);
    // `iLimit` defaults to -1 (unbounded); `iPageNo` to 0.
    let i_limit = data.get("iLimit").and_then(Value::as_i64).unwrap_or(-1);
    let i_page_no = data.get("iPageNo").and_then(Value::as_i64).unwrap_or(0);

    tracing::debug!(
        ?i_pg_provider_id,
        ?i_client_id,
        i_limit,
        i_page_no,
        "get_payment_gateway_pay_mode DB fn entry"
    );

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(BASE_SQL);

    if let Some(pg_provider_id) = i_pg_provider_id {
        qb.push(" AND mpaymodepgproviderlink.pgproviderid = ")
            .push_bind(pg_provider_id);
    }
    if let Some(client_id) = i_client_id {
        qb.push(" AND pgratep.clientid = ").push_bind(client_id);
    }

    // jCriteriaHandler stand-in — currently returns empty fragments.
    // TODO: apply `criteria.s_criteria` as bound clauses once the grammar is known.
    let _criteria = j_criteria_handler(data.get("jCriteria"));

    qb.push(" ORDER BY pgratep.seqno");
    if i_limit > 0 {
        qb.push(" LIMIT ").push_bind(i_limit);
    }
    qb.push(" OFFSET ").push_bind(i_page_no.max(0));

    tracing::debug!("get_payment_gateway_pay_mode executing DB query");
    match qb.build_query_as::<PayModeRow>().fetch_all(pool).await {
        Ok(rows) if rows.is_empty() => {
            tracing::debug!("get_payment_gateway_pay_mode no rows");
            DbContext::no_data()
        }
        Ok(rows) => {
            tracing::debug!(rows = rows.len(), "get_payment_gateway_pay_mode rows fetched");
            DbContext::success(serde_json::to_value(&rows).unwrap_or(Value::Null))
        }
        Err(e) => {
            tracing::debug!(error = ?e, "get_payment_gateway_pay_mode query failed");
            DbContext::error(e.to_string())
        }
    }
}
