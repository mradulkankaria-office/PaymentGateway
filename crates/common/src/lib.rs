//! Shared building blocks for the BMS Payment Gateway services.
//!
//! This crate is the Rust counterpart to the org's private `@reliablesofttech/*`
//! npm packages (db access, message handler, encrypter, logger). Each module is
//! deliberately small and dependency-light so both the gateway and the backend
//! service can share one implementation.

// `pub mod` declares a module AND re-exports it publicly. In Rust each file in
// `src/` is a module; listing them here is what actually wires the files into
// the crate (a file that is never declared is never compiled). Downstream crates
// reach these as e.g. `bmspg_common::config`.
pub mod config; // typed configuration loaded from env vars
pub mod context; // dynamic `DbContext` result envelope (Node CONTEXT object)
pub mod criteria; // jCriteriaHandler stand-in (dynamic SQL fragments)
pub mod crypto; // CC-Avenue / HDFC / Encrypter crypto helpers
pub mod db; // Postgres connection pool
pub mod error; // unified `AppError` / `AppResult` type
pub mod logging; // structured JSON tracing setup
pub mod metrics; // Prometheus recorder + request-tracking middleware
pub mod middleware; // correlation-id middleware
pub mod pricing; // fnCalculatePayableAmount port
pub mod response; // the `{messagecode, message, data}` envelope
pub mod validate; // validateFn port (field validation helpers)

// `pub use` re-exports selected items to the crate root so callers can write
// `bmspg_common::AppError` instead of the longer `bmspg_common::error::AppError`.
// The `{A, B}` syntax pulls several names from one path in a single statement.
pub use context::DbContext;
pub use error::{AppError, AppResult};
pub use response::ApiResponse;
