//! Dynamic criteria builder — the Rust stand-in for
//! `@reliablesofttech/bmscriteriahandler`'s `jCriteriaHandler`.
//!
//! The Node queries call `jCriteriaHandler(jCriteria)` to turn a JSON criteria
//! array into `{ sCriteria, sSortCriteria }` SQL fragments appended to a query.
//!
//! TODO: the real package's grammar (operators, escaping, sort spec) is unknown.
//! To stay SAFE against SQL injection while that is reverse-engineered, this
//! returns EMPTY fragments — callers already apply their explicit, bound filters
//! via `QueryBuilder::push_bind`, so functionality is preserved for the common
//! path. Extend this to emit bound clauses once the grammar is confirmed.

use serde_json::Value;

/// Output fragments appended to a SQL statement.
#[derive(Debug, Default, Clone)]
pub struct Criteria {
    /// Extra `AND ...` predicate text (currently always empty — see module docs).
    pub s_criteria: String,
    /// Extra `ORDER BY ...` text (currently always empty).
    pub s_sort_criteria: String,
}

/// Port of `jCriteriaHandler(jCriteria)`. Returns empty fragments until the real
/// grammar is implemented; logs what was received so gaps are visible.
pub fn j_criteria_handler(j_criteria: Option<&Value>) -> Criteria {
    if let Some(v) = j_criteria {
        if !v.is_null() {
            tracing::debug!(
                criteria_kind = ?kind(v),
                "jCriteriaHandler received criteria (not yet translated — returning empty)"
            );
        }
    }
    Criteria::default()
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Array(_) => "array",
        Value::Object(_) => "object",
        Value::String(_) => "string",
        _ => "other",
    }
}
