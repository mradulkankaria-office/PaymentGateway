//! `DbContext` — the Rust port of the Node "CONTEXT" object that every DB query
//! and controller builds and returns. It carries a message code, a human message
//! and a dynamic `data` payload.
//!
//! It serialises as `{ messagecode, message, data }` — the same envelope the Node
//! `erhandler` produced and that the GraphQL gateway inspects (`messagecode === 100`).

use serde::Serialize;
use serde_json::Value;

use crate::response::code;

/// Dynamic result envelope shared by the DB layer and handlers.
///
/// `data` is `serde_json::Value` because the legacy queries return arbitrary row
/// shapes; a faithful port keeps that dynamism rather than inventing a struct per
/// query. Handlers can return this directly as the HTTP body.
#[derive(Debug, Clone, Serialize)]
pub struct DbContext {
    /// Numeric status (100 success, 99 no rows, 101 write ok, -9999 error).
    #[serde(rename = "messagecode")]
    pub i_message_code: i32,
    #[serde(rename = "message")]
    pub s_message: String,
    /// Row array / object payload; `Value::Null` when there is none.
    pub data: Value,
}

impl DbContext {
    /// Neutral starting context (`iMessageCode = 0`), mirroring the Node default
    /// before a query runs.
    pub fn new() -> Self {
        Self {
            i_message_code: 0,
            s_message: String::new(),
            data: Value::Null,
        }
    }

    /// Success with rows (`messagecode 100`).
    pub fn success(data: Value) -> Self {
        Self {
            i_message_code: code::SUCCESS,
            s_message: "Success".into(),
            data,
        }
    }

    /// Query ran but matched nothing (`messagecode 99`).
    pub fn no_data() -> Self {
        Self {
            i_message_code: code::NO_DATA,
            s_message: "No records found".into(),
            data: Value::Null,
        }
    }

    /// Insert/update succeeded (`messagecode 101`).
    pub fn write_ok(data: Value) -> Self {
        Self {
            i_message_code: code::WRITE_OK,
            s_message: "Saved successfully".into(),
            data,
        }
    }

    /// Unhandled error (`messagecode -9999`) carrying the message.
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            i_message_code: code::ERROR,
            s_message: message.into(),
            data: Value::Null,
        }
    }
}

impl Default for DbContext {
    fn default() -> Self {
        Self::new()
    }
}

// Lets a handler `return ctx;` — axum serialises it as a 200 JSON body, matching
// the legacy `res.status(200).json(erhandler(...))`.
impl axum::response::IntoResponse for DbContext {
    fn into_response(self) -> axum::response::Response {
        axum::Json(self).into_response()
    }
}
