//! Shared handler helpers — the Rust port of the free functions at the bottom of
//! `PaymentGatewayController.js` (`loadOrderContext`, `buildRedirectUrl`,
//! `getEncryptedCheckSum`, `getReturnRequestPostString`, `sendWithRetry`,
//! `logApiCall`). Every handler module can use these.

use serde_json::Value;
use sqlx::PgPool;

use crate::db;

/// Order context bundle returned by [`load_order_context`], mirroring the Node
/// `{ orderP, extra, clientC, pgConfig }` destructuring.
#[derive(Debug, Clone)]
pub struct OrderContext {
    pub order_p: Value,
    pub extra: Value,
    pub client_c: Value,
    pub pg_config: Value,
}

/// Port of `loadOrderContext(orderNo, bSkipStatusCheck)`.
///
/// Loads the PGS order, parses `sExtraParam` / `sClientConfigJson`, then loads
/// the gateway credentials and parses `sPgConfigJson`.
pub async fn load_order_context(
    pool: &PgPool,
    order_no: &str,
    skip_status_check: bool,
) -> anyhow::Result<OrderContext> {
    // Fetch the PGS order by order number.
    let order_ctx = db::get_payment_gateway_order_p::get_payment_gateway_order_p(
        pool,
        &serde_json::json!({ "iLimit": -1, "iPageNo": 0, "sOrderNo": order_no }),
    )
    .await;
    let order_p = first_row(&order_ctx.data)
        .ok_or_else(|| anyhow::anyhow!("Order not found: {order_no}"))?;

    // Only initiated orders (status 4) proceed unless the caller skips the check.
    let status = order_p
        .get("iOrderStatusId")
        .and_then(as_i64_loose)
        .unwrap_or(0);
    if status != 4 && !skip_status_check {
        anyhow::bail!("Invalid order status: {status}");
    }

    // Parse the embedded JSON blobs (default to {} when absent, like the Node code).
    let extra = parse_json_field(&order_p, "sExtraParam");
    let client_c = parse_json_field(&order_p, "sClientConfigJson");

    // Fetch the gateway credentials for this client + pg.
    let pg_resp = db::get_payment_gateway::get_payment_gateway(
        pool,
        &serde_json::json!({
            "iLimit": -1,
            "iPageNo": 0,
            "iClientId": order_p.get("iClientId"),
            "iPgId": order_p.get("iPgId"),
        }),
    )
    .await;
    let pg_row = first_row(&pg_resp.data)
        .ok_or_else(|| anyhow::anyhow!("Gateway config not found for order {order_no}"))?;
    let pg_config = parse_json_field(&pg_row, "sPgConfigJson");

    Ok(OrderContext {
        order_p,
        extra,
        client_c,
        pg_config,
    })
}

/// Port of `buildRedirectUrl(baseUrl, params)` — appends the URL-encoded param
/// values (values only, joined by `&`) to `base_url`, exactly like the Node
/// `Object.values(params).map(encodeURIComponent).join("&")`.
pub fn build_redirect_url(base_url: &str, values: &[String]) -> String {
    let query = values
        .iter()
        .map(|v| urlencoding::encode(v).into_owned())
        .collect::<Vec<_>>()
        .join("&");
    format!("{base_url}?{query}")
}

/// Port of `getEncryptedCheckSum(str, iMerchantId, sMerchantKey)` — CC-Avenue
/// encryption of a request string (delegates to the shared crypto module).
pub fn get_encrypted_checksum(request: &str, _merchant_id: &str, working_key: &str) -> String {
    bmspg_common::crypto::ccavenue::encrypt(request, working_key)
}

/// Port of `getReturnRequestPostString(iPgId, iMerchantId, sMerchantKey, sSalt, sOrderNo)`
/// — for `iPgId == 9`, builds `{"order_no":"..."}` and encrypts it; else empty.
pub fn get_return_request_post_string(
    i_pg_id: i64,
    merchant_id: &str,
    working_key: &str,
    order_no: &str,
) -> String {
    if i_pg_id == 9 {
        let data = format!(r#"{{"order_no":"{order_no}"}}"#);
        get_encrypted_checksum(&data, merchant_id, working_key)
    } else {
        String::new()
    }
}

/// Port of `sendWithRetry(config, maxRetries)` for a POST with JSON body — retries
/// up to `max_retries` times with a 2s backoff, returning the parsed JSON.
pub async fn send_with_retry(
    client: &reqwest::Client,
    url: &str,
    body: &Value,
    max_retries: u32,
) -> anyhow::Result<Value> {
    let mut last_err: Option<anyhow::Error> = None;
    for attempt in 1..=max_retries {
        match client.post(url).json(body).send().await {
            Ok(resp) => match resp.error_for_status() {
                Ok(ok) => {
                    tracing::debug!(attempt, "sendWithRetry succeeded");
                    return Ok(ok.json::<Value>().await?);
                }
                Err(e) => last_err = Some(e.into()),
            },
            Err(e) => last_err = Some(e.into()),
        }
        tracing::warn!(attempt, "sendWithRetry attempt failed");
        if attempt < max_retries {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("sendWithRetry exhausted")))
}

/// Structured API-call log — the Rust port of `logApiCall(type, apiName, data, log)`.
pub fn log_api_call(kind: &str, api_name: &str, data: &Value) {
    if kind == "ERROR" {
        tracing::error!(api = api_name, kind, payload = ?data, "{api_name} {kind}");
    } else {
        tracing::info!(api = api_name, kind, payload = ?data, "{api_name} {kind}");
    }
}

// ---- small JSON helpers shared by handlers ----

/// Return the first element of a JSON array `data`, or `None`.
pub fn first_row(data: &Value) -> Option<Value> {
    data.as_array().and_then(|a| a.first().cloned())
}

/// Parse a stringified-JSON field (e.g. `sExtraParam`) into a `Value`, defaulting
/// to `{}` when missing or unparseable — matching `JSON.parse(x || "{}")`.
pub fn parse_json_field(obj: &Value, field: &str) -> Value {
    obj.get(field)
        .and_then(Value::as_str)
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

/// Read an integer that the legacy data may encode as a number OR a string.
pub fn as_i64_loose(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}
