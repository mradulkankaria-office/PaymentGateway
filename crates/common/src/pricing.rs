//! Payment rate/fee calculation — the Rust port of
//! `Middleware/fnCalculatePayableAmount.js`.
//!
//! Given the rate slabs for a pay mode and a base amount, it computes the
//! convenience fee (optionally GST-inclusive) and the final payable / settlement
//! amounts, returning at most one calculated row (as the Node version did).

use serde::{Deserialize, Serialize};

/// One row of the payment-gateway rate table (subset used by the calculation).
///
/// Schema-aligned: `pgratep.rateid` is int8, `pgratet.srno` is **int4**, the
/// money columns are `numeric(18,2)` (selected with a `::float8` cast), and the
/// boolean flags are NULLABLE — hence `Option<bool>`.
///
/// `FromRow` lets sqlx build this straight from the rate query's result row.
#[derive(Debug, Clone, Deserialize, sqlx::FromRow)]
pub struct RateRow {
    #[sqlx(rename = "iRateId")]
    #[serde(rename = "iRateId")]
    pub i_rate_id: i64,
    #[sqlx(rename = "iSrNo")]
    #[serde(rename = "iSrNo")]
    pub i_sr_no: i32,
    #[sqlx(rename = "nGstRate")]
    #[serde(rename = "nGstRate")]
    pub n_gst_rate: Option<f64>,
    #[sqlx(rename = "nRate")]
    #[serde(rename = "nRate")]
    pub n_rate: Option<f64>,
    #[sqlx(rename = "bIsGst")]
    #[serde(rename = "bIsGst")]
    pub b_is_gst: Option<bool>,
    #[sqlx(rename = "bIsInclusive")]
    #[serde(rename = "bIsInclusive")]
    pub b_is_inclusive: Option<bool>,
    #[sqlx(rename = "nMinValue")]
    #[serde(rename = "nMinValue")]
    pub n_min_value: Option<f64>,
    #[sqlx(rename = "nMaxValue")]
    #[serde(rename = "nMaxValue")]
    pub n_max_value: Option<f64>,
}

/// Calculated amounts, serialised with the legacy field names (as strings with
/// two decimals, matching the Node `.toFixed(2)` output).
#[derive(Debug, Clone, Serialize)]
pub struct CalculatedAmount {
    #[serde(rename = "nPayAmount")]
    pub n_pay_amount: String,
    #[serde(rename = "nSettlementAmount")]
    pub n_settlement_amount: String,
    #[serde(rename = "nConvenienceFee")]
    pub n_convenience_fee: String,
    #[serde(rename = "nFinalPayableAmount")]
    pub n_final_payable_amount: String,
    #[serde(rename = "iSrNo")]
    pub i_sr_no: i32,
    #[serde(rename = "iRateId")]
    pub i_rate_id: i64,
    #[serde(rename = "bIsInclusive")]
    pub b_is_inclusive: bool,
}

/// Port of `fnCalculatePayableAmount(PaymentGatewayRateTable, nPayAmount)`.
///
/// Returns a `Vec` with 0 or 1 element to match the legacy contract exactly.
pub fn calculate_payable_amount(rate_table: &[RateRow], pay_amount: f64) -> Vec<CalculatedAmount> {
    let mut row_exists = false;
    let mut result: Option<CalculatedAmount> = None;

    for itm in rate_table {
        if !row_exists {
            // NULL flags/rates behave as 0/false, matching JS truthiness on undefined.
            let gst_rate = (itm.n_gst_rate.unwrap_or(0.0) + 100.0) / 100.0;
            let convenience_fee_without_gst = (pay_amount * itm.n_rate.unwrap_or(0.0)) / 100.0;
            // GST-inclusive fees are rounded to 2 decimals in the Node code.
            let convenience_fee = if itm.b_is_gst.unwrap_or(false) {
                round2(convenience_fee_without_gst * gst_rate)
            } else {
                convenience_fee_without_gst
            };

            let (final_payable, settlement, is_inclusive) = if !itm.b_is_inclusive.unwrap_or(false) {
                (pay_amount + convenience_fee, pay_amount, false)
            } else {
                (pay_amount, pay_amount - convenience_fee, true)
            };

            result = Some(CalculatedAmount {
                n_pay_amount: fixed2(pay_amount),
                n_settlement_amount: fixed2(settlement),
                n_convenience_fee: fixed2(convenience_fee),
                n_final_payable_amount: fixed2(final_payable),
                i_sr_no: itm.i_sr_no,
                i_rate_id: itm.i_rate_id,
                b_is_inclusive: is_inclusive,
            });

            // Slab match check uses the just-computed final payable amount.
            // NULL bounds fall back to 0 (same as JS comparing against undefined).
            if final_payable >= itm.n_min_value.unwrap_or(0.0)
                && final_payable < itm.n_max_value.unwrap_or(0.0)
            {
                row_exists = true;
            }
        }
    }

    // Node only pushes a row when all three amounts are truthy (non-zero).
    match result {
        Some(r)
            if pay_amount != 0.0
                && parse(&r.n_settlement_amount) != 0.0
                && parse(&r.n_final_payable_amount) != 0.0 =>
        {
            vec![r]
        }
        _ => Vec::new(),
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn fixed2(v: f64) -> String {
    format!("{:.2}", v)
}

fn parse(s: &str) -> f64 {
    s.parse().unwrap_or(0.0)
}
