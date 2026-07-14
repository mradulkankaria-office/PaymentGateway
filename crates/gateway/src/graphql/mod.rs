// Declare and publicly expose the `query` submodule (graphql/query.rs).
pub mod query;

// `Schema` is the async-graphql schema builder/runtime. `EmptyMutation` and
// `EmptySubscription` are placeholder types used because this gateway is
// read-only — it exposes queries but no mutations or subscriptions.
use async_graphql::{EmptyMutation, EmptySubscription, Schema};

// Re-export QueryRoot so other modules can refer to it as `graphql::QueryRoot`.
pub use query::QueryRoot;

// A type alias giving our fully-parameterized schema a short, stable name.
// The three type parameters are the query, mutation, and subscription roots.
pub type ApiSchema = Schema<QueryRoot, EmptyMutation, EmptySubscription>;

// `crate::` refers to this crate's root; pull in the adapter type.
use crate::adapter::ServiceAdapter;

/// Build the GraphQL schema, injecting the backend adapter as shared context.
// Takes ownership of the adapter and returns the ready-to-serve schema.
pub fn build_schema(adapter: ServiceAdapter) -> ApiSchema {
    // Start building the schema with the three root types.
    let schema = Schema::build(QueryRoot, EmptyMutation, EmptySubscription)
        // `.data(...)` stores a value in the schema's shared context. Resolvers
        // later retrieve it via `ctx.data::<ServiceAdapter>()` (dependency injection).
        .data(adapter)
        // Finalize the builder into an executable schema.
        .finish();
    // Debug trace noting the schema has been built and is ready to serve.
    tracing::debug!("GraphQL schema built");
    schema
}
