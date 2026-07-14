//! Port of `DB/Query/makePaymentCCAvenue.js`.
//!
//! NOTE: the legacy function is dead demo code — it hard-codes test merchant
//! credentials and a fixed order, then calls the `ccavenue` npm helper's
//! `makePayment`. It is not wired to any real flow. Ported as a no-op stub that
//! returns an empty success context; reinstate real logic only if this endpoint
//! is actually used. (Real CC-Avenue redirection lives in the controller.)

use serde_json::Value;
use sqlx::PgPool;

use bmspg_common::context::DbContext;

pub async fn make_payment_cc_avenue(_pool: &PgPool, _data: &Value) -> DbContext {
    tracing::debug!("makePaymentCCAvenue called (legacy demo no-op)");
    // TODO: the Node original had no persisted effect; nothing to port.
    DbContext::success(Value::Null)
}
