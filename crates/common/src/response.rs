//! The standard response envelope — the Rust equivalent of the Node
//! `bmsmessagehandler` `erhandler`. Every API returns `{ messagecode, message, data }`.

// `serde::Serialize` is the trait that lets a type be converted into JSON (or
// other formats). Deriving it below is what makes `ApiResponse` sendable as a body.
use serde::Serialize;

/// Well-known message codes carried over from the legacy services.
// A nested module purely to namespace the constants as `code::SUCCESS`, etc.
pub mod code {
    /// Success, data present.
    // `pub const` is a compile-time constant inlined at each use site.
    pub const SUCCESS: i32 = 100;
    /// Request ok but no rows matched.
    pub const NO_DATA: i32 = 99;
    /// Insert/update succeeded.
    pub const WRITE_OK: i32 = 101;
    /// Unhandled error.
    pub const ERROR: i32 = -9999;
}

// The generic envelope. `<T>` is a type parameter so the same struct can carry
// any serialisable payload (a row, a list, `()` for none).
#[derive(Debug, Serialize)]
pub struct ApiResponse<T> {
    pub messagecode: i32, // machine-readable status code (see `code` module)
    pub message: String, // human-readable message
    // `skip_serializing_if` omits `data` from the JSON entirely when it is `None`,
    // so success responses show `data` but error/no-data ones drop the key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>, // `Option` = present (`Some`) or absent (`None`)
}

// Methods are only available when `T: Serialize`; the bound guarantees the
// payload can actually be turned into JSON. This is a "bounded impl block".
impl<T: Serialize> ApiResponse<T> {
    // Build a success envelope wrapping the given data.
    pub fn success(data: T) -> Self {
        tracing::debug!(messagecode = code::SUCCESS, "building success response");
        Self {
            messagecode: code::SUCCESS,
            message: message_for(code::SUCCESS), // canonical text for the code
            data: Some(data), // payload present
        }
    }

    // Build a "no rows matched" envelope — request was fine, just empty.
    pub fn no_data() -> Self {
        tracing::debug!(messagecode = code::NO_DATA, "building no_data response");
        Self {
            messagecode: code::NO_DATA,
            message: message_for(code::NO_DATA),
            data: None, // no payload
        }
    }

    // Build an error envelope with a custom message.
    // `impl Into<String>` accepts anything convertible to `String` (e.g. `&str`
    // or `String`), so callers need not pre-convert their argument.
    pub fn error(message: impl Into<String>) -> Self {
        // Log only the code; the message text is echoed to the caller and logged at
        // the error site, so no need to duplicate it here.
        tracing::debug!(messagecode = code::ERROR, "building error response");
        Self {
            messagecode: code::ERROR,
            message: message.into(), // perform the conversion to owned `String`
            data: None,
        }
    }
}

// Map a code to its canonical message text.
fn message_for(code: i32) -> String {
    tracing::trace!(code, "resolving canonical message for code");
    // This `match` evaluates to a `&'static str`; the trailing `.to_string()`
    // (applied to the whole match) allocates an owned `String` to return.
    match code {
        code::SUCCESS => "Success",
        code::NO_DATA => "No records found",
        code::WRITE_OK => "Saved successfully",
        _ => "Something went wrong", // `_` is the catch-all/default arm
    }
    .to_string()
}
