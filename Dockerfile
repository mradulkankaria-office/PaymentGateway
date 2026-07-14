# Multi-stage build for either binary. Pick the target with:
#   docker build --build-arg BIN=bmspg-gateway -t bmspg-gateway .
#   docker build --build-arg BIN=bmspg-service -t bmspg-service .
ARG BIN=bmspg-service

# ---- Stage 1: builder — compiles the release binary, then is discarded ----
FROM rust:1-slim AS builder
WORKDIR /app
# pkg-config is needed by some crates' build scripts; clean the apt cache in the
# same layer to keep the image small.
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config && rm -rf /var/lib/apt/lists/*
COPY . .                                              # copy the whole workspace into the build context
ARG BIN                                               # re-declare ARG so it's visible in this stage
RUN cargo build --release --bin ${BIN}                # optimized build of just the chosen binary
RUN cp target/release/${BIN} /app/app                 # normalize the output name so the runtime stage is BIN-agnostic

# ---- Stage 2: runtime — tiny image containing only the compiled binary ----
# Starting from a fresh, minimal base (not the heavy Rust image) keeps the final
# image small and reduces attack surface. Only ca-certificates is needed so
# outbound HTTPS (TLS to providers / the backend) can validate certificates.
FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=builder /app/app /usr/local/bin/app       # copy ONLY the binary out of the builder stage
# Ports: gateway 13600, service 13601 (EXPOSE is documentation; publishing is done at `docker run`/compose)
EXPOSE 13600 13601
ENTRYPOINT ["/usr/local/bin/app"]                     # run the binary as the container's main process
