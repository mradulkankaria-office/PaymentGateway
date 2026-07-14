//! Validation helpers — the Rust port of `Middleware/validateFn.js`.
//!
//! These mirror the legacy message codes exactly so downstream behaviour and
//! client-facing errors stay identical.

use serde_json::Value;

/// Result of a single field validation, matching the Node `{ isInValid, iMessageCode, name }`.
#[derive(Debug, Clone)]
pub struct ValidationResult {
    pub is_invalid: bool,
    pub i_message_code: i32,
    pub name: Option<String>,
}

impl ValidationResult {
    fn new(code: i32, name: Option<String>) -> Self {
        Self {
            is_invalid: code != 0,
            i_message_code: code,
            name,
        }
    }
}

/// Port of `setDefaultValue(value, dataType, defaultvalue)`.
///
/// Applies the legacy per-type defaulting/trimming/quote-escaping rules and
/// returns the normalised JSON value.
pub fn set_default_value(value: Option<&Value>, data_type: &str, default: Option<Value>) -> Value {
    match data_type {
        "string" => match value.and_then(Value::as_str) {
            Some(s) if !s.is_empty() => Value::String(s.trim().replace('\'', "''")),
            _ => default.unwrap_or_else(|| Value::String(String::new())),
        },
        "boolean" => match value {
            Some(v) if !v.is_null() => v.clone(),
            _ => default.unwrap_or(Value::Bool(false)),
        },
        "int" => match value {
            Some(v) if !v.is_null() => v.clone(),
            _ => default.unwrap_or(Value::from(0)),
        },
        "numeric" => match value {
            Some(v) if !v.is_null() => v.clone(),
            _ => default.unwrap_or(Value::from(0.0)),
        },
        "json" => match value {
            Some(v) if !v.is_null() => v.clone(),
            _ => default.unwrap_or_else(|| Value::String(String::new())),
        },
        "date" => match value {
            Some(v) if !v.is_null() => v.clone(),
            // Node defaulted to today's date formatted `DD-MMM-yyyy`.
            _ => default.unwrap_or_else(|| Value::String(today_ddmmmyyyy())),
        },
        _ => value.cloned().unwrap_or(Value::Null),
    }
}

/// Port of `validateCodeLength(value, controlName, min=2, max=20)` → code 108.
pub fn validate_code_length(value: &str, control: &str, min: usize, max: usize) -> ValidationResult {
    let min = if min == 0 { 2 } else { min };
    let max = if max == 0 { 20 } else { max };
    let code = if value.len() < min || value.len() > max {
        108
    } else {
        0
    };
    ValidationResult::new(code, Some(control.to_string()))
}

/// Port of `validateNameLength(value, min=3, max=250)` → code 128.
pub fn validate_name_length(value: &str, control: &str, min: usize, max: usize) -> ValidationResult {
    let min = if min == 0 { 3 } else { min };
    let max = if max == 0 { 250 } else { max };
    let code = if value.len() < min || value.len() > max {
        128
    } else {
        0
    };
    ValidationResult::new(code, Some(control.to_string()))
}

/// Port of `validateOffsetValue(offset)` → code 110 when negative.
pub fn validate_offset_value(offset: i64) -> ValidationResult {
    ValidationResult::new(if offset < 0 { 110 } else { 0 }, None)
}

/// Port of `validateRequiredID(value, controlName)` → code 111 when missing/zero.
pub fn validate_required_id(value: Option<&Value>, control: &str) -> ValidationResult {
    let missing = match value.and_then(Value::as_i64) {
        Some(n) => n == 0,
        None => true,
    };
    ValidationResult::new(if missing { 111 } else { 0 }, Some(control.to_string()))
}

/// Port of `validateRequiredData(value, controlName)` → code 129 when absent.
pub fn validate_required_data(value: Option<&Value>, control: &str) -> ValidationResult {
    let missing = matches!(value, None | Some(Value::Null));
    ValidationResult::new(if missing { 129 } else { 0 }, Some(control.to_string()))
}

fn today_ddmmmyyyy() -> String {
    chrono::Local::now().format("%d-%b-%Y").to_string()
}
