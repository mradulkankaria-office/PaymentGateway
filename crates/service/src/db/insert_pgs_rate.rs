//! Port of `DB/Query/insertPgsRate.js` — bulk-replace a client's rate slabs.
//!
//! One CTE chain (kept verbatim from the Node original):
//!   1. unpack the incoming JSON into a recordset
//!   2. collect the distinct client ids
//!   3. deactivate their existing `pgratep` rows
//!   4. group the input into parent rate rows
//!   5. INSERT the parents into `pgratep` (RETURNING the new rateids)
//!   6. join the slabs back to their new rateid
//!   7. INSERT the slabs into `pgratet`
//!
//! The Node version interpolated the whole JSON blob into the SQL string; here it
//! is a single bound parameter.

use serde_json::Value;
use sqlx::PgPool;

use bmspg_common::context::DbContext;

/// The CTE. `$1` is the `sRateDetail` JSON document (bound, then cast to jsonb).
const SQL: &str = r#"
WITH raw_rates AS (
    SELECT *
    FROM jsonb_to_recordset( (($1::jsonb) ->> 'RateSaveJSON')::jsonb )
    AS x(
        opid          bigint,
        pgid          bigint,
        pgspaymodeid  integer,
        ratevalue     numeric(18, 2),
        effectivedate text,
        fromrange     text,
        torange       text,
        isactive      boolean,
        isinclusive   boolean,
        pgclientid    bigint,
        pgproviderid  integer
    )
),
unique_clients AS (
    SELECT DISTINCT pgclientid AS clientid FROM raw_rates
),
deactivated_existing AS (
    UPDATE payment.pgratep
    SET isactive = false
    FROM unique_clients uc
    WHERE payment.pgratep.clientid = uc.clientid
      AND payment.pgratep.isactive = true
    RETURNING payment.pgratep.rateid
),
parent_groups AS (
  SELECT
    rr.pgclientid AS clientid,
    rr.pgproviderid AS pgproviderid,
    rr.pgspaymodeid AS paymodeid,
    rr.isactive = true AS isactive,
    NOW() AS creationdate,
    ipm.defaultseqno AS seqno
  FROM raw_rates rr
  JOIN payment.ipaymode ipm ON ipm.paymodeid = rr.pgspaymodeid
  GROUP BY rr.pgclientid, rr.pgproviderid, rr.pgspaymodeid, rr.isactive, ipm.defaultseqno
),
inserted_parents AS (
    INSERT INTO payment.pgratep (creationdate, paymodeid, pgproviderid, clientid, seqno, isactive)
    SELECT creationdate, paymodeid, pgproviderid, clientid, seqno, isactive
    FROM parent_groups
    RETURNING rateid, clientid, pgproviderid, paymodeid
),
final_slabs AS (
    SELECT
        ROW_NUMBER() OVER (PARTITION BY ip.rateid ORDER BY rr.fromrange::numeric) AS srno,
        ip.rateid,
        rr.fromrange,
        rr.torange,
        rr.ratevalue,
        rr.isinclusive
    FROM (
        SELECT DISTINCT
            pgclientid, pgproviderid, pgspaymodeid,
            fromrange, torange, ratevalue, isinclusive
        FROM raw_rates
    ) AS rr
    JOIN inserted_parents ip
        ON rr.pgclientid = ip.clientid
       AND rr.pgproviderid = ip.pgproviderid
       AND rr.pgspaymodeid = ip.paymodeid
)
INSERT INTO payment.pgratet (rateid, srno, minvalue, maxvalue, rate, isgst, isinclusive, valuetype, gstrate)
SELECT
    rateid,
    ROW_NUMBER() OVER (PARTITION BY rateid ORDER BY fromrange::numeric),
    fromrange::numeric(18, 2),
    torange::numeric(18, 2),
    ratevalue,
    true,   -- isgst defaults to true (as in the Node original)
    isinclusive,
    0,      -- valuetype defaults to 0
    18.00   -- gstrate defaults to 18.00
FROM final_slabs
"#;

pub async fn insert_pgs_rate(pool: &PgPool, data: &Value) -> DbContext {
    // `sRateDetail` is a JSON *document* (string) containing a `RateSaveJSON` key.
    // Accept either a raw string or an already-parsed object.
    let rate_detail: String = match data.get("sRateDetail") {
        Some(Value::String(s)) => s.clone(),
        Some(v) if !v.is_null() => v.to_string(),
        _ => return DbContext::error("sRateDetail is required"),
    };
    tracing::debug!(payload_len = rate_detail.len(), "insertPgsRate entry");

    match sqlx::query(SQL).bind(rate_detail).execute(pool).await {
        Ok(res) if res.rows_affected() > 0 => {
            tracing::debug!(rows = res.rows_affected(), "insertPgsRate slabs inserted");
            // Node set iMessageCode = 100 here (not 101).
            DbContext::success(Value::Null)
        }
        Ok(_) => DbContext::no_data(),
        Err(e) => {
            tracing::debug!(error = ?e, "insertPgsRate failed");
            DbContext::error(e.to_string())
        }
    }
}
