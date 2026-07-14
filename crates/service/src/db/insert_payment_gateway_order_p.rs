//! Port of `DB/Query/insertPaymentGatewayOrderP.js` — create a new PGS order.
//!
//! Steps (mirroring the Node original exactly):
//!   1. look up the client's salt from `mclientdetails`
//!   2. take a new id from `nextval('payment.ordernosequence')`
//!   3. derive the next order serial from the most recent order number,
//!      resetting to 1 when the month/year rolls over
//!   4. build `sOrderNo` = `{salt}-{YYYYMMDD}-{srno:04}` and INSERT into `orderp`
//!   5. optionally insert bifurcation rows via `json_to_recordset`
//!   6. insert the send-details into `reqlog`
//!   7. chain into `insertPaymentGatewayOrderT` (status "UI")
//!
//! Unlike the Node version, every value is bound — nothing is interpolated.

use serde_json::{json, Value};
use sqlx::{FromRow, PgPool, Row};

use bmspg_common::context::DbContext;

use super::insert_payment_gateway_order_t::insert_payment_gateway_order_t;

#[derive(Debug, FromRow)]
struct SrNoProbe {
    #[sqlx(rename = "iSrNo")]
    i_sr_no: Option<i64>, // split_part(...)::bigint + 1
    #[sqlx(rename = "iMonth")]
    i_month: Option<i32>, // EXTRACT(...) cast to int
    #[sqlx(rename = "iYear")]
    i_year: Option<i32>,
}

#[derive(Debug, FromRow)]
struct InsertedOrder {
    #[sqlx(rename = "iOrderId")]
    i_order_id: i64,
    #[sqlx(rename = "sOrderNo")]
    s_order_no: Option<String>,
}

pub async fn insert_payment_gateway_order_p(pool: &PgPool, data: &Value) -> DbContext {
    let s_client_order_id = data.get("sClientOrderId").and_then(Value::as_str);
    let n_amount = data.get("nAmount").and_then(as_f64_loose).unwrap_or(0.0);
    let i_client_id = data.get("iClientId").and_then(as_i64_loose);
    let s_email_id = data.get("sEmailId").and_then(Value::as_str);
    let s_mobile_no = data.get("sMobileNo").and_then(Value::as_str);
    let s_extra_param = data.get("sExtraParam").and_then(Value::as_str);
    let s_send_details = data.get("sSendDetails").and_then(Value::as_str);
    let s_send_details_enc = data.get("sSendDetailsEncrypted").and_then(Value::as_str);
    let i_pg_id = data.get("iPgId").and_then(as_i64_loose);
    let i_pg_provider_id = data.get("iPgProviderId").and_then(as_i64_loose);
    let j_bifurcation = data.get("jBifurcationData").cloned().unwrap_or(Value::Null);

    tracing::debug!(?i_client_id, ?i_pg_id, has_bifurcation = j_bifurcation.is_array(), "insertPaymentGatewayOrderP entry");

    let Some(client_id) = i_client_id else {
        return DbContext::error("iClientId is required");
    };

    // SSLCommerz (pgId 11) orders start as Initiated(4); UI orders as Created(1).
    let order_status_id: i32 = if i_pg_id == Some(11) { 4 } else { 1 };

    // --- Step 1: client salt -------------------------------------------------
    let s_client_salt: String = match sqlx::query(
        "SELECT clientsalt FROM payment.mclientdetails WHERE clientid = $1 AND isactive = true",
    )
    .bind(client_id)
    .fetch_optional(pool)
    .await
    {
        Ok(Some(row)) => row.try_get::<Option<String>, _>("clientsalt").ok().flatten().unwrap_or_default(),
        Ok(None) => return DbContext::error("Client not found or inactive"),
        Err(e) => return DbContext::error(e.to_string()),
    };

    // --- Step 2: new order id from the sequence ------------------------------
    let i_order_id: i64 = match sqlx::query("SELECT nextval('payment.ordernosequence') AS id")
        .fetch_one(pool)
        .await
        .and_then(|r| r.try_get::<i64, _>("id"))
    {
        Ok(v) => v,
        Err(e) => return DbContext::error(e.to_string()),
    };

    // --- Step 3: next serial, reset on month/year rollover -------------------
    let now = chrono::Local::now();
    let current_date = now.format("%Y%m%d").to_string();
    let current_month: i32 = now.format("%m").to_string().parse().unwrap_or(0);
    let current_year: i32 = now.format("%Y").to_string().parse().unwrap_or(0);

    // EXTRACT() returns numeric in modern Postgres, so cast to int for a clean map.
    let probe = sqlx::query_as::<_, SrNoProbe>(
        r#"SELECT CAST(split_part(orderno, '-', 3) AS bigint) + 1 AS "iSrNo",
                  EXTRACT(MONTH FROM ordertxndate)::int AS "iMonth",
                  EXTRACT(YEAR  FROM ordertxndate)::int AS "iYear"
           FROM payment.orderp ORDER BY orderid DESC LIMIT 1"#,
    )
    .fetch_optional(pool)
    .await;

    let i_sr_no: i64 = match probe {
        Ok(Some(p)) => {
            // Reset the serial when the month or year has changed.
            if p.i_month != Some(current_month) || p.i_year != Some(current_year) {
                1
            } else {
                p.i_sr_no.unwrap_or(1)
            }
        }
        Ok(None) => 1, // no orders yet
        Err(e) => return DbContext::error(e.to_string()),
    };

    // --- Step 4: build the order number and insert the order -----------------
    let s_order_no = format!("{s_client_salt}-{current_date}-{:04}", i_sr_no);
    tracing::debug!(order_no = %s_order_no, order_id = i_order_id, "inserting orderp");

    // Column types: orderid int8 | orderno text | maxordersrno int4 |
    // ordertxndate timestamptz | amount numeric | clientid int8 |
    // orderstatusid int4 | pgid int4 | pgproviderid int8.
    let inserted = sqlx::query_as::<_, InsertedOrder>(
        r#"INSERT INTO payment.orderp(
                orderid, orderno, maxordersrno, ordertxndate, clientorderid, amount,
                clientid, emailid, mobileno, extraparam, orderstatusid, pgid, pgproviderid)
           VALUES ($1, $2, 1, NOW(), $3, $4::numeric, $5, $6, $7, $8, $9, $10::int, $11)
           RETURNING orderid AS "iOrderId", orderno AS "sOrderNo""#,
    )
    .bind(i_order_id)
    .bind(&s_order_no)
    .bind(s_client_order_id)
    .bind(n_amount)
    .bind(client_id)
    .bind(s_email_id)
    .bind(s_mobile_no)
    .bind(s_extra_param)
    .bind(order_status_id)
    .bind(i_pg_id)
    .bind(i_pg_provider_id)
    .fetch_one(pool)
    .await;

    let inserted = match inserted {
        Ok(r) => r,
        Err(e) => {
            tracing::debug!(error = ?e, "orderp insert failed");
            return DbContext::error(e.to_string());
        }
    };

    // --- Step 5: optional bifurcation rows -----------------------------------
    // Node used json_to_recordset with bound params; keep that exactly.
    if let Some(arr) = j_bifurcation.as_array() {
        if !arr.is_empty() {
            let payload = j_bifurcation.to_string();
            let res = sqlx::query(
                r#"INSERT INTO payment.orderbifurcation (
                        orderid, subaccountid, bifurcationamount, conveniencefee, isconvfees, isSplit)
                   SELECT $1,
                          x."sSubAccountId",
                          SUM(COALESCE(x."nAmount", 0)),
                          SUM(COALESCE(x."nConvenienceFee", 0)),
                          COALESCE(x."bIsConvFees", false),
                          true
                   FROM json_to_recordset($2::json)
                     AS x("sSubAccountId" text,
                          "nAmount" numeric(18,6),
                          "nConvenienceFee" numeric(18,6),
                          "bIsConvFees" boolean)
                   WHERE x."sSubAccountId" IS NOT NULL
                   GROUP BY x."sSubAccountId", x."bIsConvFees""#,
            )
            .bind(i_order_id)
            .bind(payload)
            .execute(pool)
            .await;
            // Node logged and swallowed bifurcation errors — do the same.
            if let Err(e) = res {
                tracing::error!(error = ?e, "[OrderP] Error processing bifurcation batch");
            }
        } else {
            tracing::debug!("[OrderP] No bifurcation data provided.");
        }
    }

    // --- Step 6: send-details into reqlog ------------------------------------
    let reqlog = sqlx::query(
        "INSERT INTO payment.reqlog (orderid, senddetails, senddetailsenc) VALUES ($1, $2, $3)",
    )
    .bind(i_order_id)
    .bind(s_send_details)
    .bind(s_send_details_enc)
    .execute(pool)
    .await;

    match reqlog {
        Ok(r) if r.rows_affected() > 0 => {}
        Ok(_) => return DbContext::error("reqlog insert affected no rows"), // legacy code 104
        Err(e) => {
            tracing::error!(error = ?e, "[OrderP] Error in reqlog insertion");
            return DbContext::error(e.to_string());
        }
    }

    // --- Step 7: chain into the OrderT insert --------------------------------
    let order_no_out = inserted.s_order_no.clone().unwrap_or(s_order_no);
    let mut order_t_args = data.clone();
    if let Value::Object(ref mut m) = order_t_args {
        m.insert("iOrderId".into(), json!(inserted.i_order_id));
        m.insert("sOrderNo".into(), json!(order_no_out));
        m.insert("iOrderStatusId".into(), json!(order_status_id));
        m.insert("sCallBy".into(), json!("UI"));
    }
    let order_t = insert_payment_gateway_order_t(pool, &order_t_args).await;

    // Node returned 101 only when the OrderT insert also returned 101.
    if order_t.i_message_code == bmspg_common::response::code::WRITE_OK {
        DbContext::write_ok(json!([{
            "iOrderId": inserted.i_order_id,
            "sOrderNo": order_no_out,
            "nPayAmount": n_amount,
            "iOrderStatusId": order_status_id,
        }]))
    } else {
        order_t
    }
}

fn as_f64_loose(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn as_i64_loose(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}
