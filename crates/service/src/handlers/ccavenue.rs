//! CC-Avenue / SSLCommerz payment-flow handlers — the full Rust port of the
//! corresponding functions in `BMSPGService/src/Controller/PaymentGatewayController.js`:
//!
//! | Node function                          | Node lines | Rust fn                          |
//! |----------------------------------------|-----------:|----------------------------------|
//! | `getCCAvenueParameterDetailsFunction`  |  158-448   | [`get_cc_avenue_parameter_details`]  |
//! | `getResponseCCAvenuePaymentFunction`   |  453-610   | [`get_response_cc_avenue_payment`]   |
//! | `insertBmsPgOrderDetailsFunction`      |  613-840   | [`insert_bms_pg_order_details`]      |
//! | `getPGSOrderStatusFunction`            |  859-972   | [`get_pgs_order_status`]             |
//! | `getCCAvenuePaymentStatusFunction`     |  975-1387  | [`get_cc_avenue_payment_status`]     |
//! | `getPGSOrderStatusSyncServiceFunction` | 1391-1482  | [`get_pgs_order_status_sync_service`]|
//! | `getCCAvenuePaymentStatusHookFunction` | 1484-1682  | [`get_cc_avenue_payment_status_hook`]|
//! | `pgsCancelPaymentFunction`             | 1690-1849  | [`pgs_cancel_payment`]               |
//!
//! Porting notes that apply throughout:
//!  * The legacy code leans on JavaScript truthiness (`x ? x : ""`) and on
//!    `undefined` stringifying to the literal text `"undefined"` inside template
//!    strings / request builders. Those semantics are reproduced by the small
//!    `js_*` helpers at the bottom of this file so the bytes we sign/encrypt are
//!    byte-identical to the Node implementation.
//!  * Several Node paths never call `res.send(...)` (the HTTP request would simply
//!    hang). Each such spot is marked `// NOTE: Node sent no response here` and we
//!    return an empty 200 instead of leaking the connection.
//!  * Logging never includes keys, salts, working keys, card data or PII — only
//!    ids, order numbers, status codes, flags and lengths.

use axum::extract::{Json, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{json, Value};

use bmspg_common::context::DbContext;
use bmspg_common::crypto;
use bmspg_common::response::code;

use crate::db;
use crate::handlers::support::{
    as_i64_loose, build_redirect_url, first_row, get_encrypted_checksum,
    get_return_request_post_string, load_order_context, parse_json_field,
};
use crate::state::AppState;

// ---------------------------------------------------------------------------
// 1) getCCAvenueParameterDetailsFunction  (Node 158-448)
// ---------------------------------------------------------------------------

/// POST /api/getCCAvenueParameterDetails
///
/// Called when PAY NOW is clicked on the PG-Solution page: resolve the order,
/// re-run the rate calculation, load the gateway credentials, write an INITIATED
/// OrderT row, build + encrypt the CC-Avenue request string, log it, and return
/// `{ sSalt, sEncryptedCheckSum, sServerIp }` for the browser-side form post.
pub async fn get_cc_avenue_parameter_details(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    // const { sJsonData } = req.body;
    let s_json_data = body.get("sJsonData").cloned().unwrap_or(Value::Null);

    // Destructure the inbound payload (iPgId is aliased to iPaymentGatewayId in Node).
    let s_client_order_id = js_field(&s_json_data, "sClientOrderId");
    let _n_final_payable_amount_in = js_field(&s_json_data, "nFinalPayableAmount"); // shadowed later by the rate calc, kept for parity
    let i_pay_mode_id = s_json_data.get("iPayModeId").and_then(as_i64_loose);
    let s_pay_mode_code = s_json_data.get("sPayModeCode").cloned();
    let i_pg_provider_id = s_json_data.get("iPgProviderId").and_then(as_i64_loose);
    let i_client_id_in = s_json_data.get("iClientId").and_then(as_i64_loose);
    let i_payment_gateway_id = s_json_data.get("iPgId").and_then(as_i64_loose);

    tracing::info!(
        client_order_id = ?s_client_order_id,
        i_client_id = ?i_client_id_in,
        i_payment_gateway_id = ?i_payment_gateway_id,
        i_pg_provider_id = ?i_pg_provider_id,
        i_pay_mode_id = ?i_pay_mode_id,
        "getCCAvenueParameterDetails start"
    );

    // --- resultOrderP = await getPaymentGatewayOrderP({ iLimit:-1, iPageNo:0, iClientId, sClientOrderId })
    let order_p_ctx = db::get_payment_gateway_order_p::get_payment_gateway_order_p(
        &state.pool,
        &json!({
            "iLimit": -1,
            "iPageNo": 0,
            "iClientId": i_client_id_in,
            "sClientOrderId": s_client_order_id,
        }),
    )
    .await;

    let order_row = match first_row(&order_p_ctx.data) {
        Some(r) => r,
        None => {
            // Node: `CCAvenueParamDetails` stays `undefined` and `res.send(undefined)`
            // returns an empty body. We return JSON `null` (closest faithful shape).
            tracing::warn!(
                client_order_id = ?s_client_order_id,
                "getCCAvenueParameterDetails: no orderP rows"
            );
            return Json(Value::Null).into_response();
        }
    };

    tracing::info!(
        client_order_id = ?s_client_order_id,
        s_order_no = ?order_row.get("sOrderNo"),
        i_order_status_id = ?order_row.get("iOrderStatusId"),
        "getCCAvenueParameterDetails orderP fetched"
    );

    // let { iOrderId, sOrderNo, iClientId, nPayAmount, sExtraParam, iOrderStatusId } = resultOrderPData[0];
    let i_order_id = order_row.get("iOrderId").and_then(as_i64_loose);
    let s_order_no = order_row
        .get("sOrderNo")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let i_client_id = order_row.get("iClientId").and_then(as_i64_loose); // shadows the inbound one, as in Node
    let n_pay_amount = order_row.get("nPayAmount").cloned().unwrap_or(Value::Null);
    let i_order_status_id = order_row.get("iOrderStatusId").and_then(as_i64_loose);

    // if (+iOrderStatusId !== 1) -> only freshly CREATED orders may be initiated.
    if i_order_status_id != Some(1) {
        tracing::warn!(
            order_no = %s_order_no,
            i_order_id = ?i_order_id,
            i_order_status_id = ?i_order_status_id,
            "getCCAvenueParameterDetails skipped non-initiated order"
        );
        return Json(empty_cc_params()).into_response();
    }

    // JSON.parse(sExtraParam) — subscriber / billing details captured at order creation.
    let extra = parse_json_field(&order_row, "sExtraParam");

    // --- Rate calculation (convenience fee, final payable, settlement amount) ---
    let rate_ctx = db::get_payment_gateway_rate::get_payment_gateway_rate(
        &state.pool,
        &json!({
            "iLimit": -1,
            "iPageNo": 0,
            "iPayModeId": i_pay_mode_id,
            "iPgProviderId": i_pg_provider_id,
            "iClientId": i_client_id,
            // Node did `"" + nPayAmount` — send it as a string.
            "nPayAmount": js_value_to_string(&n_pay_amount),
        }),
    )
    .await;

    let calculated = match first_row(&rate_ctx.data) {
        Some(c) => c,
        None => {
            tracing::warn!(order_no = %s_order_no, "getCCAvenueParameterDetails: rate calc returned no rows");
            return Json(empty_cc_params()).into_response();
        }
    };
    let n_convenience_fee = calculated.get("nConvenienceFee").cloned();
    let n_final_payable_amount = calculated.get("nFinalPayableAmount").cloned();
    let n_settlement_amount = calculated.get("nSettlementAmount").cloned();

    // --- Gateway credentials (merchant id / working key / salt / urls) ---------
    let pg_ctx = db::payment_gateway::get_payment_gateway(
        &state.pool,
        &json!({
            "iLimit": -1,
            "iPageNo": 0,
            "iClientId": i_client_id,
            "iPgId": i_payment_gateway_id,
        }),
    )
    .await;

    let pg_row = match first_row(&pg_ctx.data) {
        Some(r) => r,
        None => {
            tracing::warn!(order_no = %s_order_no, "getCCAvenueParameterDetails: no gateway config");
            return Json(empty_cc_params()).into_response();
        }
    };

    let i_pg_id = pg_row.get("iPgId").and_then(as_i64_loose);
    let s_unique_merchant_id = pg_row.get("sUniqueMerchantId").cloned(); // CC-Avenue sub-account id
    let pg_config = parse_json_field(&pg_row, "sPgConfigJson");

    let i_merchant_id = js_field_or_empty(&pg_config, "iMerchantId");
    let s_merchant_key = js_field_or_empty(&pg_config, "sMerchantKey"); // NEVER logged
    let s_salt = pg_config.get("sSalt").cloned().unwrap_or(Value::Null);
    let s_server_ip = pg_config.get("sServerIP").cloned().unwrap_or(Value::Null);
    let s_redirect_url = js_field_or_empty(&pg_config, "sRedirectUrl");
    let s_cancel_url = js_field_or_empty(&pg_config, "sCancelUrl");

    // --- INITIATED (status 4) entry into OrderT --------------------------------
    let order_t_ctx = db::insert_payment_gateway_order_t::insert_payment_gateway_order_t(
        &state.pool,
        &json!({
            "sOrderNo": s_order_no,
            "sCallBy": "PGS UI",
            "iOrderStatusId": 4, // Initiated
            "iPgProviderId": i_pg_provider_id,
            "iPgId": i_pg_id,
            "iReqPayModeId": i_pay_mode_id,
            "nReqConvenienceFee": n_convenience_fee,
        }),
    )
    .await;

    if order_t_ctx.i_message_code != code::WRITE_OK {
        tracing::warn!(
            order_no = %s_order_no,
            message_code = order_t_ctx.i_message_code,
            "getCCAvenueParameterDetails: OrderT insert did not return 101"
        );
        return Json(empty_cc_params()).into_response();
    }

    // --- Build the CC-Avenue request string ------------------------------------
    // moment().unix() -> seconds since epoch, as a string.
    let current_time_stamp = chrono::Utc::now().timestamp().to_string();

    // Billing / delivery details out of sExtraParam.
    let s_subscriber_name = js_field_or_empty(&extra, "sSubscriberName");
    let s_address = js_field_or_empty(&extra, "sAddress");
    let s_city_name = js_field_or_empty(&extra, "sCityName");
    let s_state_name = js_field_or_empty(&extra, "sStateName");
    let s_pin_code = js_field_or_empty(&extra, "sPinCode");
    let s_country_name = js_field_or_empty(&extra, "sCountryName");
    let s_mobile_no = js_field_or_empty(&extra, "sMobileNo");
    let s_email_id = js_field_or_empty(&extra, "sEmailId");
    let s_company_name = js_field_or_empty(&extra, "sCompanyName");
    let s_isp_code = js_field_or_empty(&extra, "sIspCode");
    let s_company_code = js_field_or_empty(&extra, "sCompanyCode");
    let s_unique_identification_no = js_field_or_empty(&extra, "sUniqueIdentificationNo");

    let sub_account_id = js_opt_or_empty(s_unique_merchant_id.as_ref()); // Sub_AccountID from PGS

    // IMPORTANT: insertion order matters — the request string is built by iterating
    // the object in insertion order, and the checksum is computed over that string.
    let cc_avenue_param: Vec<(&str, String)> = vec![
        ("tid", current_time_stamp.clone()),
        ("merchant_id", i_merchant_id.clone()),
        ("order_id", s_order_no.clone()), // PGS order number
        // amount / merchant_param4 have NO `? :` guard in Node: a missing value would
        // stringify to "undefined" — js_opt reproduces that exactly.
        ("amount", js_opt(n_final_payable_amount.as_ref())),
        ("currency", "INR".to_string()),
        ("redirect_url", s_redirect_url),
        ("cancel_url", s_cancel_url),
        ("billing_name", s_subscriber_name.clone()),
        ("billing_address", s_address.clone()),
        ("billing_city", s_city_name.clone()),
        ("billing_state", s_state_name.clone()),
        ("billing_zip", s_pin_code.clone()),
        ("billing_country", s_country_name.clone()),
        ("billing_tel", s_mobile_no),
        ("billing_email", s_email_id),
        ("delivery_name", s_subscriber_name),
        ("delivery_address", s_address),
        ("delivery_city", s_city_name),
        ("delivery_state", s_state_name),
        ("delivery_zip", s_pin_code),
        ("delivery_country", s_country_name),
        ("merchant_param1", s_company_name),
        ("merchant_param2", s_isp_code),
        ("merchant_param3", sub_account_id.clone()),
        ("merchant_param4", js_opt(n_settlement_amount.as_ref())),
        (
            "merchant_param5",
            format!("PG Solution|{s_company_code}|{s_unique_identification_no}"),
        ),
        ("promo_code", String::new()),
        ("customer_identifier", String::new()),
        // card_type also has no guard in Node.
        ("card_type", js_opt(s_pay_mode_code.as_ref())),
        ("sub_account_id", sub_account_id),
    ];

    // for (let key in CCAvenueParam) ccAvenueRequestParameters += key + "=" + v + "&";
    let mut cc_avenue_request_parameters = String::new();
    for (k, v) in &cc_avenue_param {
        cc_avenue_request_parameters.push_str(k);
        cc_avenue_request_parameters.push('=');
        cc_avenue_request_parameters.push_str(v);
        cc_avenue_request_parameters.push('&');
    }
    tracing::debug!(
        order_no = %s_order_no,
        request_len = cc_avenue_request_parameters.len(),
        "getCCAvenueParameterDetails request string built"
    );

    // AES-128-CBC(MD5(working key)) + hex — node-ccavenue compatible.
    let encrypted_check_sum =
        get_encrypted_checksum(&cc_avenue_request_parameters, &i_merchant_id, &s_merchant_key);

    // --- Request log ------------------------------------------------------------
    let req_log_ctx =
        db::insert_payment_gateway_order_request_log::insert_payment_gateway_order_request_log(
            &state.pool,
            &json!({
                "iOrderId": i_order_id,
                "sRequestDetails": cc_avenue_request_parameters,
                "sRequestDetailsEncrypted": encrypted_check_sum,
            }),
        )
        .await;

    if req_log_ctx.i_message_code == code::WRITE_OK {
        tracing::info!(
            order_no = %s_order_no,
            i_order_id = ?i_order_id,
            i_pg_id = ?i_pg_id,
            "getCCAvenueParameterDetails request log inserted"
        );
        Json(json!({
            "sSalt": s_salt,
            "sEncryptedCheckSum": encrypted_check_sum,
            "sServerIp": s_server_ip,
        }))
        .into_response()
    } else {
        tracing::warn!(
            order_no = %s_order_no,
            message_code = req_log_ctx.i_message_code,
            "getCCAvenueParameterDetails: request-log insert did not return 101"
        );
        Json(empty_cc_params()).into_response()
    }
}

// ---------------------------------------------------------------------------
// 2) getResponseCCAvenuePaymentFunction  (Node 453-610)
// ---------------------------------------------------------------------------

/// POST /api/getResponseCCAvenuePayment
///
/// The browser-facing redirect callback used by BOTH gateways:
///  * CC-Avenue posts `{ encResp, orderNo }`
///  * SSLCommerz posts `{ tran_id, status, ... }`
///
/// Both branches decrypt/parse the response, map the gateway status to the
/// internal status id, append an OrderT row and 302-redirect back to the client.
pub async fn get_response_cc_avenue_payment(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let has_ccavenue = body.get("encResp").is_some() && body.get("orderNo").is_some();
    let has_ssl = body.get("tran_id").is_some() && body.get("status").is_some();
    tracing::info!(
        has_ccavenue_payload = has_ccavenue,
        has_ssl_payload = has_ssl,
        order_no = ?body.get("orderNo"),
        tran_id = ?body.get("tran_id"),
        "getResponseCCAvenuePayment start"
    );

    // The whole Node body is wrapped in try/catch -> 500 { success:false, message }.
    match get_response_cc_avenue_payment_inner(&state, &body).await {
        Ok(resp) => resp,
        Err(e) => {
            tracing::error!(error = %e, "getResponseCCAvenuePayment failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "success": false, "message": e.to_string() })),
            )
                .into_response()
        }
    }
}

async fn get_response_cc_avenue_payment_inner(
    state: &AppState,
    body: &Value,
) -> anyhow::Result<Response> {
    // ---------- 1) CC-Avenue branch ----------
    if let (Some(enc_resp), Some(order_no)) = (
        body.get("encResp").and_then(Value::as_str),
        body.get("orderNo").and_then(Value::as_str),
    ) {
        // loadOrderContext enforces iOrderStatusId === 4 (Initiated).
        let ctx = load_order_context(&state.pool, order_no, false).await?;
        let order_p = &ctx.order_p;
        let extra = &ctx.extra;
        let client_c = &ctx.client_c;
        let pg_config = &ctx.pg_config;

        // ccav.redirectResponseToJson(encResp): AES-decrypt then parse `k=v&k=v`.
        let working_key = js_field_or_empty(pg_config, "sMerchantKey");
        let plain = crypto::ccavenue::decrypt(enc_resp, &working_key)
            .map_err(|e| anyhow::anyhow!("CCAvenue decrypt failed: {e}"))?;
        let decrypted = parse_kv_string(&plain);

        let i_pg_id = order_p.get("iPgId").and_then(as_i64_loose);
        tracing::info!(
            s_order_no = ?decrypted.get("order_id"),
            s_client_order_id = ?order_p.get("sClientOrderId"),
            i_pg_id = ?i_pg_id,
            order_status = ?decrypted.get("order_status"),
            tracking_id = ?decrypted.get("tracking_id"),
            "getResponseCCAvenuePayment CCAvenue decrypted"
        );

        // Map the gateway status text to our internal status id.
        let status_ctx = db::get_payment_gateway_order_status::get_payment_gateway_order_status(
            &state.pool,
            &json!({
                "iLimit": -1,
                "iPageNo": 0,
                "sPgStatus": js_opt(decrypted.get("order_status")),
                "iPgId": i_pg_id,
            }),
        )
        .await;
        // Node did `statusMap.data[0].iStatusId` — a miss throws and lands in the catch.
        let i_status_id = first_row(&status_ctx.data)
            .and_then(|r| r.get("iStatusId").and_then(as_i64_loose))
            .ok_or_else(|| anyhow::anyhow!("Cannot read properties of undefined (reading 'iStatusId')"))?;

        // Insert the transaction row.
        db::insert_payment_gateway_order_t::insert_payment_gateway_order_t(
            &state.pool,
            &json!({
                "sOrderNo": decrypted.get("order_id"),
                "sCallBy": "Payment Gateway (CCAvenue)",
                "iOrderStatusId": i_status_id,
                "sResponseDetails": qs_stringify(&decrypted),
                "sResponseDetailsEncrypted": enc_resp,
                "sPgRefTxnId": decrypted.get("tracking_id"),
                "sBankRefTxnId": decrypted.get("bank_ref_no"),
                "sResPayMode": decrypted.get("payment_mode"),
                "nResAmount": decrypted.get("amount"),
            }),
        )
        .await;
        tracing::info!(
            s_order_no = ?decrypted.get("order_id"),
            i_order_status_id = i_status_id,
            "getResponseCCAvenuePayment CCAvenue orderT inserted"
        );

        // Redirect back to the client (values-only, hex-encoded, URL-encoded).
        let base = js_or(
            client_c.get("sClientRedirectResponseUrl"),
            client_c.get("sClientRedirectFailUrl"),
        );
        let redirect_url = build_redirect_url(
            &base,
            &[
                hex::encode(js_opt(decrypted.get("order_id"))),
                hex_or_empty(extra.get("iIspId")),
                hex::encode(js_field_or_empty(order_p, "sClientOrderId")),
                hex_or_empty(extra.get("sIspCode")),
            ],
        );
        tracing::debug!(url_len = redirect_url.len(), "getResponseCCAvenuePayment redirecting (CCAvenue)");
        return Ok(redirect_302(&redirect_url));
    }

    // ---------- 2) SSLCommerz branch ----------
    if let (Some(tran_id), Some(ssl_status)) = (
        body.get("tran_id").and_then(Value::as_str),
        body.get("status").and_then(Value::as_str),
    ) {
        let ssl = body;
        let ctx = load_order_context(&state.pool, tran_id, false).await?;
        let order_p = &ctx.order_p;
        let extra = &ctx.extra;
        let client_c = &ctx.client_c;

        let i_pg_id = order_p.get("iPgId").and_then(as_i64_loose);
        tracing::info!(
            s_order_no = tran_id,
            s_client_order_id = ?order_p.get("sClientOrderId"),
            i_pg_id = ?i_pg_id,
            status = ssl_status,
            "getResponseCCAvenuePayment SSL received"
        );

        let status_ctx = db::get_payment_gateway_order_status::get_payment_gateway_order_status(
            &state.pool,
            &json!({
                "iLimit": -1,
                "iPageNo": 0,
                "sPgStatus": ssl_status,
                "iPgId": i_pg_id,
            }),
        )
        .await;
        let i_status_id = first_row(&status_ctx.data)
            .and_then(|r| r.get("iStatusId").and_then(as_i64_loose))
            .ok_or_else(|| anyhow::anyhow!("Cannot read properties of undefined (reading 'iStatusId')"))?;

        // JSON.stringify(ssl) for both the plain and the "encrypted" columns.
        let ssl_json = ssl.to_string();
        db::insert_payment_gateway_order_t::insert_payment_gateway_order_t(
            &state.pool,
            &json!({
                "sOrderNo": tran_id,
                "sCallBy": "SSL Commerce Gateway",
                "iOrderStatusId": i_status_id,
                "sResponseDetails": ssl_json,
                "sResponseDetailsEncrypted": ssl_json,
                "sPgRefTxnId": ssl.get("val_id"),
                "sBankRefTxnId": ssl.get("bank_tran_id"),
                "sResPayMode": ssl.get("card_type"),
                "nResAmount": ssl.get("amount"),
            }),
        )
        .await;
        tracing::info!(
            s_order_no = tran_id,
            i_order_status_id = i_status_id,
            "getResponseCCAvenuePayment SSL orderT inserted"
        );

        // VALID -> response url; otherwise fail url (falling back to the response url).
        let base = if ssl_status == "VALID" {
            js_opt_or_empty(client_c.get("sClientRedirectResponseUrl"))
        } else {
            js_or(
                client_c.get("sClientRedirectFailUrl"),
                client_c.get("sClientRedirectResponseUrl"),
            )
        };
        let redirect_url = build_redirect_url(
            &base,
            &[
                hex::encode(tran_id),
                hex_or_empty(extra.get("iIspId")),
                hex::encode(js_field_or_empty(order_p, "sClientOrderId")),
                hex_or_empty(extra.get("sIspCode")),
            ],
        );
        tracing::debug!(url_len = redirect_url.len(), "getResponseCCAvenuePayment redirecting (SSL)");
        return Ok(redirect_302(&redirect_url));
    }

    // ---------- Unrecognized payload ----------
    tracing::warn!("getResponseCCAvenuePayment: unrecognized payment response format");
    Ok((
        StatusCode::BAD_REQUEST,
        Json(json!({ "success": false, "message": "Unrecognized payment response format" })),
    )
        .into_response())
}

// ---------------------------------------------------------------------------
// 3) insertBmsPgOrderDetailsFunction  (Node 613-840)
// ---------------------------------------------------------------------------

/// POST /api/insertBmsPgOrderDetails
///
/// Entry point used by the calling party: decrypt `pgsDataArgs`, resolve the
/// client from its salt, insert OrderP (+ req-log + OrderT via the DB layer),
/// then either (a) hand the caller the SSLCommerz gateway URL (iPgId == 11) or
/// (b) hand back the PGS redirect URL with hex-encoded query values.
pub async fn insert_bms_pg_order_details(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let pgs_data_args = body.get("pgsDataArgs").cloned().unwrap_or(Value::Null);
    tracing::info!(
        has_pgs_data_args = !pgs_data_args.is_null(),
        "insertBmsPgOrderDetails start"
    );

    // Node: `if (pgsDataArgs) { ... }` — when absent NOTHING is sent at all.
    if pgs_data_args.is_null() {
        // NOTE: Node sent no response here (the request hangs); return an empty 200.
        return StatusCode::OK.into_response();
    }

    let encrypted_details = js_field_or_empty(&pgs_data_args, "encryptedDetails");
    let key = js_field_or_empty(&pgs_data_args, "key"); // NEVER logged

    // const oEncrypter = new Encrypter("aes-256-cbc", key, true);
    // const decryptedDetails = JSON.parse(oEncrypter.decrypt(encryptedDetails));
    let encrypter = crypto::Encrypter::new(key.clone());
    let decrypted_plain = match encrypter.decrypt(&encrypted_details) {
        Ok(p) => p,
        Err(e) => {
            tracing::error!(error = %e, "insertBmsPgOrderDetails: pgsDataArgs decrypt failed");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "success": false, "message": "decrypt failed" })),
            )
                .into_response();
        }
    };
    let decrypted_details: Value = match serde_json::from_str(&decrypted_plain) {
        Ok(v) => v,
        Err(e) => {
            tracing::error!(error = %e, "insertBmsPgOrderDetails: decrypted payload is not JSON");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "success": false, "message": "invalid decrypted payload" })),
            )
                .into_response();
        }
    };

    tracing::info!(
        s_client_order_id = ?decrypted_details.get("sClientOrderId"),
        has_salt = decrypted_details.get("sSalt").is_some(),
        "insertBmsPgOrderDetails decrypted"
    );

    // --- Resolve the client/gateway from the client salt -----------------------
    let gw_ctx = db::payment_gateway::get_payment_gateway(
        &state.pool,
        &json!({
            "sClientSalt": decrypted_details.get("sSalt"),
            "iLimit": -1,
            "iPageNo": 0,
        }),
    )
    .await;

    // Node destructured data[0] BEFORE checking data.length — a miss would throw.
    let gw_row = match first_row(&gw_ctx.data) {
        Some(r) => r,
        None => {
            tracing::error!("insertBmsPgOrderDetails: no gateway found for the supplied client salt");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({
                    "success": false,
                    "message": "Cannot destructure property 'sPgConfigJson' of 'data[0]' as it is undefined."
                })),
            )
                .into_response();
        }
    };
    let s_pg_config_data = parse_json_field(&gw_row, "sPgConfigJson");
    let i_pg_id = gw_row.get("iPgId").and_then(as_i64_loose);
    let i_pg_provider_id = gw_row.get("iPgProviderId").and_then(as_i64_loose);
    let i_client_id = gw_row.get("iClientId").cloned().unwrap_or(Value::Null);

    tracing::info!(
        i_client_id = ?i_client_id,
        i_pg_id = ?i_pg_id,
        i_pg_provider_id = ?i_pg_provider_id,
        "insertBmsPgOrderDetails gateway resolved"
    );

    // --- Destructure the decrypted payload, with the Node defaults --------------
    let s_client_order_id = js_field_or_empty(&decrypted_details, "sClientOrderId");
    // nAmount = "" + nAmount
    let n_amount = js_opt(decrypted_details.get("nAmount"));
    let s_email_id = decrypted_details.get("sEmailId").cloned().unwrap_or(Value::Null);
    let s_mobile_no = decrypted_details.get("sMobileNo").cloned().unwrap_or(Value::Null);
    // Defaults: sExtraParam / sSendDetails fall back to JSON.stringify(decryptedDetails)
    let decrypted_json_text = decrypted_details.to_string();
    let s_extra_param = decrypted_details
        .get("sExtraParam")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| decrypted_json_text.clone());
    let s_send_details = decrypted_details
        .get("sSendDetails")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| decrypted_json_text.clone());
    let j_bifurcation_data = decrypted_details
        .get("jBifurcationData")
        .cloned()
        .unwrap_or(Value::Null);
    let s_send_details_encrypted = decrypted_details
        .get("sSendDetailsEncrypted")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| encrypted_details.clone());

    // --- Insert OrderP (chains req-log + OrderT inside the DB layer) ------------
    let order_p_ctx = db::insert_payment_gateway_order_p::insert_payment_gateway_order_p(
        &state.pool,
        &json!({
            "sClientOrderId": s_client_order_id,
            "nAmount": n_amount,
            "iClientId": i_client_id,
            "sEmailId": s_email_id,
            "sMobileNo": s_mobile_no,
            "sExtraParam": s_extra_param,
            "sSendDetails": s_send_details,
            "sSendDetailsEncrypted": s_send_details_encrypted,
            "iPgId": i_pg_id,
            "iPgProviderId": i_pg_provider_id,
            "jBifurcationData": j_bifurcation_data,
        }),
    )
    .await;
    // The DB layer returns the inserted row(s) in `data`; Node read them straight
    // off the response object (responseOrderP.sOrderNo / .nPayAmount / ...).
    let order_p_row = first_row(&order_p_ctx.data).unwrap_or(Value::Null);

    tracing::info!(
        client_order_id = %s_client_order_id,
        i_pg_id = ?i_pg_id,
        s_order_no = ?order_p_row.get("sOrderNo"),
        message_code = order_p_ctx.i_message_code,
        "insertBmsPgOrderDetails orderP inserted"
    );

    // Buffer.from(x).toString("hex") — note iClientId arrives from pg as a STRING
    // (int8), so hex-encoding its text form is exactly what Node did.
    let s_encrypted_client_order_id = hex::encode(&s_client_order_id);
    let s_encrypted_client_id = hex::encode(js_value_to_string(&i_client_id));
    let n_encrypted_amount = hex::encode(&n_amount);

    // --- SSLCommerz session payload (built unconditionally in Node) -------------
    let payment_data: Vec<(String, String)> = vec![
        ("store_id".into(), js_field_or_undefined(&s_pg_config_data, "iMerchantId")),
        ("store_passwd".into(), js_field_or_undefined(&s_pg_config_data, "sMerchantKey")),
        (
            "total_amount".into(),
            js_or_val(order_p_row.get("nPayAmount"), &n_amount),
        ),
        (
            "currency".into(),
            js_or_str(s_pg_config_data.get("currency"), "BDT"),
        ),
        (
            "tran_id".into(),
            js_opt(order_p_row.get("sOrderNo")),
        ),
        ("success_url".into(), js_field_or_undefined(&s_pg_config_data, "sRedirectUrl")),
        ("fail_url".into(), js_field_or_undefined(&s_pg_config_data, "sfail_url")),
        ("cancel_url".into(), js_field_or_undefined(&s_pg_config_data, "sCancelUrl")),
        ("ipn_url".into(), js_field_or_undefined(&s_pg_config_data, "ipn_url")),
        (
            "cus_name".into(),
            js_or_str(order_p_row.get("sSubscriberName"), "Customer Name"),
        ),
        (
            "cus_email".into(),
            // responseOrderP.sEmailId || sEmailId || "customer@email.com"
            js_or3(
                order_p_row.get("sEmailId"),
                Some(&s_email_id),
                "customer@email.com",
            ),
        ),
        (
            "cus_add1".into(),
            js_or_str(order_p_row.get("sFullAddress"), "Customer Address"),
        ),
        ("cus_city".into(), js_or_str(order_p_row.get("sCityName"), "City")),
        ("cus_state".into(), js_or_str(order_p_row.get("sStateName"), "State")),
        (
            "cus_postcode".into(),
            // sCityPinCode || sAreaPinCode || "000000"
            js_or3(
                order_p_row.get("sCityPinCode"),
                order_p_row.get("sAreaPinCode"),
                "000000",
            ),
        ),
        (
            "cus_country".into(),
            js_or_str(order_p_row.get("sCountryName"), "Country"),
        ),
        (
            "cus_phone".into(),
            js_or3(
                order_p_row.get("sMobileNo"),
                Some(&s_mobile_no),
                "00000000000",
            ),
        ),
        ("shipping_method".into(), "NO".into()),
        (
            "product_name".into(),
            js_or_str(order_p_row.get("sPayingFor"), "Product"),
        ),
        ("product_category".into(), "Service".into()),
        ("product_profile".into(), "non-physical-goods".into()),
        ("language".into(), "en".into()),
    ];

    // --- Branch on the OrderP insert result -------------------------------------
    let response: Value = if order_p_ctx.i_message_code == code::WRITE_OK {
        if i_pg_id == Some(11) {
            // SSLCommerz — POST the session request as x-www-form-urlencoded.
            let server_ip = js_field_or_undefined(&s_pg_config_data, "sServerIP");
            let client = reqwest::Client::new();
            match client.post(&server_ip).form(&payment_data).send().await {
                Ok(resp) => {
                    let ssl_body: Value = resp.json().await.unwrap_or(Value::Null);
                    match ssl_body.get("GatewayPageURL").and_then(Value::as_str) {
                        Some(url) if !url.is_empty() => {
                            tracing::info!(
                                client_order_id = %s_client_order_id,
                                s_order_no = ?order_p_row.get("sOrderNo"),
                                i_pg_id = ?i_pg_id,
                                has_gateway_page_url = true,
                                "insertBmsPgOrderDetails SSL gateway URL received"
                            );
                            json!({ "data": [{
                                "success": true,
                                "URL": url,
                                "sResponseData": ssl_body,
                            }]})
                        }
                        _ => {
                            tracing::warn!(
                                client_order_id = %s_client_order_id,
                                s_order_no = ?order_p_row.get("sOrderNo"),
                                i_pg_id = ?i_pg_id,
                                "insertBmsPgOrderDetails SSL missing GatewayPageURL"
                            );
                            json!({ "data": [{
                                "success": false,
                                "URL": "",
                                "sResponseData": "Failed to get payment gateway URL",
                            }]})
                        }
                    }
                }
                Err(error) => {
                    tracing::error!(
                        client_order_id = %s_client_order_id,
                        s_order_no = ?order_p_row.get("sOrderNo"),
                        i_pg_id = ?i_pg_id,
                        error = %error,
                        "insertBmsPgOrderDetails SSL error"
                    );
                    json!({ "data": [{
                        "success": false,
                        "URL": "",
                        "sResponseData": format!("Error connecting to payment gateway: {error}"),
                    }]})
                }
            }
        } else {
            // Everything else -> redirect the caller to the PGS pay-mode page.
            let pgs_redirect_url = std::env::var("PGSRedirectUrl").unwrap_or_default();
            json!({ "data": [{
                "success": true,
                "URL": format!("{pgs_redirect_url}?{s_encrypted_client_id}&{s_encrypted_client_order_id}&{n_encrypted_amount}"),
                "sResponseData": "",
            }]})
        }
    } else {
        json!({ "data": [{
            "success": false,
            "URL": "",
            "sResponseData": s_encrypted_client_order_id,
        }]})
    };

    Json(response).into_response()
}

// ---------------------------------------------------------------------------
// 4) getPGSOrderStatusFunction  (Node 859-972)
// ---------------------------------------------------------------------------

/// POST /api/getPGSOrderStatus — encrypted order status for the PGS UI.
///
/// Thin HTTP wrapper; the logic lives in [`get_pgs_order_status_core`] so the SSE
/// `/events` route can drive it directly.
pub async fn get_pgs_order_status(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let out = get_pgs_order_status_core(&state, &body).await;
    Json(out)
}

/// Core of `getPGSOrderStatusFunction`, callable without an HTTP response.
///
/// Returns the `pgsDataArgs` object. When `bIsFromSSE` is set AND the order has
/// reached a settled status (2 Cancelled / 3 Expired / 5 Success / 6 Failed) it
/// instead pushes the client redirect URL down the SSE channel and returns
/// `Value::Null` (Node `return sendToClient(...)`, which never answered the HTTP
/// request at all).
pub async fn get_pgs_order_status_core(state: &AppState, body: &Value) -> Value {
    let s_encrypted_order_no = body
        .get("sEncryptedOrderNo")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let _s_encrypted_client_order_id = body.get("sEncryptedClientOrderId").cloned(); // read by Node, unused
    let _is_call_by_sync_service = body.get("isCallBySyncService").cloned(); // read by Node, unused
    let b_is_from_sse = js_truthy(body.get("bIsFromSSE"));

    // Buffer.from(sEncryptedOrderNo, "hex").toString()
    let s_order_no = hex::decode(s_encrypted_order_no)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default();

    tracing::debug!(
        order_no = %s_order_no,
        b_is_from_sse,
        "getPGSOrderStatus start"
    );

    let order_ctx = db::get_payment_gateway_order_p::get_payment_gateway_order_p(
        &state.pool,
        &json!({ "iLimit": -1, "iPageNo": 0, "sOrderNo": s_order_no }),
    )
    .await;

    let Some(row) = first_row(&order_ctx.data) else {
        // else -> pgsDataArgs = { encryptedDetails: "", key: "" }
        tracing::debug!(order_no = %s_order_no, "getPGSOrderStatus: order not found");
        return json!({ "encryptedDetails": "", "key": "" });
    };

    // Destructure the order row (names mirror the Node destructuring 1:1).
    let s_order_no = js_field_or_empty(&row, "sOrderNo"); // shadows, as in Node
    let s_pg_ref_txn_id = row.get("sPgRefTxnId").cloned().unwrap_or(Value::Null);
    let s_response_pay_mode = row.get("sResponsePayMode").cloned().unwrap_or(Value::Null);
    let s_pg_name = row.get("sPgName").cloned().unwrap_or(Value::Null);
    let s_order_status = row.get("sOrderStatus").cloned().unwrap_or(Value::Null);
    let s_bank_ref_txn_id = row.get("sBankRefTxnId").cloned().unwrap_or(Value::Null);
    let s_client_order_id = js_field_or_empty(&row, "sClientOrderId");
    let n_pay_amount = row.get("nPayAmount").cloned().unwrap_or(Value::Null);
    let i_order_status_id = row.get("iOrderStatusId").and_then(as_i64_loose);

    // let sExtraParameter = JSON.parse(sExtraParam); let { sSalt: sKey } = sExtraParameter;
    let s_extra_parameter = parse_json_field(&row, "sExtraParam");
    let s_key = js_field_or_empty(&s_extra_parameter, "sSalt"); // NEVER logged

    // The payload handed back to the client (encrypted with the client's own key).
    let payment_gateway_order_response = json!({
        "sPgRefTxnId": s_pg_ref_txn_id,
        "sPgSolRefTxnId": s_order_no,
        "sBankRefTxnId": s_bank_ref_txn_id,
        // "" + nPayAmount — amount WITHOUT the convenience fee (audit 20-Oct-2022).
        "nResAmount": js_value_to_string(&n_pay_amount),
        "sOrderStatus": s_order_status,
        "sPayMode": s_response_pay_mode,
        "sPgName": s_pg_name,
    });

    let encrypter = crypto::Encrypter::new(s_key.clone());
    let to_encrypt = json!({
        "sOrderId": s_client_order_id,
        "PaymentGatewayOrderResponse": payment_gateway_order_response,
    })
    .to_string();

    let encrypted_details = match encrypter.encrypt(&to_encrypt) {
        Ok(e) => e,
        Err(e) => {
            tracing::error!(order_no = %s_order_no, error = %e, "getPGSOrderStatus: encrypt failed");
            return json!({ "encryptedDetails": "", "key": "" });
        }
    };

    // Node round-tripped the payload back through decrypt() purely as a debug check;
    // keep the round-trip (result unused) so a bad key surfaces the same way.
    match encrypter.decrypt(&encrypted_details) {
        Ok(_) => tracing::debug!(order_no = %s_order_no, "getPGSOrderStatus: pgsDataArgs round-trip ok"),
        Err(e) => tracing::warn!(order_no = %s_order_no, error = %e, "getPGSOrderStatus: pgsDataArgs round-trip failed"),
    }

    let pgs_data_args = json!({
        "encryptedDetails": encrypted_details,
        "key": s_key,
    });

    // if (bIsFromSSE && [2,3,5,6].includes(iOrderStatusId)) -> push and return.
    if b_is_from_sse && matches!(i_order_status_id, Some(2) | Some(3) | Some(5) | Some(6)) {
        let client_config = parse_json_field(&row, "sClientConfigJson");
        let base = js_opt_or_empty(client_config.get("sClientRedirectResponseUrl"));
        let redirect_url = build_redirect_url(
            &base,
            &[
                hex::encode(&s_order_no),
                hex_or_empty(s_extra_parameter.get("iIspId")),
                hex::encode(&s_client_order_id),
                hex_or_empty(s_extra_parameter.get("sIspCode")),
            ],
        );
        tracing::info!(
            order_no = %s_order_no,
            i_order_status_id = ?i_order_status_id,
            url_len = redirect_url.len(),
            "getPGSOrderStatus pushing settled status over SSE"
        );
        state.sse.send(&s_order_no, redirect_url);
        // NOTE: Node `return sendToClient(...)` — the HTTP response was never sent
        // when this branch ran. We return JSON null instead of hanging the request.
        return Value::Null;
    }

    pgs_data_args
}

// ---------------------------------------------------------------------------
// 5) getPGSOrderStatusSyncServiceFunction  (Node 1391-1482)
// ---------------------------------------------------------------------------

/// POST /api/getPGSOrderStatusSyncService — same encrypted payload as
/// [`get_pgs_order_status`], but keyed on `sClientOrderId` and with no SSE push.
pub async fn get_pgs_order_status_sync_service(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let s_client_order_id_in = body.get("sClientOrderId").cloned().unwrap_or(Value::Null);
    tracing::debug!(
        client_order_id = ?s_client_order_id_in,
        "getPGSOrderStatusSyncService start"
    );

    let empty = json!({ "encryptedDetails": "", "key": "" });

    // if (sClientOrderId) { ... } else -> empty args
    if !js_truthy(Some(&s_client_order_id_in)) {
        return Json(empty);
    }

    let order_ctx = db::get_payment_gateway_order_p::get_payment_gateway_order_p(
        &state.pool,
        &json!({
            "iLimit": -1,
            "iPageNo": 0,
            "sClientOrderId": js_value_to_string(&s_client_order_id_in),
        }),
    )
    .await;

    let Some(row) = first_row(&order_ctx.data) else {
        tracing::debug!("getPGSOrderStatusSyncService: order not found");
        return Json(empty);
    };

    let s_order_no = js_field_or_empty(&row, "sOrderNo");
    let s_pg_ref_txn_id = row.get("sPgRefTxnId").cloned().unwrap_or(Value::Null);
    let s_response_pay_mode = row.get("sResponsePayMode").cloned().unwrap_or(Value::Null);
    let s_pg_name = row.get("sPgName").cloned().unwrap_or(Value::Null);
    let s_order_status = row.get("sOrderStatus").cloned().unwrap_or(Value::Null);
    let s_bank_ref_txn_id = row.get("sBankRefTxnId").cloned().unwrap_or(Value::Null);
    let s_client_order_id = js_field_or_empty(&row, "sClientOrderId"); // shadows the input
    let n_pay_amount = row.get("nPayAmount").cloned().unwrap_or(Value::Null);

    let s_extra_parameter = parse_json_field(&row, "sExtraParam");
    let s_key = js_field_or_empty(&s_extra_parameter, "sSalt"); // NEVER logged

    let payment_gateway_order_response = json!({
        "sPgRefTxnId": s_pg_ref_txn_id,
        "sPgSolRefTxnId": s_order_no,
        "sBankRefTxnId": s_bank_ref_txn_id,
        // amount WITHOUT the convenience fee (audit 20-Oct-2022)
        "nResAmount": js_value_to_string(&n_pay_amount),
        "sOrderStatus": s_order_status,
        "sPayMode": s_response_pay_mode,
        "sPgName": s_pg_name,
    });

    let encrypter = crypto::Encrypter::new(s_key.clone());
    let to_encrypt = json!({
        "sOrderId": s_client_order_id,
        "PaymentGatewayOrderResponse": payment_gateway_order_response,
    })
    .to_string();

    let encrypted_details = match encrypter.encrypt(&to_encrypt) {
        Ok(e) => e,
        Err(e) => {
            tracing::error!(order_no = %s_order_no, error = %e, "getPGSOrderStatusSyncService: encrypt failed");
            return Json(empty);
        }
    };

    // Debug round-trip, exactly as the Node code did (result unused).
    match encrypter.decrypt(&encrypted_details) {
        Ok(_) => tracing::debug!(order_no = %s_order_no, "getPGSOrderStatusSyncService round-trip ok"),
        Err(e) => tracing::warn!(order_no = %s_order_no, error = %e, "getPGSOrderStatusSyncService round-trip failed"),
    }

    Json(json!({ "encryptedDetails": encrypted_details, "key": s_key }))
}

// ---------------------------------------------------------------------------
// 6) getCCAvenuePaymentStatusHookFunction  (Node 1484-1682)
// ---------------------------------------------------------------------------

/// POST /api/getCCAvenuePaymentStatusHook — CC-Avenue server-to-server webhook.
///
/// If the order is not already terminal (5 Success / 6 Failed) we map the gateway
/// status and append an OrderT row; otherwise we only append a response-log row.
pub async fn get_cc_avenue_payment_status_hook(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let order_id = body.get("order_id").cloned().unwrap_or(Value::Null);
    let enc_resp = js_field_or_empty(&body, "encResp");
    tracing::info!(
        order_id = ?order_id,
        has_enc_resp = !enc_resp.is_empty(),
        "getCCAvenuePaymentStatusHook start"
    );

    // The Node body is wrapped in try/catch -> res.send("Something went wrong : " + ex)
    match get_cc_avenue_payment_status_hook_inner(&state, &order_id, &enc_resp).await {
        Ok(resp) => resp,
        Err(ex) => {
            tracing::error!(order_id = ?order_id, error = %ex, "getCCAvenuePaymentStatusHook failed");
            text_200(&format!("Something went wrong : {ex}"))
        }
    }
}

async fn get_cc_avenue_payment_status_hook_inner(
    state: &AppState,
    order_id: &Value,
    enc_resp: &str,
) -> anyhow::Result<Response> {
    let order_ctx = db::get_payment_gateway_order_p::get_payment_gateway_order_p(
        &state.pool,
        &json!({ "iLimit": -1, "iPageNo": 0, "sOrderNo": order_id }),
    )
    .await;

    let Some(row) = first_row(&order_ctx.data) else {
        // NOTE: Node sent no response here (the request hangs); return an empty 200.
        tracing::warn!(order_id = ?order_id, "getCCAvenuePaymentStatusHook: order not found");
        return Ok(StatusCode::OK.into_response());
    };

    // iOrderStatusId is used so a settled order is not re-inserted into OrderT.
    let i_client_id = row.get("iClientId").and_then(as_i64_loose);
    let i_pg_id_order = row.get("iPgId").and_then(as_i64_loose);
    let i_order_id = row.get("iOrderId").and_then(as_i64_loose);
    let i_order_status_id = row.get("iOrderStatusId").and_then(as_i64_loose);
    let _n_pay_amount = row.get("nPayAmount").cloned(); // read by Node; the amount check is commented out there

    let pg_ctx = db::payment_gateway::get_payment_gateway(
        &state.pool,
        &json!({
            "iLimit": -1,
            "iPageNo": 0,
            "iClientId": i_client_id,
            "iPgId": i_pg_id_order,
        }),
    )
    .await;

    let Some(pg_row) = first_row(&pg_ctx.data) else {
        // NOTE: Node sent no response here (the request hangs); return an empty 200.
        tracing::warn!(order_id = ?order_id, "getCCAvenuePaymentStatusHook: no gateway config");
        return Ok(StatusCode::OK.into_response());
    };

    let i_pg_id = pg_row.get("iPgId").and_then(as_i64_loose); // shadows, as in Node
    let pg_config = parse_json_field(&pg_row, "sPgConfigJson");
    let s_merchant_key = js_field_or_empty(&pg_config, "sMerchantKey"); // NEVER logged

    // ccav.redirectResponseToJson(encResp)
    let plain = crypto::ccavenue::decrypt(enc_resp, &s_merchant_key)
        .map_err(|e| anyhow::anyhow!("CCAvenue decrypt failed: {e}"))?;
    let decrypted_json_response = parse_kv_string(&plain);

    // if (iOrderStatusId !== 5 && iOrderStatusId !== 6)
    //   NOTE: the original also had `&& decryptedJsonResponse.amount == nPayAmount`
    //   commented out — preserved as a comment here, deliberately not enforced.
    if i_order_status_id != Some(5) && i_order_status_id != Some(6) {
        let order_status = decrypted_json_response.get("order_status").cloned();
        let status_ctx = db::get_payment_gateway_order_status::get_payment_gateway_order_status(
            &state.pool,
            &json!({
                "iLimit": -1,
                "iPageNo": 0,
                "sPgStatus": js_opt(order_status.as_ref()),
                "iPgId": i_pg_id,
            }),
        )
        .await;

        let Some(status_row) = first_row(&status_ctx.data) else {
            // NOTE: Node sent no response here (the request hangs); return an empty 200.
            tracing::warn!(order_id = ?order_id, "getCCAvenuePaymentStatusHook: no status mapping");
            return Ok(StatusCode::OK.into_response());
        };
        let i_status_id = status_row.get("iStatusId").and_then(as_i64_loose);
        let _s_status = status_row.get("sStatus").cloned(); // destructured by Node, unused

        let order_t_args = json!({
            "sOrderNo": decrypted_json_response.get("order_id"),
            "sCallBy": "Payment Gateway Hook",
            "iOrderStatusId": i_status_id,
            "sResponseDetails": format!("callby=pgsHook&{}", qs_stringify(&decrypted_json_response)),
            "sResponseDetailsEncrypted": enc_resp,
            "sPgRefTxnId": decrypted_json_response.get("tracking_id"),
            "sBankRefTxnId": decrypted_json_response.get("bank_ref_no"),
            "sResPayMode": decrypted_json_response.get("payment_mode"),
            "nResAmount": decrypted_json_response.get("amount"),
        });
        tracing::info!(
            s_order_no = ?order_t_args.get("sOrderNo"),
            i_order_status_id = ?i_status_id,
            "getCCAvenuePaymentStatusHook orderT prepared"
        );

        let response_order_t =
            db::insert_payment_gateway_order_t::insert_payment_gateway_order_t(&state.pool, &order_t_args)
                .await;

        if response_order_t.i_message_code == code::WRITE_OK {
            tracing::info!(
                s_order_no = ?order_t_args.get("sOrderNo"),
                i_order_status_id = ?i_status_id,
                "getCCAvenuePaymentStatusHook orderT inserted"
            );
            Ok(text_200("PGS Hook Executed Successfully"))
        } else {
            tracing::error!(
                s_order_no = ?order_t_args.get("sOrderNo"),
                message_code = response_order_t.i_message_code,
                "getCCAvenuePaymentStatusHook orderT insert failed"
            );
            Ok(text_200("Something went wrong"))
        }
    } else {
        // Already Success/Failed in OrderP -> only append to the response log.
        let pg_response_data = json!({
            "iOrderId": i_order_id,
            "sResponseDetails": format!("callby=pgsHook&{}", qs_stringify(&decrypted_json_response)),
            "sResponseDetailsEncrypted": enc_resp,
        });
        tracing::info!(
            i_order_id = ?i_order_id,
            order_id = ?order_id,
            i_order_status_id = ?i_order_status_id,
            reason = "Already terminal (5/6); response-log only",
            "getCCAvenuePaymentStatusHook response-only log"
        );

        let response_order_t =
            db::insert_payment_gateway_order_response_log::insert_payment_gateway_order_response_log(
                &state.pool,
                &pg_response_data,
            )
            .await;

        if response_order_t.i_message_code == code::WRITE_OK {
            Ok(text_200("PGS Hook Executed Successfully"))
        } else {
            tracing::error!(
                i_order_id = ?i_order_id,
                message_code = response_order_t.i_message_code,
                "getCCAvenuePaymentStatusHook response log failed"
            );
            Ok(text_200("Something went wrong"))
        }
    }
}

// ---------------------------------------------------------------------------
// 7) getCCAvenuePaymentStatusFunction  (Node 975-1387)
// ---------------------------------------------------------------------------

/// POST /api/getCCAvenuePaymentStatus — the payment sync service.
///
/// Pulls every pending order (or the single `sOrderNo` supplied) and, per order:
///  * `bMarkFailed`  -> auto-expire (1 -> 3) / auto-fail (else -> 6) via OrderT;
///  * `iPgId == 11`  -> SSLCommerz validation GET, map status, insert OrderT;
///  * `iReqPayModeId == 4 && iOrderStatusId != 4` -> HDFC UPI dynamic-QR sync POST,
///    decrypt the response and feed it into `upiCallbackResponse`;
///  * otherwise      -> CC-Avenue `orderStatusTracker` POST, decrypt + insert OrderT.
///
/// NOTE: the Node version fired the CC-Avenue / HDFC HTTP calls WITHOUT awaiting
/// them (`axios.request(config).then(...)`) and answered the caller immediately.
/// We await them so the DB side-effects are deterministic; the observable
/// side-effects are identical, only their timing relative to the reply differs.
pub async fn get_cc_avenue_payment_status(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let s_order_no = body.get("sOrderNo").cloned().unwrap_or(Value::Null);
    tracing::info!(order_no = ?s_order_no, "getCCAvenuePaymentStatus start");

    match get_cc_avenue_payment_status_inner(&state, &s_order_no).await {
        Ok(()) => text_200("Payment Synced Successfully "),
        Err(ex) => {
            tracing::error!(error = %ex, "getCCAvenuePaymentStatus failed");
            text_200(&format!("Something went wrong : {ex}"))
        }
    }
}

async fn get_cc_avenue_payment_status_inner(
    state: &AppState,
    s_order_no: &Value,
) -> anyhow::Result<()> {
    // Pending orders (isCallBySyncService widens the filter to statuses 4/1 and
    // same-day failures); bIsDynamicQr:false keeps QR orders out of this sweep.
    let order_ctx = db::get_payment_gateway_order_p::get_payment_gateway_order_p(
        &state.pool,
        &json!({
            "iLimit": -1,
            "iPageNo": 0,
            "sOrderNo": s_order_no,
            "isCallBySyncService": true,
            "bIsDynamicQr": false,
        }),
    )
    .await;

    let rows = match order_ctx.data.as_array() {
        Some(r) if !r.is_empty() => r.clone(),
        _ => {
            tracing::debug!("getCCAvenuePaymentStatus: no pending orders");
            return Ok(());
        }
    };
    tracing::debug!(pending = rows.len(), "getCCAvenuePaymentStatus pending orders");

    let client = reqwest::Client::new();

    for itm in rows {
        let i_order_id = itm.get("iOrderId").and_then(as_i64_loose);
        let itm_order_no = js_field_or_empty(&itm, "sOrderNo");
        let i_order_status_id = itm.get("iOrderStatusId").and_then(as_i64_loose);
        let b_mark_failed = js_truthy(itm.get("bMarkFailed"));

        // ---- (a) timed-out order: auto expire / auto fail --------------------
        if b_mark_failed {
            let expired = i_order_status_id == Some(1);
            let new_status = if expired { 3 } else { 6 };
            let text = format!(
                "Payment Auto {} By PGS",
                if expired { "Expired" } else { "Failed" }
            );
            tracing::info!(
                order_no = %itm_order_no,
                i_order_id = ?i_order_id,
                from_status = ?i_order_status_id,
                to_status = new_status,
                "getCCAvenuePaymentStatus auto-marking order"
            );
            // Node did not await this call — the side-effect is the same.
            db::insert_payment_gateway_order_t::insert_payment_gateway_order_t(
                &state.pool,
                &json!({
                    "sOrderNo": itm_order_no,
                    "iOrderId": i_order_id,
                    "sCallBy": "Payment Sync Service",
                    "iOrderStatusId": new_status,
                    "sResponseDetails": text,
                    "sResponseDetailsEncrypted": text,
                }),
            )
            .await;
            continue;
        }

        // ---- (b) live gateway lookup ----------------------------------------
        let pg_ctx = db::payment_gateway::get_payment_gateway(
            &state.pool,
            &json!({
                "iLimit": -1,
                "iPageNo": 0,
                "iClientId": itm.get("iClientId"),
                "iPgId": itm.get("iPgId"),
            }),
        )
        .await;

        let Some(pg_row) = first_row(&pg_ctx.data) else {
            tracing::debug!(order_no = %itm_order_no, "getCCAvenuePaymentStatus: no gateway config; skipping");
            continue;
        };

        let i_pg_id = pg_row.get("iPgId").and_then(as_i64_loose);
        let pg_config = parse_json_field(&pg_row, "sPgConfigJson");
        let i_merchant_id = js_field_or_empty(&pg_config, "iMerchantId");
        let s_merchant_key = js_field_or_empty(&pg_config, "sMerchantKey"); // NEVER logged
        let s_salt = js_field_or_empty(&pg_config, "sSalt"); // CC-Avenue access code — NEVER logged
        let s_pg_sync_url = js_field_or_empty(&pg_config, "sPgSyncUrl");
        let hdfc_merchant_id_for_qr = js_field_or_empty(&pg_config, "HDFCMerchantIDForQR");

        // Encrypted `{"order_no":"..."}` payload — only non-empty for iPgId == 9.
        let post_string = get_return_request_post_string(
            i_pg_id.unwrap_or(0),
            &i_merchant_id,
            &s_merchant_key,
            &itm_order_no,
        );

        if i_pg_id == Some(11) {
            // ---------------- SSLCommerz validation ---------------------------
            let val_id = js_field_or_empty(&itm, "sPgRefTxnId");
            if val_id.is_empty() {
                tracing::debug!(order_no = %itm_order_no, "SSL sync: no val_id; skipping order");
                continue; // Skip this order if no validation ID
            }

            let ssl_validation_url = format!(
                "{s_pg_sync_url}?val_id={val_id}&store_id={i_merchant_id}&store_passwd={s_merchant_key}&v=1&format=json"
            );

            match client.get(&ssl_validation_url).send().await {
                Ok(resp) => {
                    let ssl_response: Value = resp.json().await.unwrap_or(Value::Null);
                    let ssl_status = ssl_response.get("status").cloned();
                    if js_truthy(ssl_status.as_ref()) {
                        let status_ctx =
                            db::get_payment_gateway_order_status::get_payment_gateway_order_status(
                                &state.pool,
                                &json!({
                                    "iLimit": -1,
                                    "iPageNo": 0,
                                    "sPgStatus": js_opt(ssl_status.as_ref()),
                                    "iPgId": i_pg_id,
                                }),
                            )
                            .await;

                        if let Some(status_row) = first_row(&status_ctx.data) {
                            let i_status_id = status_row.get("iStatusId").and_then(as_i64_loose);
                            let response_order_t =
                                db::insert_payment_gateway_order_t::insert_payment_gateway_order_t(
                                    &state.pool,
                                    &json!({
                                        "sOrderNo": ssl_response.get("tran_id"),
                                        "sCallBy": "Payment Sync Service",
                                        "iOrderStatusId": i_status_id,
                                        "sResponseDetails": ssl_response.to_string(),
                                        // SSL doesn't need encrypted data
                                        "sResponseDetailsEncrypted": ssl_response.to_string(),
                                        "sPgRefTxnId": ssl_response.get("val_id"),
                                        "sBankRefTxnId": ssl_response.get("bank_tran_id"),
                                        "sResPayMode": ssl_response.get("card_type"),
                                        "nResAmount": ssl_response.get("amount"),
                                    }),
                                )
                                .await;

                            if response_order_t.i_message_code == code::WRITE_OK {
                                tracing::info!(
                                    s_order_no = ?ssl_response.get("tran_id"),
                                    "SSL Payment status updated successfully for order"
                                );
                            } else {
                                tracing::error!(
                                    s_order_no = ?ssl_response.get("tran_id"),
                                    message_code = response_order_t.i_message_code,
                                    "Error inserting SSL payment record"
                                );
                            }
                        } else {
                            tracing::error!(
                                order_no = %itm_order_no,
                                "SSL payment status mapping not found"
                            );
                        }
                    } else {
                        tracing::error!(order_no = %itm_order_no, "Invalid SSL validation response format");
                    }
                }
                Err(axios_error) => {
                    // Node logged both the axios message and error.response?.data.
                    tracing::error!(
                        order_no = %itm_order_no,
                        error = %axios_error,
                        "Error in SSL API request"
                    );
                }
            }
        } else if itm.get("iReqPayModeId").and_then(as_i64_loose) == Some(4)
            && i_order_status_id != Some(4)
        {
            // ---------------- HDFC UPI dynamic-QR sync ------------------------
            // `UPI_URL` is read from the provider config in Node but never used in
            // this function — kept for parity (prefixed with `_`).
            let mut _upi_url = String::new();
            let mut upi_secret_key = String::new(); // NEVER logged
            let mut hdfc_dynamic_qr_sync_url = String::new();

            let prov_ctx = db::get_pg_provider_config::get_pg_provider_config(
                &state.pool,
                &json!({ "iPgProviderId": itm.get("iPgProviderId") }),
            )
            .await;
            if let Some(prov_row) = first_row(&prov_ctx.data) {
                let provider_config = parse_json_field(&prov_row, "sPgConfigJson");
                _upi_url = js_or_str(provider_config.get("HDFC_UPI_API_URL"), &_upi_url);
                upi_secret_key =
                    js_or_str(provider_config.get("CCAvenue_Upi_Secret_Key"), &upi_secret_key);
                hdfc_dynamic_qr_sync_url = js_or_str(
                    provider_config.get("HDFC_DYNAMIC_QR_SYNC_URL"),
                    &hdfc_dynamic_qr_sync_url,
                );
            }

            // `${HDFCMerchantIDForQR}|${sOrderNo}||||||||||||NA`
            let sync_payment_decrypted_params =
                format!("{hdfc_merchant_id_for_qr}|{itm_order_no}||||||||||||NA");

            let encrypted_data =
                match crypto::hdfc::encrypt(&sync_payment_decrypted_params, &upi_secret_key) {
                    Ok(e) => e,
                    Err(e) => {
                        tracing::error!(order_no = %itm_order_no, error = %e, "UPI sync: request encrypt failed");
                        continue;
                    }
                };

            let url = if !hdfc_dynamic_qr_sync_url.is_empty() {
                hdfc_dynamic_qr_sync_url
            } else {
                std::env::var("HDFC_DYNAMIC_QR_SYNC_URL").unwrap_or_default()
            };

            let payload = json!({
                "requestMsg": encrypted_data,
                "pgMerchantId": hdfc_merchant_id_for_qr,
            });
            tracing::debug!(order_no = %itm_order_no, "UPI sync: posting to HDFC dynamic-QR sync url");

            match client
                .post(&url)
                .header("Content-Type", "application/json")
                .json(&payload)
                .send()
                .await
            {
                Ok(resp) => {
                    // Node handed `response.data` (the raw body) straight to decrypt().
                    let raw = resp.text().await.unwrap_or_default();
                    match crypto::hdfc::decrypt(&raw, &upi_secret_key) {
                        Ok(decrypted_data2) => {
                            // if (decryptedData2.split("|")[0]) -> a non-empty first
                            // segment means the txn resolved; feed it to the callback.
                            let first_segment = decrypted_data2.split('|').next().unwrap_or("");
                            if !first_segment.is_empty() {
                                tracing::info!(
                                    order_no = %itm_order_no,
                                    "UPI sync: response resolved; invoking upiCallbackResponse"
                                );
                                // Node built a mockReq/mockRes pair and called
                                // module.exports.upiCallbackResponseFunction(mockReq, mockRes).
                                let cb_body = json!({
                                    "meRes": raw,
                                    "pgMerchantId": hdfc_merchant_id_for_qr,
                                });
                                let out = crate::handlers::dynamic_qr::upi_callback_response_core(
                                    state, &cb_body,
                                )
                                .await;
                                tracing::debug!(
                                    order_no = %itm_order_no,
                                    result_kind = ?out.get("status"),
                                    "UPI sync: upiCallbackResponse finished"
                                );
                            } else {
                                // else { /* res.send("Transation is still pending") */ }
                                tracing::debug!(order_no = %itm_order_no, "UPI sync: transaction still pending");
                            }
                        }
                        Err(e) => {
                            tracing::error!(order_no = %itm_order_no, error = %e, "UPI sync: response decrypt failed");
                        }
                    }
                }
                Err(error) => {
                    // Node: .catch((error) => console.log("error", error))
                    tracing::error!(order_no = %itm_order_no, error = %error, "UPI sync: request failed");
                }
            }
        } else {
            // ---------------- CC-Avenue orderStatusTracker ---------------------
            let form: Vec<(&str, String)> = vec![
                ("enc_request", post_string),
                ("access_code", s_salt),
                ("command", "orderStatusTracker".to_string()),
                ("request_type", "JSON".to_string()),
                ("response_type", "JSON".to_string()),
                ("version", "1.1".to_string()),
            ];

            match client
                .post(&s_pg_sync_url)
                .header("Content-Type", "application/x-www-form-urlencoded")
                .form(&form)
                .send()
                .await
            {
                Ok(resp) => {
                    // Body looks like: `status=0&enc_response=<hex>`
                    let cc_avenue_response = resp.text().await.unwrap_or_default();

                    // Node mapped by INDEX: segment 0 -> status, segment 1 -> enc_response.
                    let mut status: Option<String> = None;
                    let mut enc_response: Option<String> = None;
                    for (ind, seg) in cc_avenue_response.split('&').enumerate() {
                        let mut parts = seg.splitn(2, '=');
                        let _key = parts.next();
                        let value = parts.next().unwrap_or("");
                        if ind == 0 {
                            status = Some(value.to_string());
                        } else if ind == 1 {
                            enc_response = Some(value.trim().to_string());
                        }
                    }
                    let enc_response = enc_response.unwrap_or_default();
                    tracing::debug!(
                        order_no = %itm_order_no,
                        status = ?status,
                        enc_len = enc_response.len(),
                        "CCAvenue sync response parsed"
                    );

                    if status.as_deref() == Some("0") {
                        // Success envelope -> decrypt the JSON payload.
                        let decrypted_response =
                            match crypto::ccavenue::decrypt(&enc_response, &s_merchant_key) {
                                Ok(p) => p,
                                Err(e) => {
                                    tracing::error!(order_no = %itm_order_no, error = %e, "CCAvenue sync: decrypt failed");
                                    continue;
                                }
                            };
                        let decrypted_response: Value =
                            match serde_json::from_str(&decrypted_response) {
                                Ok(v) => v,
                                Err(e) => {
                                    tracing::error!(order_no = %itm_order_no, error = %e, "CCAvenue sync: response is not JSON");
                                    continue;
                                }
                            };

                        let order_status = decrypted_response.get("order_status").cloned();
                        let status_ctx =
                            db::get_payment_gateway_order_status::get_payment_gateway_order_status(
                                &state.pool,
                                &json!({
                                    "iLimit": -1,
                                    "iPageNo": 0,
                                    "sPgStatus": js_opt(order_status.as_ref()),
                                    "iPgId": i_pg_id,
                                }),
                            )
                            .await;

                        if let Some(status_row) = first_row(&status_ctx.data) {
                            let i_status_id = status_row.get("iStatusId").and_then(as_i64_loose);
                            let _s_status = status_row.get("sStatus").cloned(); // destructured by Node, unused

                            let response_order_t =
                                db::insert_payment_gateway_order_t::insert_payment_gateway_order_t(
                                    &state.pool,
                                    &json!({
                                        // NOTE: the sync payload uses `order_no` (not `order_id`).
                                        "sOrderNo": decrypted_response.get("order_no"),
                                        "sCallBy": "Payment Sync Service",
                                        "iOrderStatusId": i_status_id,
                                        "sResponseDetails": qs_stringify_value(&decrypted_response),
                                        "sResponseDetailsEncrypted": enc_response,
                                        "sPgRefTxnId": decrypted_response.get("reference_no"),
                                        "sBankRefTxnId": decrypted_response.get("order_bank_ref_no"),
                                        "sResPayMode": decrypted_response.get("order_option_type"),
                                        "nResAmount": decrypted_response.get("order_amt"),
                                    }),
                                )
                                .await;
                            if response_order_t.i_message_code == code::WRITE_OK {
                                tracing::info!(
                                    order_no = %itm_order_no,
                                    i_order_status_id = ?i_status_id,
                                    "CCAvenue sync: orderT inserted"
                                );
                            }
                        }
                    } else {
                        // Failure envelope. Node computed `PaymentSyncStatus` here but
                        // never used it further; we keep the computation + a log line.
                        let payment_sync_status = if enc_response == "Access_code: Invalid Parameter" {
                            "donothing".to_string()
                        } else if enc_response.is_empty() {
                            "Something went wrong!!".to_string()
                        } else {
                            enc_response.clone()
                        };
                        tracing::warn!(
                            order_no = %itm_order_no,
                            sync_status_len = payment_sync_status.len(),
                            "CCAvenue sync: non-zero status envelope"
                        );
                    }
                }
                Err(error) => {
                    // Node: .catch(function (error) { console.log("errfinal", error) })
                    tracing::error!(order_no = %itm_order_no, error = %error, "CCAvenue sync request failed");
                }
            }
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// 8) pgsCancelPaymentFunction  (Node 1690-1849)
// ---------------------------------------------------------------------------

/// POST /api/pgsCancelPayment — the CANCEL button on the PG-Solution page.
///
/// Only a CREATED (status 1) order may be cancelled; on success we write a
/// Cancelled (status 2) OrderT row and hand back the client redirect URL.
pub async fn pgs_cancel_payment(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let s_order_no_in = body.get("sOrderNo").cloned().unwrap_or(Value::Null);
    tracing::info!(order_no = ?s_order_no_in, "pgsCancelPayment start");

    // if (sOrderNo) { ... } else -> "Order No is required"
    if !js_truthy(Some(&s_order_no_in)) {
        tracing::warn!("pgsCancelPayment missing sOrderNo");
        return Json(json!({
            "success": false,
            "url": "",
            "message": "Order No is required",
        }));
    }
    let s_order_no = js_value_to_string(&s_order_no_in); // Node did `"" + sOrderNo`

    let order_ctx = db::get_payment_gateway_order_p::get_payment_gateway_order_p(
        &state.pool,
        &json!({ "iLimit": -1, "iPageNo": 0, "sOrderNo": s_order_no }),
    )
    .await;

    let Some(row) = first_row(&order_ctx.data) else {
        tracing::warn!(order_no = %s_order_no, "pgsCancelPayment order not found");
        return Json(json!({
            "success": false,
            "url": "",
            "message": "Order No does not exist or you don't have permission",
        }));
    };

    let i_pg_id = row.get("iPgId").and_then(as_i64_loose);
    let s_client_order_id = js_field_or_empty(&row, "sClientOrderId");
    let i_client_id = row.get("iClientId").and_then(as_i64_loose);
    let i_order_status_id = row.get("iOrderStatusId").and_then(as_i64_loose);

    let s_extra_parameter = parse_json_field(&row, "sExtraParam");
    let i_isp_id = s_extra_parameter.get("iIspId").cloned();
    let s_isp_code = s_extra_parameter.get("sIspCode").cloned();

    let s_client_config = parse_json_field(&row, "sClientConfigJson");
    let s_client_redirect_response_url =
        js_field_or_empty(&s_client_config, "sClientRedirectResponseUrl");
    let s_client_redirect_fail_url = js_field_or_empty(&s_client_config, "sClientRedirectFailUrl");

    tracing::info!(
        order_no = %s_order_no,
        client_order_id = %s_client_order_id,
        i_client_id = ?i_client_id,
        i_pg_id = ?i_pg_id,
        i_order_status_id = ?i_order_status_id,
        "pgsCancelPayment orderP loaded"
    );

    // Only a CREATED order can be cancelled.
    if i_order_status_id != Some(1) {
        tracing::warn!(
            order_no = %s_order_no,
            i_order_status_id = ?i_order_status_id,
            "pgsCancelPayment non-initiated order"
        );
        return Json(json!({
            "success": false,
            "url": "",
            "message": "Order No does not exist or you don't have permission",
        }));
    }

    let response_order_t = db::insert_payment_gateway_order_t::insert_payment_gateway_order_t(
        &state.pool,
        &json!({
            "sOrderNo": s_order_no,
            "sCallBy": "PG Solution",
            "iOrderStatusId": 2, // Cancelled
            "sResponseDetails": "Payment Cancelled by User",
            "sResponseDetailsEncrypted": "Payment Cancelled by User",
        }),
    )
    .await;

    // Hex-encoded query values for the client redirect.
    let s_encrypted_client_order_id = hex::encode(&s_client_order_id);
    let s_encrypted_order_id = hex::encode(&s_order_no);
    let s_encrypted_isp_id = hex_or_empty(i_isp_id.as_ref());
    let s_encrypted_isp_code = hex_or_empty(s_isp_code.as_ref());

    let cancel_response = if response_order_t.i_message_code == code::WRITE_OK {
        // Redirect to the client's progress page (e.g. Quickpay).
        let redirect_url = format!(
            "{s_client_redirect_response_url}?{s_encrypted_order_id}&{s_encrypted_isp_id}&{s_encrypted_client_order_id}&{s_encrypted_isp_code}"
        );
        json!({ "success": true, "url": redirect_url, "message": "Record Added Successfully" })
    } else {
        // NOTE: Node still reports success:true on this path — preserved verbatim.
        let redirect_url =
            format!("{s_client_redirect_fail_url}?{s_encrypted_client_order_id}&{s_encrypted_isp_id}");
        json!({ "success": true, "url": redirect_url, "message": "Something went wrong" })
    };

    tracing::info!(
        order_no = %s_order_no,
        client_order_id = %s_client_order_id,
        success = ?cancel_response.get("success"),
        message = ?cancel_response.get("message"),
        "pgsCancelPayment cancelled"
    );
    Json(cancel_response)
}

// ===========================================================================
// Helpers — JS-semantics shims, response builders and (de)serialisation glue.
// ===========================================================================

/// The `{ sSalt: "", sEncryptedCheckSum: "", sServerIp: "" }` fallback object that
/// `getCCAvenueParameterDetailsFunction` returns from all of its failure branches.
fn empty_cc_params() -> Value {
    json!({ "sSalt": "", "sEncryptedCheckSum": "", "sServerIp": "" })
}

/// `res.redirect(302, url)` — axum's `Redirect::to` emits 303, so build the 302
/// (Found) response explicitly to stay byte-compatible with the Node behaviour.
fn redirect_302(url: &str) -> Response {
    match HeaderValue::from_str(url) {
        Ok(hv) => {
            let mut resp = Response::new(axum::body::Body::empty());
            *resp.status_mut() = StatusCode::FOUND;
            resp.headers_mut().insert(header::LOCATION, hv);
            resp
        }
        Err(_) => {
            tracing::error!(url_len = url.len(), "redirect url is not a valid header value");
            (StatusCode::BAD_REQUEST, "invalid redirect url").into_response()
        }
    }
}

/// `res.send("some text")` — a plain-text 200.
fn text_200(body: &str) -> Response {
    (StatusCode::OK, body.to_string()).into_response()
}

/// JS `String(value)` semantics for a JSON value (numbers lose the `.0`).
fn js_value_to_string(v: &Value) -> String {
    match v {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        // 100 -> "100", 100.5 -> "100.5" (Rust's f64 Display already matches JS here).
        Value::Number(n) => n
            .as_f64()
            .map(|f| format!("{f}"))
            .unwrap_or_else(|| n.to_string()),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// JS string-concatenation of a possibly-`undefined` value: `undefined` becomes
/// the literal text `"undefined"` (this is what the legacy request builders did).
fn js_opt(v: Option<&Value>) -> String {
    match v {
        None => "undefined".to_string(),
        Some(val) => js_value_to_string(val),
    }
}

/// Like [`js_opt`] but yields `""` for a missing/null value (used where the Node
/// code guarded with `x ? x : ""`).
fn js_opt_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(val) if js_truthy(Some(val)) => js_value_to_string(val),
        _ => String::new(),
    }
}

/// `obj.field` -> string, or `undefined` when absent (JS concatenation semantics).
fn js_field_or_undefined(obj: &Value, field: &str) -> String {
    js_opt(obj.get(field))
}

/// `obj.field ? obj.field : ""`.
fn js_field_or_empty(obj: &Value, field: &str) -> String {
    js_opt_or_empty(obj.get(field))
}

/// `obj.field` as an owned `Value` (None when absent) — used where Node kept the
/// raw value (so `null` stays `null` in the JSON response).
fn js_field(obj: &Value, field: &str) -> Option<Value> {
    obj.get(field).cloned()
}

/// JS truthiness: `undefined`, `null`, `false`, `0`, `""` are falsy.
fn js_truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true, // objects/arrays are always truthy
    }
}

/// JS `a || b` over two optional JSON values, stringified ("" when both falsy).
fn js_or(a: Option<&Value>, b: Option<&Value>) -> String {
    if js_truthy(a) {
        js_opt_or_empty(a)
    } else {
        js_opt_or_empty(b)
    }
}

/// JS `a || "literal"`.
fn js_or_str(a: Option<&Value>, fallback: &str) -> String {
    if js_truthy(a) {
        js_opt_or_empty(a)
    } else {
        fallback.to_string()
    }
}

/// JS `a || b` where `b` is an already-stringified value.
fn js_or_val(a: Option<&Value>, fallback: &str) -> String {
    if js_truthy(a) {
        js_opt_or_empty(a)
    } else {
        fallback.to_string()
    }
}

/// JS `a || b || "literal"`.
fn js_or3(a: Option<&Value>, b: Option<&Value>, fallback: &str) -> String {
    if js_truthy(a) {
        js_opt_or_empty(a)
    } else if js_truthy(b) {
        js_opt_or_empty(b)
    } else {
        fallback.to_string()
    }
}

/// `x ? Buffer.from(`${x}`).toString("hex") : ""` — hex of the value's text form.
fn hex_or_empty(v: Option<&Value>) -> String {
    if js_truthy(v) {
        hex::encode(js_opt_or_empty(v))
    } else {
        String::new()
    }
}

/// Parse a CC-Avenue `key=value&key=value` plaintext (what `node-ccavenue`'s
/// `redirectResponseToJson` produces after decryption) into a JSON object.
/// Values are URL-decoded when they contain valid percent-escapes.
fn parse_kv_string(plain: &str) -> Value {
    let mut map = serde_json::Map::new();
    for pair in plain.split('&') {
        if pair.is_empty() {
            continue;
        }
        let mut it = pair.splitn(2, '=');
        let key = it.next().unwrap_or("").trim();
        if key.is_empty() {
            continue;
        }
        let raw = it.next().unwrap_or("");
        let value = urlencoding::decode(raw)
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| raw.to_string());
        map.insert(key.to_string(), Value::String(value));
    }
    tracing::debug!(fields = map.len(), "parsed CCAvenue key=value response");
    Value::Object(map)
}

/// Port of `qs.stringify(obj)` for the flat objects the gateways return:
/// `k1=v1&k2=v2` with `encodeURIComponent`-style escaping of keys and values.
fn qs_stringify(v: &Value) -> String {
    qs_stringify_value(v)
}

/// Same as [`qs_stringify`], accepting any `Value` (non-objects stringify empty,
/// matching `qs.stringify(nonObject) === ""`).
fn qs_stringify_value(v: &Value) -> String {
    let Some(obj) = v.as_object() else {
        return String::new();
    };
    obj.iter()
        .map(|(k, val)| {
            format!(
                "{}={}",
                urlencoding::encode(k),
                urlencoding::encode(&js_value_to_string(val))
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}
