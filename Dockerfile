# syntax=docker/dockerfile:1

# --- Stage 1: build ---
FROM rust:1.88-slim-bookworm AS builder
WORKDIR /app

# Cache dependency builds by compiling against a stub main first.
COPY Cargo.toml Cargo.lock* ./
RUN mkdir src \
    && echo "fn main() {}" > src/main.rs \
    && echo "" > src/lib.rs \
    && cargo build --release 2>/dev/null || true

# Now copy real sources and build.
COPY . .
RUN cargo build --release

# --- Stage 2: runtime ---
FROM debian:bookworm-slim AS runtime
WORKDIR /app

# Minimal runtime deps for TLS-capable binaries.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

# Run as a non-root user.
RUN useradd --create-home --uid 10001 appuser
USER appuser

COPY --from=builder /app/target/release/skeleton /usr/local/bin/skeleton

EXPOSE 8080
ENTRYPOINT ["skeleton"]
