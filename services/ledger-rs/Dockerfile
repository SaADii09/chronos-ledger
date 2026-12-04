# ChronosLedger Rust ledger service — multi-stage Docker image.
# Builder stage: compile release binary.
FROM rust:1.99-slim AS builder

# Build dependencies (compilers, etc.) required for Rust on slim debian.
RUN apt-get update && \
    apt-get install -y --no-install-recommends \
        build-essential \
        pkg-config \
        libssl-dev \
        && rm -rf /var/lib/apt/lists/*

WORKDIR /src

# Copy manifest files first for layer caching.
COPY services/ledger-rs/Cargo.lock ./
COPY services/ledger-rs/Cargo.toml ./

# Pre-download dependencies (cached if Cargo.toml unchanged).
RUN cargo fetch

# Copy the source code.
COPY services/ledger-rs/src ./src

# Build a release binary named `ledger-rs`.
RUN cargo build --release --bin ledger-rs \
    && mv target/release/ledger-rs /usr/local/bin/ledger-rs

# Runtime stage: minimal debian slim image.
FROM debian:bookworm-slim

# Runtime env vars honored at container start.
ENV LEDGER_PORT=8080 \
    CHRONOS_DB_MODE=auto \
    CHRONOS_WAL_PATH=/data/chronos.wal

# Honor Render's $PORT (and Hugging Face's PORT) at container start: the binary
# reads LEDGER_PORT (services/ledger-rs/src/config.rs), so translate the
# platform-injected PORT into LEDGER_PORT here. Verified in source: config.rs
# parses LEDGER_PORT only — claiming the binary honors PORT directly would
# break the deploy's health checks.
EXPOSE 8080

# The binary reads CHRONOS_DB_MODE, CHRONOS_WAL_PATH, DATABASE_URL from env.
# - CHRONOS_DB_MODE=auto: PostgreSQL if DATABASE_URL is set and reachable,
#   otherwise falls back to SQLite next to the WAL file.
# - CHRONOS_WAL_PATH: path to the write-ahead log; a volume mounted here
#   persists the WAL across restarts (free Render disks are ephemeral).
# - DATABASE_URL: optional Neon Postgres URL; left empty or unset → sqlite_fallback.
CMD ["sh", "-c", "LEDGER_PORT=${PORT:-${LEDGER_PORT:-8080}} exec ledger-rs"]