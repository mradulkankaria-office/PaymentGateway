//! BMSPGApiGateway — GraphQL gateway (port 13600).
//! Public entry point. Resolves GraphQL operations and forwards to the backend
//! REST service over HTTP.

// Declare the two local modules that make up this crate. `mod adapter;` tells
// Rust to pull in `adapter.rs`, and `mod graphql;` pulls in `graphql/mod.rs`.
mod adapter;
mod graphql;

// `use` brings names into scope so we can refer to them without full paths.
// The backend HTTP client type defined in adapter.rs.
use adapter::ServiceAdapter;
// Helper that renders the GraphiQL in-browser playground HTML.
use async_graphql::http::GraphiQLSource;
// axum-specific request/response wrappers that let async-graphql plug into axum.
use async_graphql_axum::{GraphQLRequest, GraphQLResponse};
// `State` is an axum "extractor" — it injects shared application state into handlers.
use axum::extract::State;
// `Html` wraps a string as an HTML response; `IntoResponse` is the trait any
// value must implement to be returned from an axum handler.
use axum::response::{Html, IntoResponse};
// `get` builds a route that responds to HTTP GET.
use axum::routing::get;
// Core axum building blocks: middleware layering, JSON responses, and the Router.
use axum::{middleware, Json, Router};
// Shared config loaded from environment variables (defined in the common crate).
use bmspg_common::config::GatewayConfig;
// Shared Prometheus metrics helpers; aliased locally as `common_metrics`.
use bmspg_common::metrics::{self as common_metrics};
// Middleware that attaches a correlation/trace id to each request for logging.
use bmspg_common::middleware::correlation_id;
// The concrete GraphQL schema type alias defined in graphql/mod.rs.
use graphql::ApiSchema;
// tokio's async TCP listener used to accept incoming connections.
use tokio::net::TcpListener;
// CORS middleware layer from tower-http.
use tower_http::cors::CorsLayer;

// Application state shared across all request handlers. `#[derive(Clone)]` lets
// axum cheaply clone it per-request; the schema internally uses Arc so cloning
// is just a reference-count bump, not a deep copy.
#[derive(Clone)]
struct GatewayState {
    // The built GraphQL schema that executes incoming queries.
    schema: ApiSchema,
}

// `#[tokio::main]` is a macro that sets up the async runtime and turns this
// `async fn main` into a normal entry point that blocks until the future finishes.
#[tokio::main]
// Returning `anyhow::Result<()>` lets us use `?` throughout to bubble up errors;
// on success we return `Ok(())`, on failure the process exits with the error.
async fn main() -> anyhow::Result<()> {
    // Load variables from a local `.env` file if present. `let _ =` deliberately
    // ignores the Result — a missing .env file is fine (e.g. in production).
    let _ = dotenvy::dotenv();
    // Initialize structured logging/tracing, tagging logs with the service name.
    bmspg_common::logging::init("bmspg-gateway");

    // Read configuration (port, backend service URL, ...) from the environment.
    // The `?` returns early with an error if required env vars are missing.
    let config = GatewayConfig::from_env()?;
    // Construct the backend HTTP adapter. `.clone()` copies the URL string because
    // `config` still owns it and we only need our own copy here.
    let adapter = ServiceAdapter::new(config.service_url.clone());
    // Build the GraphQL schema, moving the adapter into it as shared context.
    let schema = graphql::build_schema(adapter);
    // Debug trace: schema construction complete.
    tracing::debug!("gateway schema constructed");
    // Install the Prometheus metrics recorder and get a handle to render metrics.
    let prometheus = common_metrics::install();

    // Wrap the schema in the shared state struct handlers will receive.
    let state = GatewayState { schema };

    // Build the axum router: a table mapping URL paths to handler functions.
    let app = Router::new()
        // GET /health -> simple liveness JSON.
        .route("/health", get(health))
        .route(
            // GET /metrics -> Prometheus scrape endpoint. The handler is an inline
            // async closure; `move` captures `prometheus` by value so it lives as
            // long as the route does.
            "/metrics",
            get(move || async move { prometheus.render() }),
        )
        // /graphql serves the GraphiQL playground on GET and executes queries on POST.
        .route("/graphql", get(graphiql).post(graphql_handler))
        // Make `state` available to every handler via the `State` extractor.
        .with_state(state)
        // Layers wrap the whole router. `from_fn` adapts a plain async fn into
        // middleware. This one records request metrics.
        .layer(middleware::from_fn(common_metrics::track))
        // Attach a correlation id to each request for traceable logs.
        .layer(middleware::from_fn(correlation_id))
        // Permissive CORS so browsers on any origin can call the gateway.
        .layer(CorsLayer::permissive());

    // Debug trace: router and middleware wiring complete.
    tracing::debug!("gateway router wired (routes + middleware layers)");
    // Bind to all network interfaces on the configured port (13600 by default).
    let addr = format!("0.0.0.0:{}", config.port);
    // `.await?` asynchronously binds the socket and returns early on error.
    let listener = TcpListener::bind(&addr).await?;
    // Log startup. `%addr` uses the Display formatting of addr in the structured log.
    tracing::info!(%addr, "PG API Server UP");

    // Start serving requests. `with_graceful_shutdown` lets in-flight requests
    // finish when the shutdown signal future resolves (Ctrl+C).
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    // Reached only after graceful shutdown; report success to the OS.
    Ok(())
}

// Handles POST /graphql. axum extracts arguments by type: `State(state)`
// destructures the shared state, and `req` is parsed from the request body.
async fn graphql_handler(
    State(state): State<GatewayState>,
    req: GraphQLRequest,
) -> GraphQLResponse {
    // `req.into_inner()` unwraps the axum wrapper to the raw async-graphql request,
    // `execute(...).await` runs the query through the schema/resolvers, and
    // `.into()` converts the async-graphql response into the axum GraphQLResponse.
    state.schema.execute(req.into_inner()).await.into()
}

// Handles GET /graphql: returns the GraphiQL playground page. `impl IntoResponse`
// means "some type that can become a response" without naming it explicitly.
async fn graphiql() -> impl IntoResponse {
    // Build the GraphiQL HTML, pointing its query endpoint back at /graphql,
    // and wrap the resulting string so axum serves it with an HTML content type.
    Html(GraphiQLSource::build().endpoint("/graphql").finish())
}

// Handles GET /health: a lightweight JSON liveness probe for load balancers.
async fn health() -> impl IntoResponse {
    // `json!` builds a serde_json::Value literal; `Json(...)` serializes it and
    // sets the application/json content type on the response.
    Json(serde_json::json!({ "status": "up", "service": "bmspg-gateway" }))
}

// Future that completes when the process receives Ctrl+C, triggering shutdown.
async fn shutdown_signal() {
    // Wait for the Ctrl+C signal; ignore any error registering the handler.
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutdown signal received");
}
