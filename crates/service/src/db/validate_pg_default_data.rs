//! Port target: `DB/ValidateQuery/validatePGDefaultData.js` (286 lines).
//!
//! ⚠️ PARTIAL. The Node version applies per-endpoint defaulting and validation
//! (using `validateFn` + the private `erhandler`) and returns a CONTEXT whose
//! `defaultData` the queries then read. The individual query ports here read
//! their inputs from the raw body directly, so this is currently a pass-through.
//!
//! TODO: port the full per-`callingMode` validation/defaulting rules using
//! `bmspg_common::validate` so behaviour (and error codes) match exactly.

use serde_json::Value;

use bmspg_common::context::DbContext;

/// Pass-through stub: echoes the incoming data as the "default data" with a
/// success code so callers can proceed. Does NOT yet enforce the legacy
/// validation rules.
pub fn validate_pg_default_data(data: &Value, calling_mode: &str) -> DbContext {
    tracing::debug!(calling_mode, "validate_pg_default_data (pass-through stub)");
    DbContext::success(data.clone())
}
