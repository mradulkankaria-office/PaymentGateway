//! Port of `DB/Query/insertPgsClientDetailAndProviderLinking.js` — onboard/update
//! PGS clients and their provider links.
//!
//! Flow (faithful to the Node original):
//!   * split the incoming records into INSERTs (no `_PgsClientId`) and UPDATEs
//!   * for INSERTs: read the latest `clientsalt`, then allocate a fresh salt per
//!     record via `next_salt` (AA157 -> AA158 ... AZ999 -> BA001)
//!   * INSERT `mclientdetails` + `mclientpgproviderlink` in one CTE
//!   * read back clientid/clientkey/clientsalt and fold them into the records
//!   * for UPDATEs: update both tables in one CTE
//!   * return the merged records as `sClientDetailResultJson`
//!
//! The Node version interpolated the JSON and the provider id into SQL; both are
//! bound parameters here.

use serde_json::{json, Map, Value};
use sqlx::{PgPool, Row};

use bmspg_common::context::DbContext;

/// The default client config the Node code wrote verbatim on insert/update.
const DEFAULT_CLIENT_CONFIG_JSON: &str = r#"{"sClientRedirectResponseUrl": "https://quickpay.mycabletv.tv/PaymentProgress", "sClientRedirectFailUrl": "https://quickpay.mycabletv.tv/PaymentProgress", "pgsPortalLeftImg": "https://ftp.netmanazer.com/api/getfile/66b615644ac03a238984d1e4.png", "pgsPortalRightImg": "https://ftp.netmanazer.com/api/getfile/66b615e24ac03a238984d1e6.png", "pgsPortalBgImg": "https://ftp.netmanazer.com/api/getfile/66b9acbfdc27cc8372d3f2eb.png", "pgsPortalCenterImg": "https://ftp.netmanazer.com/api/getfile/66b9b142dc27cc8372d3f2ed.png", "sDynamicQrPrefixUrl": "https://bit.mycabletv.tv", "sClientHookUrl": "https://paytvselfcare.tv/PublicApiDualQA/PublicAPI.svc/AutoQRPaymentSave", "iUpiQRTimeOut": 5}"#;

/// Port of the JS `getNextSalt`: 2-letter prefix + 3-digit counter.
/// `AA157 -> AA158`; on overflow `AA999 -> AB001`; `AZ999 -> BA001`; `ZZ999` errors.
fn next_salt(current: &str) -> anyhow::Result<String> {
    if current.len() < 3 {
        anyhow::bail!("invalid salt: {current}");
    }
    let prefix = &current[0..2];
    let number: u32 = current[2..].parse().unwrap_or(0);

    let mut next_number = number + 1;
    let mut next_prefix = prefix.to_string();

    if next_number > 999 {
        next_number = 1;
        let bytes = prefix.as_bytes();
        let (first, second) = (bytes[0], bytes[1]);
        if second < b'Z' {
            // AA -> AB
            next_prefix = format!("{}{}", first as char, (second + 1) as char);
        } else if first < b'Z' {
            // AZ -> BA
            next_prefix = format!("{}A", (first + 1) as char);
        } else {
            anyhow::bail!("Reached maximum salt value: ZZ999");
        }
    }
    Ok(format!("{next_prefix}{:03}", next_number))
}

pub async fn insert_pgs_client_detail_and_provider_linking(pool: &PgPool, data: &Value) -> DbContext {
    let i_pg_provider_id = data
        .get("iPgproviderId")
        .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
    let Some(pg_provider_id) = i_pg_provider_id else {
        return DbContext::error("iPgproviderId is required");
    };

    // `sClientDetailJson` is a JSON object keyed by record id.
    let json: Value = match data.get("sClientDetailJson") {
        Some(Value::String(s)) => match serde_json::from_str(s) {
            Ok(v) => v,
            Err(e) => return DbContext::error(format!("invalid sClientDetailJson: {e}")),
        },
        Some(v) if v.is_object() => v.clone(),
        _ => return DbContext::error("sClientDetailJson is required"),
    };
    let Some(obj) = json.as_object() else {
        return DbContext::error("sClientDetailJson must be an object");
    };
    tracing::debug!(records = obj.len(), pg_provider_id, "insertPgsClientDetailAndProviderLinking entry");

    // Split into inserts (no/zero _PgsClientId) and updates.
    let mut to_insert: Map<String, Value> = Map::new();
    let mut to_update: Map<String, Value> = Map::new();
    for (key, rec) in obj {
        let pgs_client_id = rec
            .get("_PgsClientId")
            .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .unwrap_or(0);
        if pgs_client_id == 0 {
            to_insert.insert(key.clone(), rec.clone());
        } else {
            to_update.insert(key.clone(), rec.clone());
        }
    }

    let mut inserted_data: Map<String, Value> = Map::new();
    let mut updated_data: Map<String, Value> = Map::new();

    // ---- INSERT branch ------------------------------------------------------
    if !to_insert.is_empty() {
        // Latest salt in use, to continue the sequence from.
        let current_salt: String = match sqlx::query(
            "SELECT clientsalt FROM payment.mclientdetails ORDER BY clientid DESC LIMIT 1",
        )
        .fetch_optional(pool)
        .await
        {
            Ok(Some(row)) => row
                .try_get::<Option<String>, _>("clientsalt")
                .ok()
                .flatten()
                .unwrap_or_default(),
            Ok(None) => return DbContext::error("no existing client salt to continue from"),
            Err(e) => return DbContext::error(e.to_string()),
        };

        // Allocate a new salt per record, in key order (as the JS loop did).
        let mut salt = current_salt;
        let keys: Vec<String> = to_insert.keys().cloned().collect();
        for key in &keys {
            salt = match next_salt(&salt) {
                Ok(s) => s,
                Err(e) => return DbContext::error(e.to_string()),
            };
            if let Some(Value::Object(rec)) = to_insert.get_mut(key) {
                rec.insert("_Salt".into(), json!(salt));
            }
        }

        let payload = Value::Object(to_insert.clone()).to_string();
        // $1 = the records JSON, $2 = pgproviderid, $3 = the default client config.
        let insert_sql = r#"
            WITH raw_json AS (SELECT $1::jsonb AS data),
            extracted AS (
                SELECT key::int AS id, value AS record FROM raw_json, jsonb_each(data)
            ),
            inserted_clients AS (
                INSERT INTO payment.mclientdetails (
                    creationdate, clientname, clientsalt, clientkey, isactive,
                    clientcompname, clientconfigjson)
                SELECT
                    now(),
                    replace(record ->> '_MerchantID', ' ', '_'),
                    record ->> '_Salt',
                    replace(record ->> '_MerchantID', ' ', '_') || '1212',
                    true,
                    record ->> '_CompanyName',
                    $3
                FROM extracted
                RETURNING clientid, clientcompname
            ),
            final_insert AS (
                SELECT c.clientid, c.clientcompname,
                       e.record ->> '_MerchantID' AS uniquemerchantid,
                       $2::bigint AS pgproviderid
                FROM inserted_clients c
                JOIN extracted e
                  ON replace(e.record ->> '_CompanyName', ' ', '_') = replace(c.clientcompname, ' ', '_')
            )
            INSERT INTO payment.mclientpgproviderlink (clientid, pgproviderid, uniquemerchantid, seqno)
            SELECT clientid, pgproviderid, uniquemerchantid, 1 FROM final_insert
        "#;

        if let Err(e) = sqlx::query(insert_sql)
            .bind(&payload)
            .bind(pg_provider_id)
            .bind(DEFAULT_CLIENT_CONFIG_JSON)
            .execute(pool)
            .await
        {
            tracing::error!(error = ?e, "insertPgsClientDetail insert failed");
            return DbContext::error(e.to_string());
        }

        // Read back the generated ids/keys/salts for the company names we inserted.
        let comp_names: Vec<String> = to_insert
            .values()
            .filter_map(|r| r.get("_CompanyName").and_then(Value::as_str).map(str::to_string))
            .collect();

        let rows = sqlx::query(
            r#"SELECT clientid, clientcompname, clientkey, clientsalt
               FROM payment.mclientdetails
               WHERE clientcompname = ANY($1)
               ORDER BY clientid DESC
               LIMIT $2"#,
        )
        .bind(&comp_names)
        .bind(to_insert.len() as i64)
        .fetch_all(pool)
        .await;

        match rows {
            Ok(rows) => {
                // company name -> (clientid, clientkey, clientsalt)
                let mut map: std::collections::HashMap<String, (i64, Option<String>, Option<String>)> =
                    std::collections::HashMap::new();
                for row in rows {
                    let comp: Option<String> = row.try_get("clientcompname").unwrap_or(None);
                    let cid: i64 = row.try_get("clientid").unwrap_or_default();
                    let ckey: Option<String> = row.try_get("clientkey").unwrap_or(None);
                    let csalt: Option<String> = row.try_get("clientsalt").unwrap_or(None);
                    if let Some(c) = comp {
                        map.insert(c, (cid, ckey, csalt));
                    }
                }
                // Fold the generated values back into each record.
                for key in &keys {
                    let comp = to_insert
                        .get(key)
                        .and_then(|r| r.get("_CompanyName"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    if let (Some(comp), Some(Value::Object(rec))) = (comp, to_insert.get_mut(key)) {
                        if let Some((cid, ckey, csalt)) = map.get(&comp) {
                            rec.insert("clientid".into(), json!(cid));
                            rec.insert("_PgsClientId".into(), json!(cid));
                            rec.insert("_PgsClientKey".into(), json!(ckey));
                            rec.insert("_PgsClientSalt".into(), json!(csalt));
                        }
                    }
                }
                inserted_data = to_insert.clone();
            }
            Err(e) => return DbContext::error(e.to_string()),
        }
    }

    // ---- UPDATE branch ------------------------------------------------------
    if !to_update.is_empty() {
        let payload = Value::Object(to_update.clone()).to_string();
        let update_sql = r#"
            WITH raw_json AS (SELECT $1::jsonb AS data),
            extracted AS (
                SELECT key::int AS id, value AS record FROM raw_json, jsonb_each(data)
            ),
            updated_clients AS (
                UPDATE payment.mclientdetails
                SET clientname = replace(e.record ->> '_MerchantID', ' ', '_'),
                    clientcompname = e.record ->> '_CompanyName',
                    clientconfigjson = $3
                FROM extracted e
                WHERE mclientdetails.clientid = (e.record ->> '_PgsClientId')::bigint
                RETURNING mclientdetails.clientid
            )
            UPDATE payment.mclientpgproviderlink
            SET uniquemerchantid = e.record ->> '_MerchantID',
                pgproviderid = $2::bigint
            FROM extracted e
            WHERE mclientpgproviderlink.clientid = (e.record ->> '_PgsClientId')::bigint
        "#;

        if let Err(e) = sqlx::query(update_sql)
            .bind(&payload)
            .bind(pg_provider_id)
            .bind(DEFAULT_CLIENT_CONFIG_JSON)
            .execute(pool)
            .await
        {
            tracing::error!(error = ?e, "insertPgsClientDetail update failed");
            return DbContext::error(e.to_string());
        }
        updated_data = to_update.clone();
    }

    // ---- merge + respond ----------------------------------------------------
    let inserts = inserted_data.len();
    let updates = updated_data.len();
    let mut merged = inserted_data;
    merged.extend(updated_data);
    let result_json = Value::Object(merged).to_string();

    tracing::debug!(inserts, updates, "insertPgsClientDetailAndProviderLinking done");
    let mut ctx = DbContext::success(json!([{ "sClientDetailResultJson": result_json }]));
    ctx.s_message = format!("Successfully processed {inserts} inserts and {updates} updates");
    ctx
}
