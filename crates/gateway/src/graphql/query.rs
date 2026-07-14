//! GraphQL query resolvers — the Rust port of
//! `Graphql/Resolvers/Query/BMSPGService/paymentGateway.js`.
//!
//! Resolvers stay thin: validate input, delegate to the backend via the adapter,
//! and return the JSON payload. Business orchestration that the legacy resolver
//! did inline (QR generation, rate lookups) should move into the backend service.

// `Context` gives resolvers access to shared data (like our adapter). `Object`
// is the macro that turns an impl block into GraphQL fields. `Result` is
// async-graphql's own Result type (Ok value or a GraphQL error).
use async_graphql::{Context, Object, Result};
// `json!` builds a JSON value literal; `Value` is the dynamic JSON type.
use serde_json::{json, Value};

use crate::adapter::ServiceAdapter;

// The query root type. It's an empty (zero-field) struct — it carries no state;
// its methods below become the GraphQL query fields.
pub struct QueryRoot;

// `#[Object]` is the async-graphql macro that inspects this impl block and
// exposes each `async fn` as a queryable GraphQL field. Method names in snake_case
// are automatically mapped to camelCase field names in the schema.
#[Object]
impl QueryRoot {
    /// Liveness field so tooling can introspect a working schema.
    // Resolves the `health` query field; simply returns a static string slice.
    async fn health(&self) -> &str {
        "up"
    }

    /// getPaymentGateway(iClientId, iPgId, iLimit, iPageNo)
    // Resolver for the `getPaymentGateway` query. Returns dynamic JSON from the backend.
    async fn get_payment_gateway(
        &self,
        // `ctx` is the per-request context. The `<'_>` is a lifetime placeholder
        // the compiler infers — it just means the borrow lives for this call.
        ctx: &Context<'_>,
        // Each `#[graphql(name = ...)]` overrides the exposed GraphQL argument name.
        // `Option<i32>` means the argument is nullable/optional (may be omitted).
        #[graphql(name = "iClientId")] i_client_id: Option<i32>,
        #[graphql(name = "iPgId")] i_pg_id: Option<i32>,
        // `default = -1` supplies a value when the client omits the argument, so
        // these are plain `i64` rather than Option.
        #[graphql(name = "iLimit", default = -1)] i_limit: i64,
        #[graphql(name = "iPageNo", default = 0)] i_page_no: i64,
    ) -> Result<Value> {
        // Log resolver entry with the (non-sensitive) argument ids.
        tracing::debug!(
            ?i_client_id,
            ?i_pg_id,
            i_limit,
            i_page_no,
            "resolver getPaymentGateway entry"
        );
        // Retrieve the shared ServiceAdapter injected via `.data(...)` at build time.
        // `?` returns a GraphQL error if it isn't found in context.
        let adapter = ctx.data::<ServiceAdapter>()?;
        // Assemble the request body the backend expects, preserving the legacy
        // camelCase field names. `Option`s serialize to JSON null when None.
        let body = json!({
            "iClientId": i_client_id,
            "iPgId": i_pg_id,
            "iLimit": i_limit,
            "iPageNo": i_page_no,
        });
        // Log before delegating to the backend adapter.
        tracing::debug!(path = "getpaymentgateway", "resolver delegating to adapter");
        // Forward the request to the backend REST endpoint and await the result.
        let response = adapter
            .post("getpaymentgateway", &body)
            .await
            // `.map_err` converts the adapter's anyhow error into a GraphQL error
            // so it surfaces cleanly in the GraphQL response `errors` array.
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        // Log that the adapter call returned successfully. Presence only — never
        // the response payload (may contain sensitive data).
        tracing::debug!(path = "getpaymentgateway", "resolver adapter call succeeded");
        // Return the backend's JSON payload as-is (the resolver stays thin).
        Ok(response)
    }

    // --- Forwarding resolvers (thin gateway pass-throughs) ---
    // Each accepts an arbitrary JSON `input` object and forwards it to the
    // matching backend REST endpoint via the adapter, returning the JSON reply.
    // `async_graphql::Json<Value>` is a scalar carrying an opaque JSON value.

    /// getPaymentGatewayPayMode(input) — list pay modes for a client/provider.
    ///
    /// NOTE: the legacy Node resolver did substantial work HERE in the gateway
    /// (rate lookups, UPI QR generation, an updatePaymentGatewayOrderP call). For
    /// now this forwards to the backend `getpaymentgatewaypaymode` endpoint.
    /// TODO: port the in-gateway QR/rate orchestration (qrcode/image/base64 deps
    /// are already available) if that behaviour must live in the gateway.
    async fn get_payment_gateway_pay_mode(
        &self,
        ctx: &Context<'_>,
        input: async_graphql::Json<Value>,
    ) -> Result<Value> {
        forward(ctx, "getpaymentgatewaypaymode", input.0).await
    }

    /// getPaymentGatewayRate(input)
    async fn get_payment_gateway_rate(
        &self,
        ctx: &Context<'_>,
        input: async_graphql::Json<Value>,
    ) -> Result<Value> {
        forward(ctx, "getpaymentgatewayrate", input.0).await
    }

    /// insertPaymentGatewayOrderP(input)
    async fn insert_payment_gateway_order_p(
        &self,
        ctx: &Context<'_>,
        input: async_graphql::Json<Value>,
    ) -> Result<Value> {
        forward(ctx, "insertpaymentgatewayorderp", input.0).await
    }

    /// insertPaymentGatewayOrderT(input)
    async fn insert_payment_gateway_order_t(
        &self,
        ctx: &Context<'_>,
        input: async_graphql::Json<Value>,
    ) -> Result<Value> {
        forward(ctx, "insertpaymentgatewayordert", input.0).await
    }

    /// getPaymentGatewayOrderP(input)
    async fn get_payment_gateway_order_p(
        &self,
        ctx: &Context<'_>,
        input: async_graphql::Json<Value>,
    ) -> Result<Value> {
        forward(ctx, "getPaymentGatewayOrderP", input.0).await
    }

    /// getOnlinePaymentsFromPGS(input)
    async fn get_online_payments_from_pgs(
        &self,
        ctx: &Context<'_>,
        input: async_graphql::Json<Value>,
    ) -> Result<Value> {
        forward(ctx, "getOnlinePaymentsFromPGS", input.0).await
    }

    /// insertPgsClientDetailAndProviderLinking(input)
    async fn insert_pgs_client_detail_and_provider_linking(
        &self,
        ctx: &Context<'_>,
        input: async_graphql::Json<Value>,
    ) -> Result<Value> {
        forward(ctx, "insertPgsClientDetailAndProviderLinking", input.0).await
    }

    /// insertPgsRate(input)
    async fn insert_pgs_rate(
        &self,
        ctx: &Context<'_>,
        input: async_graphql::Json<Value>,
    ) -> Result<Value> {
        forward(ctx, "insertPgsRate", input.0).await
    }
}

/// Shared forwarding helper: POST `body` to the backend `path` via the adapter
/// in the GraphQL context, mapping any error into a GraphQL error.
async fn forward(ctx: &Context<'_>, path: &str, body: Value) -> Result<Value> {
    let adapter = ctx.data::<ServiceAdapter>()?;
    adapter
        .post(path, &body)
        .await
        .map_err(|e| async_graphql::Error::new(e.to_string()))
}
