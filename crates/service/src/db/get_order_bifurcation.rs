//! Port of `DB/Query/getOrderBifurcation.js` — order split/bifurcation rows.

use serde::Serialize;
use serde_json::Value;
use sqlx::{FromRow, PgPool};

use bmspg_common::context::DbContext;

// Schema: orderid int8 NOT NULL | subaccountid varchar NOT NULL |
// bifurcationamount, conveniencefee numeric(18,6) NOT NULL | isconvfees, issplit
// boolean NULLABLE. Non-nullable columns are typed without `Option`.
#[derive(Debug, Serialize, FromRow)]
pub struct BifurcationRow {
    #[sqlx(rename = "iOrderId")]
    #[serde(rename = "iOrderId")]
    pub i_order_id: i64,
    #[sqlx(rename = "sSubAccountId")]
    #[serde(rename = "sSubAccountId")]
    pub s_sub_account_id: String,
    #[sqlx(rename = "nBifurcationAmount")]
    #[serde(rename = "nBifurcationAmount")]
    pub n_bifurcation_amount: f64,
    #[sqlx(rename = "nConvenienceFee")]
    #[serde(rename = "nConvenienceFee")]
    pub n_convenience_fee: f64,
    #[sqlx(rename = "bIsConvFees")]
    #[serde(rename = "bIsConvFees")]
    pub b_is_conv_fees: Option<bool>,
    #[sqlx(rename = "bIsSplit")]
    #[serde(rename = "bIsSplit")]
    pub b_is_split: Option<bool>,
}

pub async fn get_order_bifurcation(pool: &PgPool, data: &Value) -> DbContext {
    let i_order_id = data.get("iOrderId").and_then(Value::as_i64);
    tracing::debug!(?i_order_id, "getOrderBifurcation entry");

    // Node returned code 129 ("Order ID") when missing — keep that as an error.
    let Some(order_id) = i_order_id else {
        return DbContext::error("Order ID is required");
    };

    // Fully parameterized (Node interpolated the id directly).
    let sql = r#"SELECT orderid AS "iOrderId", subaccountid AS "sSubAccountId",
            bifurcationamount::float8 AS "nBifurcationAmount",
            conveniencefee::float8 AS "nConvenienceFee",
            isconvfees AS "bIsConvFees", isSplit AS "bIsSplit"
        FROM payment.orderbifurcation WHERE orderid = $1"#;

    match sqlx::query_as::<_, BifurcationRow>(sql)
        .bind(order_id)
        .fetch_all(pool)
        .await
    {
        Ok(rows) if rows.is_empty() => DbContext::no_data(),
        Ok(rows) => DbContext::success(serde_json::to_value(&rows).unwrap_or(Value::Null)),
        Err(e) => DbContext::error(e.to_string()),
    }
}
