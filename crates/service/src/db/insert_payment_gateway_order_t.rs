//! Port of `DB/Query/insertPaymentGatewayOrderT.js` — append a transaction row to
//! `payment.ordert` for an order, optionally log the encrypted response, and roll
//! the order's `maxordersrno` / status forward.
//!
//! Multi-step: (1) resolve orderid + next srno + prev status, (2) insert-or-touch
//! the ordert row, (3) optional reslog insert, (4) update orderp. Every value is
//! bound (the legacy code string-interpolated all of them).

use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{FromRow, PgPool, Postgres, QueryBuilder};

use bmspg_common::context::DbContext;

// Schema-confirmed types: orderp.orderid/ordert.orderid = int8; ordersrno,
// orderstatusid, maxordersrno = int4. sqlx is strict, so these MUST be i32.
#[derive(Debug, FromRow)]
struct OrderLookup {
    #[sqlx(rename = "iOrderId")]
    i_order_id: i64,
    // COALESCE(orderp.maxordersrno, 0) + 1 — maxordersrno is int4, so this is int4.
    #[sqlx(rename = "iOrderSrNo")]
    i_order_sr_no: i32,
    #[sqlx(rename = "iPrevOrderStatusId")]
    i_prev_order_status_id: Option<i32>,
}

#[derive(Debug, Serialize, FromRow)]
struct SrNoRow {
    #[sqlx(rename = "iOrderId")]
    #[serde(rename = "iOrderId")]
    i_order_id: i64,
    #[sqlx(rename = "iOrderSrNo")]
    #[serde(rename = "iOrderSrNo")]
    i_order_sr_no: i32,
}

pub async fn insert_payment_gateway_order_t(pool: &PgPool, data: &Value) -> DbContext {
    let s_order_no = data.get("sOrderNo").and_then(Value::as_str).unwrap_or_default();
    let i_order_status_id = data.get("iOrderStatusId").and_then(Value::as_i64);
    let s_call_by = data.get("sCallBy").and_then(Value::as_str).unwrap_or_default();
    let i_pg_provider_id = data.get("iPgProviderId").and_then(Value::as_i64);
    let i_pg_id = data.get("iPgId").and_then(Value::as_i64);
    let i_req_pay_mode_id = data.get("iReqPayModeId").and_then(Value::as_i64);
    let n_req_convenience_fee = data.get("nReqConvenienceFee").and_then(as_f64_loose);
    let s_response_details = data.get("sResponseDetails").and_then(Value::as_str);
    let s_response_details_enc = data.get("sResponseDetailsEncrypted").and_then(Value::as_str);
    let s_pg_ref_txn_id = data.get("sPgRefTxnId").and_then(Value::as_str);
    let s_bank_ref_txn_id = data.get("sBankRefTxnId").and_then(Value::as_str);
    let s_res_pay_mode = data.get("sResPayMode").and_then(Value::as_str);
    let n_res_amount = data.get("nResAmount").and_then(as_f64_loose);
    let n_amount = data.get("nAmount").and_then(as_f64_loose);

    tracing::debug!(order_no = s_order_no, ?i_order_status_id, call_by = s_call_by, "insertPaymentGatewayOrderT entry");

    // Step 1: resolve orderid, next srno, prev status.
    let lookup = match sqlx::query_as::<_, OrderLookup>(
        r#"SELECT orderp.orderid AS "iOrderId",
                COALESCE(orderp.maxordersrno, 0) + 1 AS "iOrderSrNo",
                ordert.orderstatusid AS "iPrevOrderStatusId"
            FROM payment.orderp
            LEFT JOIN payment.ordert ON orderp.orderid = ordert.orderid AND ordert.ordersrno = orderp.maxordersrno
            WHERE orderno = $1"#,
    )
    .bind(s_order_no)
    .fetch_optional(pool)
    .await
    {
        Ok(Some(l)) => l,
        Ok(None) => return DbContext::error("OrderNo not found"), // legacy code 135
        Err(e) => return DbContext::error(e.to_string()),
    };

    let i_order_id = lookup.i_order_id;
    let mut i_order_sr_no: i32 = lookup.i_order_sr_no;
    let prev: i32 = lookup.i_prev_order_status_id.unwrap_or(0);
    // orderstatusid is int4 — narrow once here so every bind below is correct.
    let status_i32: Option<i32> = i_order_status_id.map(|v| v as i32);

    // Step 2: touch existing row (status 4 -> 4) or insert a new ordert row.
    let sr_row: Result<SrNoRow, sqlx::Error> = if status_i32 == Some(4) && prev == 4 {
        sqlx::query_as::<_, SrNoRow>(
            r#"UPDATE payment.ordert SET updatedatetime = now()
                FROM payment.orderp
                WHERE orderp.orderid = ordert.orderid AND ordert.ordersrno = orderp.maxordersrno
                  AND orderp.orderid = $1
                RETURNING ordert.orderid AS "iOrderId", ordert.ordersrno AS "iOrderSrNo""#,
        )
        .bind(i_order_id)
        .fetch_one(pool)
        .await
    } else {
        sqlx::query_as::<_, SrNoRow>(
            r#"INSERT INTO payment.ordert(orderid, ordersrno, orderstatusid, updatedatetime, callby)
                VALUES ($1, $2, $3, NOW()::timestamp, $4)
                RETURNING orderid AS "iOrderId", ordersrno AS "iOrderSrNo""#,
        )
        .bind(i_order_id)      // int8
        .bind(i_order_sr_no)   // int4
        .bind(status_i32)      // int4
        .bind(s_call_by)       // varchar
        .fetch_one(pool)
        .await
    };
    match sr_row {
        Ok(r) => i_order_sr_no = r.i_order_sr_no,
        Err(e) => return DbContext::error(e.to_string()),
    }

    // Step 3: optional encrypted response log.
    if let (Some(det), Some(enc)) = (s_response_details, s_response_details_enc) {
        if let Err(e) = sqlx::query(
            "INSERT INTO payment.reslog (orderid, recdetails, recdetailsenc) VALUES ($1, $2, $3)",
        )
        .bind(i_order_id)
        .bind(det)
        .bind(enc)
        .execute(pool)
        .await
        {
            return DbContext::error(e.to_string());
        }
    }

    // Step 4: roll orderp forward — maxordersrno plus whichever optional columns
    // were provided (each bound, none interpolated).
    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new("UPDATE payment.orderp SET maxordersrno = ");
    qb.push_bind(i_order_sr_no);
    // Column types (schema-confirmed): pgproviderid int8; pgid/reqpaymodeid/
    // orderstatusid int4; reqconveniencefee/resamount/amount numeric(18,2).
    // We bind the natural Rust type and add an explicit cast so Postgres coerces.
    if let Some(v) = i_pg_provider_id {
        qb.push(", pgproviderid = ").push_bind(v); // int8, no cast needed
    }
    if let Some(v) = i_pg_id {
        qb.push(", pgid = ").push_bind(v as i32);
    }
    if let Some(v) = i_req_pay_mode_id {
        qb.push(", reqpaymodeid = ").push_bind(v as i32);
    }
    if let Some(v) = n_req_convenience_fee {
        qb.push(", reqconveniencefee = ").push_bind(v).push("::numeric");
    }
    if let Some(v) = s_pg_ref_txn_id {
        qb.push(", pgreftxnid = ").push_bind(v.to_string());
    }
    if let Some(v) = s_bank_ref_txn_id {
        qb.push(", bankreftxnid = ").push_bind(v.to_string());
    }
    if let Some(v) = s_res_pay_mode {
        qb.push(", respaymode = ").push_bind(v.to_string());
    }
    if let Some(v) = n_res_amount {
        qb.push(", resamount = ").push_bind(v).push("::numeric");
    }
    if let Some(v) = status_i32 {
        qb.push(", orderstatusid = ").push_bind(v);
    }
    if let Some(v) = n_amount {
        qb.push(", amount = ").push_bind(v).push("::numeric");
    }
    qb.push(" WHERE orderid = ").push_bind(i_order_id);

    match qb.build().execute(pool).await {
        Ok(res) if res.rows_affected() > 0 => {
            DbContext::write_ok(json!([{ "iOrderSrNo": i_order_sr_no }]))
        }
        Ok(_) => DbContext::no_data(),
        Err(e) => DbContext::error(e.to_string()),
    }
}

fn as_f64_loose(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}
