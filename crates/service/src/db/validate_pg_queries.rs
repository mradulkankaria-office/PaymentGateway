//! Existence-check queries — the Rust port of
//! `DB/ValidateQuery/validatePGQueries.js`.
//!
//! The Node module returned raw SQL strings with the id string-interpolated
//! straight in (an injection risk). Here each check is a small async function
//! that binds the id via `push_bind` and returns whether at least one row
//! matched (`SELECT 1 ... LIMIT`-style existence test).

use sqlx::{PgPool, Postgres, QueryBuilder};

/// Runs an existence query built from `prefix` + bound `id` (+ optional
/// `suffix`) and reports whether any row came back. Central helper so every
/// public check shares one safe execution path.
async fn exists(pool: &PgPool, prefix: &str, id: i64, suffix: &str) -> bool {
    // Seed the builder with the static column/table text, then bind the id as a
    // parameter ($1) so the value is never concatenated into the SQL.
    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(prefix);
    qb.push_bind(id);
    if !suffix.is_empty() {
        qb.push(suffix);
    }

    tracing::debug!(id, "validate_pg_queries executing existence check");
    // `fetch_optional` returns `Some(row)` when a row exists, `None` otherwise.
    match qb.build().fetch_optional(pool).await {
        Ok(row) => row.is_some(),
        Err(e) => {
            tracing::debug!(error = ?e, "validate_pg_queries existence check failed");
            false
        }
    }
}

/// Port of `clientIdExistsQuery` — active client row exists?
/// SQL: `select 1 from payment.mclientdetails where clientid = $1 AND isactive=true`
pub async fn client_id_exists_query(pool: &PgPool, id: i64) -> bool {
    exists(
        pool,
        "SELECT 1 FROM payment.mclientdetails WHERE clientid = ",
        id,
        " AND isactive = true",
    )
    .await
}

/// Port of `pgProviderIdExistsQuery`.
/// SQL: `select 1 from payment.mpgproviderconfig where pgproviderid = $1`
pub async fn pg_provider_id_exists_query(pool: &PgPool, id: i64) -> bool {
    exists(
        pool,
        "SELECT 1 FROM payment.mpgproviderconfig WHERE pgproviderid = ",
        id,
        "",
    )
    .await
}

/// Port of `pgIdExistsQuery`.
/// SQL: `select 1 from payment.ipaymentgateway where pgid = $1`
pub async fn pg_id_exists_query(pool: &PgPool, id: i64) -> bool {
    exists(
        pool,
        "SELECT 1 FROM payment.ipaymentgateway WHERE pgid = ",
        id,
        "",
    )
    .await
}

/// Port of `payModeIdExistsQuery`.
/// SQL: `select 1 from payment.ipaymode where paymodeid = $1`
pub async fn pay_mode_id_exists_query(pool: &PgPool, id: i64) -> bool {
    exists(
        pool,
        "SELECT 1 FROM payment.ipaymode WHERE paymodeid = ",
        id,
        "",
    )
    .await
}

/// Port of `pgStatusExistsQuery`.
/// SQL: `select 1 from payment.istatus where statusid = $1`
pub async fn pg_status_exists_query(pool: &PgPool, id: i64) -> bool {
    exists(
        pool,
        "SELECT 1 FROM payment.istatus WHERE statusid = ",
        id,
        "",
    )
    .await
}
