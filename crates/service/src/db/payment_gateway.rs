//! Data access for the payment-gateway lookup — the Rust port of
//! `DB/Query/getPaymentGateway.js`.
//!
//! The Node version string-concatenated user input straight into SQL (a real
//! injection risk). Here every filter is a bound parameter via `QueryBuilder`.

use serde::Serialize; // JSON serialization derive trait
use serde_json::Value; // dynamic request/response payloads (Node-style)
use sqlx::{FromRow, PgPool, Postgres, QueryBuilder}; // row mapping + dynamic query building

use bmspg_common::context::DbContext; // shared result envelope

// ---------------------------------------------------------------------------
// CONVENTION (followed by every db/*.rs module in this crate):
//   pub async fn <name>(pool: &PgPool, data: &Value) -> DbContext
// Inputs are read out of the dynamic `data` JSON (mirroring the Node `req.body`);
// every dynamic value is bound via `QueryBuilder::push_bind` (never string-built),
// and the result is returned as a `DbContext` { messagecode, message, data }.
// ---------------------------------------------------------------------------

/// A single payment-gateway / client row. A representative subset of the legacy
/// projection — extend as the full contract is ported.
// `Serialize` -> can be turned into JSON for the response. `FromRow` -> sqlx can
// build this struct directly from a DB result row.
#[derive(Debug, Serialize, FromRow)]
pub struct PaymentGatewayRow {
    // `#[sqlx(rename)]` matches the SQL column alias; `#[serde(rename)]` sets the
    // outgoing JSON key. Both are needed because the two systems map names
    // independently.
    // Schema: ipaymentgateway.pgid int4 NOT NULL | pgname varchar NOT NULL
    #[sqlx(rename = "iPgId")]
    #[serde(rename = "iPgId")]
    pub i_pg_id: i32,
    #[sqlx(rename = "sPgName")]
    #[serde(rename = "sPgName")]
    pub s_pg_name: String,
    // mpgproviderconfig.pgproviderid is int8 (NOT int4).
    #[sqlx(rename = "iPgProviderId")]
    #[serde(rename = "iPgProviderId")]
    pub i_pg_provider_id: i64,
    // mclientdetails.clientid is int8 NOT NULL.
    #[sqlx(rename = "iClientId")]
    #[serde(rename = "iClientId")]
    pub i_client_id: i64,
    // clientname is NULLABLE in the schema.
    #[sqlx(rename = "sClientName")]
    #[serde(rename = "sClientName")]
    pub s_client_name: Option<String>,
    // Nullable columns map to `Option<String>` (`None` when SQL NULL).
    #[sqlx(rename = "sPgConfigJson")]
    #[serde(rename = "sPgConfigJson")]
    pub s_pg_config_json: Option<String>,
    #[sqlx(rename = "sUniqueMerchantId")]
    #[serde(rename = "sUniqueMerchantId")]
    pub s_unique_merchant_id: Option<String>,
}

// The static SELECT skeleton. `r#"..."#` is a raw string literal: backslashes
// and quotes need no escaping, so the double-quoted SQL column aliases stay
// readable. Filters are appended dynamically (and safely) in the fn below.
// The trailing `WHERE 0 = 0` is an always-true seed so every added filter can
// simply be `AND ...` without special-casing the first one.
const BASE_SQL: &str = r#"
    SELECT
        ipaymentgateway.pgid              AS "iPgId",
        ipaymentgateway.pgname            AS "sPgName",
        mpgproviderconfig.pgproviderid    AS "iPgProviderId",
        mclientdetails.clientid           AS "iClientId",
        mclientdetails.clientname         AS "sClientName",
        mpgproviderconfig.pgconfigjson::text AS "sPgConfigJson",
        mclientpgproviderlink.uniquemerchantid AS "sUniqueMerchantId"
    FROM payment.ipaymentgateway AS ipaymentgateway
    INNER JOIN payment.mpgproviderconfig AS mpgproviderconfig
        ON ipaymentgateway.pgid = mpgproviderconfig.pgid
    INNER JOIN payment.mclientpgproviderlink AS mclientpgproviderlink
        ON mpgproviderconfig.pgproviderid = mclientpgproviderlink.pgproviderid
    INNER JOIN payment.mclientdetails AS mclientdetails
        ON mclientdetails.clientid = mclientpgproviderlink.clientid
        AND mclientdetails.isactive = true
    WHERE 0 = 0
"#;

/// Port of `DB/Query/getPaymentGateway.js`. Reads filters from the dynamic
/// `data` JSON and returns a `DbContext` (the convention for every db module).
pub async fn get_payment_gateway(pool: &PgPool, data: &Value) -> DbContext {
    // Read optional filters out of the dynamic body (like Node's `req.body`).
    let i_client_id = data.get("iClientId").and_then(Value::as_i64);
    let i_pg_id = data.get("iPgId").and_then(Value::as_i64);
    let s_client_salt = data.get("sClientSalt").and_then(Value::as_str);
    // `iLimit` defaults to -1 (unbounded); `iPageNo` to 0.
    let i_limit = data.get("iLimit").and_then(Value::as_i64).unwrap_or(-1);
    let i_page_no = data.get("iPageNo").and_then(Value::as_i64).unwrap_or(0);
    tracing::debug!(
        ?i_client_id,
        ?i_pg_id,
        has_client_salt = s_client_salt.is_some(),
        i_limit,
        i_page_no,
        "getpaymentgateway DB fn entry"
    );

    // Start a QueryBuilder seeded with the base SQL. `<Postgres>` selects the
    // dialect / bind-parameter syntax. `mut` because we push clauses below.
    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(BASE_SQL);

    // `push` appends raw SQL text; `push_bind` appends a *parameter placeholder*
    // ($1, $2, ...) and binds the value separately — this prevents SQL injection.
    if let Some(client_id) = i_client_id {
        qb.push(" AND mclientdetails.clientid = ").push_bind(client_id);
    }
    if let Some(salt) = s_client_salt {
        qb.push(" AND mclientdetails.clientsalt = ")
            .push_bind(salt.to_string());
    }
    if let Some(pg_id) = i_pg_id {
        // ipaymentgateway.pgid is int4 — bind as i32.
        qb.push(" AND ipaymentgateway.pgid = ").push_bind(pg_id as i32);
    }

    // Deterministic ordering by the link table's sequence number.
    qb.push(" ORDER BY mclientpgproviderlink.seqno");

    // Only apply LIMIT when a positive value was given (recall -1 = unbounded).
    if i_limit > 0 {
        qb.push(" LIMIT ").push_bind(i_limit);
    }
    // `.max(0)` clamps a negative page number up to 0 to keep OFFSET valid.
    qb.push(" OFFSET ").push_bind(i_page_no.max(0));

    tracing::debug!("getpaymentgateway executing DB query");
    // Execute, mapping each row into PaymentGatewayRow via its FromRow derive.
    match qb
        .build_query_as::<PaymentGatewayRow>()
        .fetch_all(pool)
        .await
    {
        Ok(rows) if rows.is_empty() => {
            tracing::debug!("getpaymentgateway no rows");
            DbContext::no_data()
        }
        Ok(rows) => {
            tracing::debug!(rows = rows.len(), "getpaymentgateway rows fetched");
            // Serialise typed rows into the dynamic `data` payload.
            match serde_json::to_value(&rows) {
                Ok(v) => DbContext::success(v),
                Err(e) => DbContext::error(format!("serialize error: {e}")),
            }
        }
        Err(e) => {
            tracing::debug!(error = ?e, "getpaymentgateway query failed");
            DbContext::error(e.to_string())
        }
    }
}
