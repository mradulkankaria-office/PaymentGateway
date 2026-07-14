//! Port of `DB/Query/getPGProviderConfig.js` — fetch a provider's config JSON,
//! optionally filtered by an HDFC merchant id embedded in the JSON.

use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{FromRow, PgPool, Postgres, QueryBuilder};

use bmspg_common::context::DbContext;

#[derive(Debug, Serialize, FromRow)]
pub struct ProviderConfigRow {
    #[sqlx(rename = "sPgConfigJson")]
    #[serde(rename = "sPgConfigJson")]
    pub s_pg_config_json: Option<String>,
}

pub async fn get_pg_provider_config(pool: &PgPool, data: &Value) -> DbContext {
    let i_pg_provider_id = data.get("iPgProviderId").and_then(Value::as_i64);
    let s_hdfc_merchant = data.get("sHDFCMerchantIDForQR").and_then(Value::as_str);
    tracing::debug!(?i_pg_provider_id, has_hdfc_merchant = s_hdfc_merchant.is_some(), "getPGProviderConfig entry");

    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
        r#"SELECT pgconfigjson::text AS "sPgConfigJson" FROM payment.mpgproviderconfig WHERE 0 = 0"#,
    );
    if let Some(v) = i_pg_provider_id {
        qb.push(" AND mpgproviderconfig.pgproviderid = ").push_bind(v);
    }
    if let Some(v) = s_hdfc_merchant {
        // Bind the merchant id into a jsonb containment check (no interpolation).
        let probe = json!({ "HDFCMerchantIDForQR": v });
        qb.push(" AND pgconfigjson::jsonb @> ").push_bind(probe);
    }

    match qb.build_query_as::<ProviderConfigRow>().fetch_all(pool).await {
        Ok(rows) if rows.is_empty() => DbContext::no_data(),
        Ok(rows) => DbContext::success(serde_json::to_value(&rows).unwrap_or(Value::Null)),
        Err(e) => DbContext::error(e.to_string()),
    }
}
