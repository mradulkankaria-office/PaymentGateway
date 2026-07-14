//! Port of `DB/Query/insertOrderPForDynamicLink.js` — create a dynamic-QR order.
//!
//! Flow (faithful to the Node original):
//!   1. validate `iExpiryDays`
//!   2. read the client's salt + config; read the provider's UPI config
//!   3. take an id from `nextval('payment.ordernosequence')`
//!   4. compute the QR expiry (Asia/Kolkata, end-of-day) and the order number
//!   5. INSERT `orderp` (isdynamicqr = true, status 4, paymode 4) + `reqlog` + `ordert`
//!   6. call HDFC `mePayInetentReq` to arm the QR (logging req/res), build the UPI link
//!   7. generate the QR PNG (base64 data URL) and shorten the pay-now link
//!   8. if the shortlink fails -> DELETE the order rows (rollback) and return 99
//!   9. otherwise encrypt the result payload and store it in `reslog` (srno = 1)
//!
//! Everything the Node version interpolated is a bound parameter here.

use base64::Engine; // for `.encode(...)` on the base64 engine
use chrono::TimeZone; // brings `from_local_datetime` into scope for FixedOffset
use serde_json::{json, Value};
use sqlx::{FromRow, PgPool, Row};

use bmspg_common::context::DbContext;
use bmspg_common::crypto::{hdfc, Encrypter};

use super::get_pg_provider_config::get_pg_provider_config;

#[derive(Debug, FromRow)]
struct SrNoProbe {
    #[sqlx(rename = "iSrNo")]
    i_sr_no: Option<i64>,
    #[sqlx(rename = "iMonth")]
    i_month: Option<i32>,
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

/// Provider UPI settings, with the same fallbacks the Node code used.
struct ProviderCfg {
    upi_id: String,
    label: String,
    hdfc_merchant_id: String,
    comp: String,
    upi_url: String,
    upi_secret_key: String,
    payment_mode: String,
    mcc: String,
    qr_medium: String,
    mcc_pay_initiate: String,
}

impl Default for ProviderCfg {
    fn default() -> Self {
        Self {
            upi_id: "mycabletvqr@hdfcbank".into(),
            label: "MYCABLETVQR".into(),
            hdfc_merchant_id: std::env::var("HDFC_MERCHANT_ID_FOR_DYNAMIC_QR").unwrap_or_default(),
            comp: "INTELLIDATA".into(),
            upi_url: String::new(),
            upi_secret_key: String::new(),
            payment_mode: "15".into(),
            mcc: "5734".into(),
            qr_medium: "06".into(),
            mcc_pay_initiate: "5734".into(),
        }
    }
}

pub async fn insert_order_p_for_dynamic_link(pool: &PgPool, data: &Value) -> DbContext {
    // `key` is the client salt used by the Encrypter; the caller folds it into `data`.
    let enc_key = data.get("key").and_then(Value::as_str).unwrap_or_default();

    let i_expiry_days = data.get("iExpiryDays").and_then(as_i64_loose).unwrap_or(0);
    if i_expiry_days <= 0 {
        return DbContext::error("Expiry Days is required"); // legacy code 129
    }

    let s_client_order_id = data.get("sClientOrderId").and_then(Value::as_str);
    let n_amount = data.get("nAmount").and_then(as_f64_loose).unwrap_or(0.0);
    let Some(i_client_id) = data.get("iClientId").and_then(as_i64_loose) else {
        return DbContext::error("iClientId is required");
    };
    let s_email_id = data.get("sEmailId").and_then(Value::as_str);
    let s_mobile_no = data.get("sMobileNo").and_then(Value::as_str);
    let s_send_details = data.get("sSendDetails").and_then(Value::as_str).unwrap_or("");
    let s_send_details_enc = data.get("sSendDetailsEncrypted").and_then(Value::as_str).unwrap_or("");
    let i_pg_provider_id = data.get("iPgProviderId").and_then(as_i64_loose);
    let n_convenience_fee = data.get("nConvenienceFee").and_then(as_f64_loose).unwrap_or(0.0);
    let n_final_payable = data.get("nFinalPayableAmount").and_then(as_f64_loose).unwrap_or(0.0);
    let i_pg_id = data.get("iPgId").and_then(as_i64_loose);
    let b_is_inclusive = data.get("bIsInclusive").and_then(Value::as_bool).unwrap_or(false);
    let i_isp_id = data.get("iIspId").cloned().unwrap_or(Value::Null);

    tracing::debug!(i_client_id, ?i_pg_id, i_expiry_days, "insertOrderPForDynamicLink entry");

    // --- Step 2a: client salt + config --------------------------------------
    let (s_client_salt, client_config): (String, Value) = match sqlx::query(
        r#"SELECT clientsalt AS "sClientSalt", clientconfigjson AS "sClientConfigJson"
           FROM payment.mclientdetails WHERE clientid = $1 AND isactive = true"#,
    )
    .bind(i_client_id)
    .fetch_optional(pool)
    .await
    {
        Ok(Some(row)) => {
            let salt: Option<String> = row.try_get("sClientSalt").unwrap_or(None);
            let cfg: Option<String> = row.try_get("sClientConfigJson").unwrap_or(None);
            let cfg = cfg
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .unwrap_or_else(|| json!({}));
            (salt.unwrap_or_default(), cfg)
        }
        Ok(None) => return DbContext::error("Client not found or inactive"),
        Err(e) => return DbContext::error(e.to_string()),
    };

    // --- Step 2b: provider UPI config (with Node's fallbacks) ----------------
    let mut cfg = ProviderCfg::default();
    if let Some(ppid) = i_pg_provider_id {
        let prov = get_pg_provider_config(pool, &json!({ "iPgProviderId": ppid })).await;
        if let Some(first) = prov.data.as_array().and_then(|a| a.first()) {
            if let Some(pc) = first
                .get("sPgConfigJson")
                .and_then(Value::as_str)
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
            {
                if let Some(v) = pc.get("sVPA").and_then(Value::as_str) { cfg.upi_id = v.into(); }
                if let Some(v) = pc.get("sProviderLabel").and_then(Value::as_str) { cfg.label = v.into(); }
                if let Some(v) = pc.get("HDFCMerchantIDForQR").and_then(Value::as_str) { cfg.hdfc_merchant_id = v.into(); }
                if let Some(v) = pc.get("sProviderComp").and_then(Value::as_str) { cfg.comp = v.into(); }
                if let Some(v) = pc.get("HDFC_UPI_API_URL").and_then(Value::as_str) { cfg.upi_url = v.into(); }
                if let Some(v) = pc.get("CCAvenue_Upi_Secret_Key").and_then(Value::as_str) { cfg.upi_secret_key = v.into(); }
                if let Some(v) = pc.get("iPaymentMode") { cfg.payment_mode = scalar_to_string(v); }
                if let Some(v) = pc.get("sMerchantCategoryCode").and_then(Value::as_str) { cfg.mcc = v.into(); }
                if let Some(v) = pc.get("sQrMedium").and_then(Value::as_str) { cfg.qr_medium = v.into(); }
                if let Some(v) = pc.get("sMCCForpayInitiateReqData").and_then(Value::as_str) { cfg.mcc_pay_initiate = v.into(); }
            }
        }
    }

    // --- Step 3: new order id ------------------------------------------------
    let i_order_id: i64 = match sqlx::query("SELECT nextval('payment.ordernosequence') AS id")
        .fetch_one(pool)
        .await
        .and_then(|r| r.try_get::<i64, _>("id"))
    {
        Ok(v) => v,
        Err(e) => return DbContext::error(e.to_string()),
    };

    // --- Step 4: expiry (Asia/Kolkata, 23:59:59) + order number -------------
    // Asia/Kolkata is UTC+05:30 (no DST), so a fixed offset is exact here.
    let ist = chrono::FixedOffset::east_opt(5 * 3600 + 30 * 60).expect("valid offset");
    let now_ist = chrono::Utc::now().with_timezone(&ist);
    let future = (now_ist + chrono::Duration::days(i_expiry_days))
        .date_naive()
        .and_hms_opt(23, 59, 59)
        .expect("valid time");
    let expiry_dt = ist.from_local_datetime(&future).single().unwrap_or(now_ist);
    // Format as YYYY-MM-DDTHH:MM:SS+05:30 (what the HDFC API and the QR expect).
    let expiry_date = expiry_dt.format("%Y-%m-%dT%H:%M:%S%:z").to_string();

    let current_date = now_ist.format("%Y%m%d").to_string();
    let current_month: i32 = now_ist.format("%m").to_string().parse().unwrap_or(0);
    let current_year: i32 = now_ist.format("%Y").to_string().parse().unwrap_or(0);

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
            if p.i_month != Some(current_month) || p.i_year != Some(current_year) { 1 } else { p.i_sr_no.unwrap_or(1) }
        }
        Ok(None) => 1,
        Err(e) => return DbContext::error(e.to_string()),
    };
    let s_order_no = format!("{s_client_salt}-{current_date}-{:04}", i_sr_no);

    // --- Step 5: insert orderp + reqlog + ordert -----------------------------
    // Dynamic-QR orders: reqpaymodeid = 4 (UPI), orderstatusid = 4 (Initiated),
    // isdynamicqr = true, maxordersrno = 1.
    let inserted = sqlx::query_as::<_, InsertedOrder>(
        r#"INSERT INTO payment.orderp(
                orderid, orderno, maxordersrno, ordertxndate, clientorderid, amount, clientid,
                emailid, mobileno, extraparam, pgproviderid, pgid, reqpaymodeid,
                reqconveniencefee, orderstatusid, isdynamicqr, qrexpirydate)
           VALUES ($1, $2, 1, NOW(), $3, $4::numeric, $5, $6, $7, $8, $9, $10::int, 4,
                   $11::numeric, 4, true, $12::timestamptz)
           RETURNING orderid AS "iOrderId", orderno AS "sOrderNo""#,
    )
    .bind(i_order_id)
    .bind(&s_order_no)
    .bind(s_client_order_id)
    .bind(n_amount)
    .bind(i_client_id)
    .bind(s_email_id)
    .bind(s_mobile_no)
    .bind(s_send_details) // Node stored sSendDetails in extraparam here
    .bind(i_pg_provider_id)
    .bind(i_pg_id)
    .bind(n_convenience_fee)
    .bind(&expiry_date)
    .fetch_one(pool)
    .await;

    let inserted = match inserted {
        Ok(r) => r,
        Err(e) => {
            tracing::debug!(error = ?e, "dynamic-QR orderp insert failed");
            return DbContext::error(e.to_string());
        }
    };

    if let Err(e) = sqlx::query(
        "INSERT INTO payment.reqlog (orderid, senddetails, senddetailsenc) VALUES ($1, $2, $3)",
    )
    .bind(i_order_id)
    .bind(s_send_details)
    .bind(s_send_details_enc)
    .execute(pool)
    .await
    {
        return DbContext::error(e.to_string());
    }

    if let Err(e) = sqlx::query(
        "INSERT INTO payment.ordert (orderid, ordersrno, orderstatusid, updatedatetime, callby) VALUES ($1, 1, 4, NOW(), 'UI')",
    )
    .bind(i_order_id)
    .execute(pool)
    .await
    {
        return DbContext::error(e.to_string());
    }

    // --- Step 6: arm the QR with HDFC, then build the UPI links --------------
    let pay_initiate_req = format!(
        "{}|{}|{}|P2M|PAY|ORDER_ID_VALIDATION|{}|{}|{}|NA|NA|NA|NA|NA|NA|NA|NA|NA|NA|Y|{}|NA|NA|NA|NA|NA|NA|NA|NA|NA|NA",
        cfg.hdfc_merchant_id, s_order_no, cfg.mcc_pay_initiate, cfg.upi_id, cfg.label,
        n_final_payable, expiry_date
    );
    let pay_initiate_enc = hdfc::encrypt(&pay_initiate_req, &cfg.upi_secret_key).unwrap_or_default();

    // Request log (errors here are logged and swallowed, as in Node).
    if let Err(e) = sqlx::query(
        "INSERT INTO payment.reqlog (orderid, senddetails, senddetailsenc, modifytimestamp) VALUES ($1, $2, $3, now())",
    )
    .bind(i_order_id)
    .bind(&pay_initiate_req)
    .bind(&pay_initiate_enc)
    .execute(pool)
    .await
    {
        tracing::error!(error = ?e, "Error inserting request log");
    }

    let client = reqwest::Client::new();
    if !cfg.upi_url.is_empty() {
        match client
            .post(&cfg.upi_url)
            .json(&json!({ "requestMsg": pay_initiate_enc, "pgMerchantId": cfg.hdfc_merchant_id }))
            .send()
            .await
        {
            Ok(resp) => {
                let raw = resp.text().await.unwrap_or_default();
                let decrypted = hdfc::decrypt(&raw, &cfg.upi_secret_key).unwrap_or_default();
                if let Err(e) = sqlx::query(
                    "INSERT INTO payment.reslog (orderid, recdetails, recdetailsenc, modifytimestamp) VALUES ($1, $2, $3, now())",
                )
                .bind(i_order_id)
                .bind(&decrypted)
                .bind(&raw)
                .execute(pool)
                .await
                {
                    tracing::error!(error = ?e, "[DB] Error inserting payInitiateResponse log");
                }
            }
            // Node still generated the UPI link when the HDFC call failed.
            Err(e) => tracing::error!(error = ?e, "HDFC API Error"),
        }
    }

    let link = format!(
        "upi://pay?ver=01&mode={}&tr={}&tn=&pn={}&pa={}&mc={}&am={}&cu=INR&qrMedium={}&QRexpire={}",
        cfg.payment_mode, s_order_no, cfg.comp, cfg.upi_id, cfg.mcc, n_final_payable, cfg.qr_medium, expiry_date
    );
    let pay_now_link = format!(
        "upi://pay?ver=01&mode=04&tr={}&tn=&pn={}&pa={}&mc={}&am={}&cu=INR&qrMedium={}&QRexpire={}",
        s_order_no, cfg.comp, cfg.upi_id, cfg.mcc, n_final_payable, cfg.qr_medium, expiry_date
    );

    // --- Step 7: QR image + shortlink ---------------------------------------
    let qr_image_base64 = qr_data_url(&link);

    let prefix_url = client_config
        .get("sDynamicQrPrefixUrl")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let expiry_display = expiry_dt.format("%d-%b-%Y %I:%M:%S %p").to_string();

    let mut short_link: Option<String> = None;
    let mut hash: Option<String> = None;
    if !prefix_url.is_empty() {
        let url = format!("{prefix_url}/generateUrlForQR");
        match client
            .post(&url)
            .json(&json!({
                "sDecoderUrl": prefix_url,
                "sUrl": pay_now_link,
                "expiredDate": expiry_display,
            }))
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(v) = resp.json::<Value>().await {
                    short_link = v.get("shortlink").and_then(Value::as_str).map(str::to_string);
                    hash = v.get("hash").and_then(Value::as_str).map(str::to_string);
                }
            }
            Ok(resp) => tracing::error!(status = %resp.status(), "shortlink service returned non-200"),
            Err(e) => tracing::error!(error = ?e, "Error calling shortlink service"),
        }
    }

    // --- Step 8: rollback if we could not get a shortlink --------------------
    let (Some(short_link), Some(hash)) = (short_link, hash) else {
        tracing::warn!(order_id = i_order_id, "no shortlink — rolling back order rows");
        // Node deleted the 4 rows in one multi-statement query; do it explicitly.
        for sql in [
            "DELETE FROM payment.reslog WHERE orderid = $1",
            "DELETE FROM payment.reqlog WHERE orderid = $1",
            "DELETE FROM payment.ordert WHERE orderid = $1",
            "DELETE FROM payment.orderp WHERE orderid = $1",
        ] {
            let _ = sqlx::query(sql).bind(i_order_id).execute(pool).await;
        }
        return DbContext::error("Error To Generate Shortlink");
    };

    // --- Step 9: encrypt the result payload and log it ------------------------
    let pgs_amount = format!(
        "{:.2}",
        n_amount + if b_is_inclusive { 0.0 } else { n_convenience_fee }
    );
    let res_data = json!({
        "sPgsOrderId": inserted.s_order_no.clone().unwrap_or(s_order_no),
        "sClientOrderId": s_client_order_id,
        "iIspId": i_isp_id,
        "sLink": link,
        "dtExpiryDate": expiry_display,
        "bIsDynamicQrTrans": true,
        "qrImageBase64": qr_image_base64,
        "nPgsAmount": pgs_amount,
        "sShortlink": short_link,
        "sHash": format!("qr={hash}"),
    });

    let encrypter = Encrypter::new(enc_key);
    let encrypted_details = match encrypter.encrypt(&res_data.to_string()) {
        Ok(v) => v,
        Err(e) => return DbContext::error(e.to_string()),
    };

    match sqlx::query(
        "INSERT INTO payment.reslog (orderid, recdetails, recdetailsenc, srno) VALUES ($1, $2, $3, 1)",
    )
    .bind(i_order_id)
    .bind(res_data.to_string())
    .bind(&encrypted_details)
    .execute(pool)
    .await
    {
        Ok(r) if r.rows_affected() > 0 => {
            tracing::debug!(order_id = i_order_id, "dynamic-QR order created");
            // Node put the encrypted blob in CONTEXT.defaultData with code 101.
            DbContext::write_ok(json!({ "encryptedDetails": encrypted_details }))
        }
        Ok(_) => DbContext::error("Error in insert reslog"),
        Err(e) => DbContext::error(e.to_string()),
    }
}

/// Render `link` as a QR PNG and return it as a `data:image/png;base64,...` URL
/// (the Rust equivalent of `QRCode.toDataURL`). Returns `None` on failure.
fn qr_data_url(link: &str) -> Option<String> {
    let code = qrcode::QrCode::new(link.as_bytes()).ok()?;
    let image = code.render::<image::Luma<u8>>().build();
    let mut png: Vec<u8> = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png)
    ))
}

fn as_f64_loose(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn as_i64_loose(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn scalar_to_string(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())
}
