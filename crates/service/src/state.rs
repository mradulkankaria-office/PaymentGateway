//! Shared application state, cloned cheaply into every handler.

use sqlx::PgPool; // async Postgres connection pool type from sqlx

use crate::sse::SseManager; // `crate::` refers to this crate's own root

// `#[derive(Clone)]` auto-generates a `.clone()` implementation. axum hands
// each handler its own clone of the state, so the fields must be cheap to
// clone: `PgPool` is internally an `Arc` (shared handle) and `SseManager`
// wraps its data in `Arc<Mutex<..>>`, so cloning just bumps reference counts
// rather than copying the pool or the map.
#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool, // shared DB pool, used by handlers to run queries
    pub sse: SseManager, // shared SSE broadcaster, used to push live updates
}

// `impl` block: associated functions/methods for the AppState type.
impl AppState {
    // Constructor. `Self` is shorthand for the enclosing type (`AppState`).
    pub fn new(pool: PgPool) -> Self {
        tracing::debug!("constructing AppState with fresh SSE manager");
        Self {
            pool, // field-init shorthand: `pool: pool`
            sse: SseManager::default(), // start with an empty broadcaster
        }
    }
}
