# BMSPG — Rust rewrite

A modern-Rust reimplementation of the BMS Payment Gateway platform, mirroring the
original two-service Node architecture:

| Crate | Binary | Port | Role | Replaces |
|-------|--------|------|------|----------|
| `crates/gateway` | `bmspg-gateway` | 13600 | GraphQL gateway (async-graphql + axum) | `BMSPGApiGateway` |
| `crates/service` | `bmspg-service` | 13601 | REST backend, DB access, providers, SSE | `BMSPGService` |
| `crates/common`  | *(lib)* | — | config, logging, crypto, DB pool, response envelope, middleware | `@reliablesofttech/*` |

## Tech stack (modern, async, memory-safe)

- **[tokio](https://tokio.rs)** — async runtime
- **[axum](https://github.com/tokio-rs/axum)** 0.7 + **tower/tower-http** — HTTP, middleware, CORS
- **[async-graphql](https://async-graphql.github.io/)** 7 — GraphQL server + GraphiQL
- **[sqlx](https://github.com/launchbadge/sqlx)** 0.8 — async Postgres with **bound parameters** (no string-built SQL)
- **[tracing](https://github.com/tokio-rs/tracing)** — structured JSON logs with correlation ids
- **metrics + Prometheus exporter** — `/metrics` endpoint
- **RustCrypto** (`aes`, `cbc`, `md-5`) — CC-Avenue-compatible encryption, no OpenSSL dependency
- **thiserror / anyhow** — typed errors that render as the standard response envelope

## Prerequisites

Rust is **not currently installed** on this machine. Install the toolchain first:

```powershell
# Windows: download & run rustup-init from https://rustup.rs
winget install Rustlang.Rustup
# then restart the shell so `cargo` is on PATH
```

## Run locally

```powershell
cd rust
Copy-Item .env.example .env    # then edit DB_* and provider secrets
cargo build
cargo run -p bmspg-service     # backend on :13601
cargo run -p bmspg-gateway     # gateway  on :13600 (separate shell)
```

- GraphQL playground: <http://localhost:13600/graphql>
- Metrics: <http://localhost:13600/metrics> and <http://localhost:13601/metrics>

```powershell
cargo test        # runs the crypto round-trip test
cargo clippy      # lints
cargo fmt         # format
```

## Status

This is a **foundation scaffold**, not a finished port. The full architecture,
shared building blocks, one end-to-end vertical slice (`getPaymentGateway` →
GraphQL → adapter → backend → Postgres), SSE, metrics and CC-Avenue crypto are in
place. The remaining ~25 controller endpoints follow the established pattern —
see [MIGRATION.md](./MIGRATION.md) for the checklist.
