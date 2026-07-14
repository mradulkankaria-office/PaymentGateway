//! CC-Avenue provider helpers.
//!
//! Builds the `key=value&...` request string and encrypts it exactly as the
//! legacy `getEncryptedCheckSum` / `getReturnRequestPostString` did, delegating
//! the AES work to `bmspg-common::crypto::ccavenue`.

use bmspg_common::crypto::ccavenue; // shared AES encrypt/decrypt for CC-Avenue

/// Order-status tracker payload for CC-Avenue (`pgId == 9` in the legacy code).
pub fn order_status_request(order_no: &str, working_key: &str) -> String {
    // Build the JSON payload via `format!`. In a raw string `r#"..."#`, `{{`/`}}`
    // are escaped literal braces, while `{order_no}` interpolates the argument —
    // so this yields e.g. {"order_no":"ORD123"}.
    let plain = format!(r#"{{"order_no":"{order_no}"}}"#);
    tracing::debug!(
        order_no,
        plain_len = plain.len(),
        "ccavenue order_status_request string built"
    );
    // Encrypt with the merchant working key; the encrypted String is returned.
    let encrypted = ccavenue::encrypt(&plain, working_key);
    tracing::debug!(
        order_no,
        encrypted_len = encrypted.len(),
        "ccavenue order_status_request encrypted"
    );
    encrypted
}

/// Encrypt an arbitrary `key=value&...` request string (the CC-Avenue checksum).
pub fn encrypt_request(request_params: &str, working_key: &str) -> String {
    tracing::debug!(
        request_len = request_params.len(),
        "ccavenue encrypt_request building encrypted checksum"
    );
    // Thin pass-through to the shared crypto routine.
    let encrypted = ccavenue::encrypt(request_params, working_key);
    tracing::debug!(
        encrypted_len = encrypted.len(),
        "ccavenue encrypt_request encrypted"
    );
    encrypted
}

/// Serialise an ordered parameter list into CC-Avenue's `k=v&` request format.
// Takes a borrowed slice of (key, value) pairs; order is preserved as-is.
pub fn to_request_string(params: &[(&str, String)]) -> String {
    tracing::debug!(param_count = params.len(), "ccavenue building request string");
    let request = params
        .iter() // iterate over the pairs by reference
        .map(|(k, v)| format!("{k}={v}")) // render each as "key=value"
        .collect::<Vec<_>>() // gather into a Vec of Strings (turbofish infers the element type)
        .join("&"); // stitch the segments together with "&" separators
    tracing::trace!(
        param_count = params.len(),
        request_len = request.len(),
        "ccavenue request string built"
    );
    request
}
