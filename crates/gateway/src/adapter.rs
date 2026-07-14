//! HTTP adapter to the backend service — the Rust port of
//! `Adapter/BMSPGService/*`. A single reqwest client is reused for keep-alive.

// reqwest is the async HTTP client used to call the backend REST service.
use reqwest::Client;
// `Serialize` is the serde trait that lets a type be turned into JSON.
use serde::Serialize;
// `Value` is serde_json's dynamic, schema-less JSON value (any JSON shape).
use serde_json::Value;

// The adapter holds a reusable client plus the backend base URL. `#[derive(Clone)]`
// makes it cheap to clone — reqwest's Client is internally reference-counted, so
// clones share the same connection pool (enabling HTTP keep-alive reuse).
#[derive(Clone)]
pub struct ServiceAdapter {
    // The shared HTTP client (connection pool, TLS config, etc.).
    client: Client,
    // Base URL of the backend service, e.g. http://localhost:<port>.
    base_url: String,
}

// `impl` block: methods associated with the ServiceAdapter type.
impl ServiceAdapter {
    // Constructor. `Self` is shorthand for `ServiceAdapter`. Takes ownership of
    // the base_url String.
    pub fn new(base_url: String) -> Self {
        Self {
            // Create a fresh client with default settings.
            client: Client::new(),
            // Field init shorthand: `base_url` field is set from the same-named param.
            base_url,
        }
    }

    /// POST `body` to `/api/{path}` on the backend and return the JSON envelope.
    // `async fn` returns a future; `<B: Serialize>` is a generic type parameter,
    // so any serializable value can be passed as the request body by reference.
    // `&self` borrows the adapter immutably (no exclusive ownership needed).
    pub async fn post<B: Serialize>(&self, path: &str, body: &B) -> anyhow::Result<Value> {
        // Build the full URL. `trim_end_matches('/')` avoids a double slash if the
        // configured base_url already ends with one.
        let url = format!("{}/api/{}", self.base_url.trim_end_matches('/'), path);
        // Log the outgoing request (URL + target path) BEFORE `url` is consumed by
        // the request builder. Never log the body — it may contain sensitive data.
        tracing::debug!(%url, path, "adapter POST");
        // Fluent builder chain. Each `?` propagates an error early if a step fails:
        let resp = self
            .client
            .post(&url)          // start a POST request to the URL
            .json(body)          // serialize `body` to JSON and set the content type
            .send()              // dispatch the request (returns a future)
            .await?              // await the response; `?` bubbles up network errors
            .error_for_status()? // turn a 4xx/5xx HTTP status into an Err
            .json::<Value>()     // parse the response body as dynamic JSON
            .await?;             // await parsing; `?` bubbles up deserialize errors
        // Log that a successful response was parsed. Log presence/type only —
        // never the response body (may contain tokens/PII).
        tracing::debug!(path, "adapter POST response received (JSON parsed)");
        // Return the parsed JSON wrapped in Ok.
        Ok(resp)
    }
}
