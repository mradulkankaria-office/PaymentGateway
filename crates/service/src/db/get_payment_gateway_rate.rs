//! Port of `DB/Query/getPaymentGatewayRate.js` — fetch the rate slabs for a
//! (payMode, provider, client), then run `fnCalculatePayableAmount` over them.

use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, QueryBuilder};

use bmspg_common::context::DbContext;
use bmspg_common::pricing::{calculate_payable_amount, RateRow};

pub async fn get_payment_gateway_rate(pool: &PgPool, data: &Value) -> DbContext {
    let i_pay_mode_id = data.get("iPayModeId").and_then(Value::as_i64);
    let i_pg_provider_id = data.get("iPgProviderId").and_then(Value::as_i64);
    let i_client_id = data.get("iClientId").and_then(Value::as_i64);
    // nPayAmount arrives as a number or a numeric string in the legacy contract.
    let n_pay_amount = data
        .get("nPayAmount")
        .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
        .unwrap_or(0.0);

    tracing::debug!(?i_pay_mode_id, ?i_pg_provider_id, ?i_client_id, "getPaymentGatewayRate entry");

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        r#"SELECT
            pgratep.rateid AS "iRateId",
            srno AS "iSrNo",
            minvalue::float8 AS "nMinValue",
            maxvalue::float8 AS "nMaxValue",
            rate::float8 AS "nRate",
            isgst AS "bIsGst",
            isinclusive AS "bIsInclusive",
            gstrate::float8 AS "nGstRate"
        FROM payment.pgratep AS pgratep
        INNER JOIN payment.pgratet AS pgratet ON pgratep.rateid = pgratet.rateid
        WHERE 0 = 0
          AND coalesce(IsActive, false) = true"#,
    );
    // Schema: pgratep.paymodeid is int4; pgproviderid and clientid are int8.
    if let Some(v) = i_pay_mode_id {
        qb.push(" AND pgratep.paymodeid = ").push_bind(v as i32);
    }
    if let Some(v) = i_pg_provider_id {
        qb.push(" AND pgratep.pgproviderid = ").push_bind(v);
    }
    if let Some(v) = i_client_id {
        qb.push(" AND pgratep.clientid = ").push_bind(v);
    }
    qb.push(" ORDER BY srno");

    match qb.build_query_as::<RateRow>().fetch_all(pool).await {
        Ok(rows) if rows.is_empty() => DbContext::no_data(),
        Ok(rows) => {
            // Compute the payable amount / convenience fee from the slabs.
            let mut calc = calculate_payable_amount(&rows, n_pay_amount);
            if calc.is_empty() {
                return DbContext::no_data();
            }
            // Attach iPayModeId to the first row, as the Node code did.
            let mut first = serde_json::to_value(&calc.remove(0)).unwrap_or(Value::Null);
            if let Value::Object(ref mut map) = first {
                if let Some(pm) = i_pay_mode_id {
                    map.insert("iPayModeId".into(), json!(pm));
                }
            }
            DbContext::success(Value::Array(vec![first]))
        }
        Err(e) => {
            tracing::debug!(error = ?e, "getPaymentGatewayRate failed");
            DbContext::error(e.to_string())
        }
    }
}
