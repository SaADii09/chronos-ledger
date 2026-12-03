# Step 3 WAL, Storage & Axum API Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development for implementation. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add checksummed WAL crash-replay, SQLite/Postgres storage fallback, in-memory/Upstash cache fallback, and Axum HTTP API to the completed Rust ledger core without breaking Step 2.

**Architecture:** Preserve existing `domain.rs` and `engine.rs` public APIs. Add `config.rs`, `wal.rs`, `storage.rs`, `api.rs`, and `main.rs`. WAL is the local authority for committed sequence and canonical state. SQLite is the mandatory local durable fallback. DashMap is the mandatory local cache fallback. Engine and WAL commits are serialized by a dedicated async lock so a failed WAL append does not mutate engine state.

**Tech Stack:** Rust 2021, tokio, axum 0.7, sqlx 0.8 with vendored SQLite, redis, dashmap, crc32fast, serde/serde_json, tracing, tempfile.

**Spec:** `SPEC.md`, `STEPS.md`, `FALLBACKS.md`, `PROGRESS.json`

## Global Constraints

- NVIDIA-only agent models; no provider edits.
- No floating-point ledger arithmetic.
- Existing Step 2 tests must remain green.
- Local tests must pass with `DATABASE_URL` and `REDIS_URL` unset.
- Do not modify project `data/` except through tests using temp dirs.
- Docker is optional and absent; use native/SQLite/in-memory fallbacks.
- Do not modify Progress Board docs during implementation; orchestrator owns progress updates.
- Do not add `metadata` to `domain::TransferRequest`. Keep Step 2 API unchanged and define separate WAL/API/storage payload types.

## Review Focus

- WAL truncation loses a committed frame or keeps a corrupted trailing frame.
- Replay produces a different SHA-256 state hash after 5,000 transfers and corrupt trailing bytes.
- SQLite fallback silently claims Postgres when `DATABASE_URL` cannot connect.
- Redis fallback claims Upstash when `REDIS_URL` cannot connect.
- API exposes unsafe write routes, ignores auth/debris, or maps `LedgerError` to the wrong HTTP status.
- Step 2 public domain/engine behavior changes and breaks existing invariants.
- Cargo features pull a crate that fails on `x86_64-pc-windows-gnu`.

---

### Task 1: Config Module and Dependency Wiring

**Files:**
- Create: `services/ledger-rs/src/config.rs`
- Modify: `services/ledger-rs/Cargo.toml`
- Modify: `services/ledger-rs/src/lib.rs` initially add `pub mod config;`
- Test: `services/ledger-rs/tests/config_env.rs`

**Interfaces:**
- Produces:
  - `Settings { db_mode, database_url, redis_url, wal_path, ledger_port, enable_bench, wal_batch_max, wal_batch_window_us }`
  - `DbMode::Auto|Postgres|Sqlite`
  - `ConfigError::{MissingEnv,ParseError,InvalidDbMode,IoError}`
  - `Settings::load() -> Result<Settings, ConfigError>`

- [ ] **Step 1: Write failing config tests**

Create `tests/config_env.rs` testing:
- default `db_mode = Auto`
- default `wal_path = ./chronos.wal`
- default `ledger_port = 8080`
- default `enable_bench = false`
- explicit `CHRONOS_DB_MODE=postgres`
- explicit `CHRONOS_DB_MODE=sqlite`
- `CHRONOS_WAL_PATH` custom path
- `LEDGER_PORT` custom port
- `CHRONOS_ENABLE_BENCH=true`
- `CHRONOS_ENABLE_BENCH=false`
- `CHRONOS_WAL_BATCH_MAX=512`
- `CHRONOS_WAL_BATCH_WINDOW_US=250`
- missing optional `DATABASE_URL` / `REDIS_URL` remains `None`
- invalid `CHRONOS_DB_MODE=oracle` returns `ConfigError::InvalidDbMode`

- [ ] **Step 2: Run test to verify RED**

Run: `cargo test --manifest-path services/ledger-rs/Cargo.toml --test config_env`
Expected: COMPILATION FAIL because `config` module/API does not exist.

- [ ] **Step 3: Add dependencies and implement config**

Use exactly this dependency set:

```toml
[dependencies]
sha2 = "0.10"
crc32fast = "1.3"
tokio = { version = "1", features = ["rt-multi-thread","macros","sync","fs","time"] }
axum = "0.7"
tower-http = { version = "0.5", features = ["cors"] }
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
sqlx = { version = "0.8", features = ["runtime-tokio-rustls","postgres","sqlite","uuid","json","migrate","vendored"] }
redis = { version = "0.25", features = ["tokio-comp","connection-manager"] }
dashmap = "6.1"
dotenvy = "0.15"
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter","fmt"] }

[dev-dependencies]
tempfile = "3.10"
```

Do not add `byteorder`; use `to_le_bytes()` / `from_le_bytes()`. Do not add `bincode`; use serde JSON or explicit little-endian field encoding in `wal.rs`. Implement `Settings::load()` from direct environment keys:

```text
CHRONOS_DB_MODE
DATABASE_URL
REDIS_URL
CHRONOS_WAL_PATH
LEDGER_PORT
CHRONOS_ENABLE_BENCH
CHRONOS_WAL_BATCH_MAX
CHRONOS_WAL_BATCH_WINDOW_US
```

Defaults:

```text
db_mode = Auto
wal_path = ./chronos.wal
ledger_port = 8080
enable_bench = false
wal_batch_max = 256
wal_batch_window_us = 100
```

- [ ] **Step 4: Run Task 1 checks**

Run:
```bash
cargo fmt --manifest-path services/ledger-rs/Cargo.toml --check
cargo clippy --manifest-path services/ledger-rs/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path services/ledger-rs/Cargo.toml --test config_env
```
Expected: clean and config tests pass.

### Task 2: CRC32 WAL, Group Commit, Canonical State Hash, Replay Hook

**Files:**
- Create: `services/ledger-rs/src/wal.rs`
- Modify: `services/ledger-rs/src/lib.rs` add `pub mod wal;`
- Modify: `services/ledger-rs/src/engine.rs` only for the exact replay/commit hook
- Test: `services/ledger-rs/src/wal.rs` unit tests

**Interfaces:**
- Consumes: `Settings`, `domain::Currency`, existing engine state.
- Produces:
  - `WalFrame { seq: u64, crc32: u32, payload_len: u32, payload: Vec<u8> }`
  - `WalFramePayload { idempotency_key, debit_account_id, credit_account_id, amount_minor, currency, metadata: Option<serde_json::Value> }`
  - `WalWriter` with `append_transfer(...)` and batch controls
  - `replay_wal(path, engine) -> Result<ReplaySummary, WalError>`
  - `ReplaySummary { recovered_seq, truncate_to_offset: Option<u64>, valid_frames }`
  - `compute_state_hash(accounts) -> [u8; 32]`
  - Engine additions:
    - `apply_for_replay(seq, key, debit_account_id, credit_account_id, amount_minor, currency) -> Result<TransferReceipt, LedgerError>`
    - `commit_transfer_with_wal(key, debit_account_id, credit_account_id, amount_minor, currency, metadata, writer) -> Result<TransferReceipt, LedgerError>`

- [ ] **Step 1: Write failing WAL tests**

Test names:
- `wal_round_trips_valid_frames`
- `wal_rejects_crc_mismatch_and_truncates`
- `wal_handles_clean_eof`
- `wal_handles_partial_frame_at_eof`
- `wal_sequence_is_monotonic`
- `wal_frame_payload_round_trips_metadata`
- `state_hash_matches_across_sorted_accounts`
- `state_hash_changes_with_balance_or_version`

- [ ] **Step 2: Run WAL tests to verify RED**

Run: `cargo test --manifest-path services/ledger-rs/Cargo.toml wal::`
Expected: COMPILATION FAIL because `wal` module/API does not exist.

- [ ] **Step 3: Implement WAL**

Requirements:
- Frame: little-endian `seq:u64`, `crc32:u32`, `payload_len:u32`, `payload:&[u8]`.
- CRC covers seq bytes + payload_len bytes + payload.
- Payload is deterministic and uses `WalFramePayload`, not `domain::TransferRequest`.
- Writer buffers group-commit batches and syncs once per batch. Use `wal_batch_max` and `wal_batch_window_us` from `Settings`.
- `replay_wal` stops at the first invalid or partial trailing frame. It returns `truncate_to_offset` for the caller and does not silently keep a bad frame.
- `compute_state_hash` sorts accounts by ID and hashes `account_id`, `currency`, `balance_minor`, `version`.
- Never use float arithmetic.

- [ ] **Step 4: Add exact engine replay and WAL-commit hook**

Add only the minimum new methods to `engine.rs`, preserving existing public behavior.

Exact replay behavior:
- `apply_for_replay(seq, ...)` must not run normal idempotency replay checks.
- It must force `seq == next_sequence`, apply both legs atomically, record idempotency state for later lookup, and increment versions.
- It must reject gaps or reordered WAL sequences.

Exact commit behavior:
- `commit_transfer_with_wal(...)` serializes through a dedicated async lock.
- Under that lock:
  1. validate request and idempotency key
  2. return original receipt for same key/payload replay
  3. return `IdempotencyConflict` for same key/different payload
  4. compute planned sequence and mutated account clones
  5. append WAL frame before committing in-memory state
  6. if WAL append fails, do not mutate engine state
  7. if WAL append succeeds, commit account/idempotency changes and return receipt

- [ ] **Step 5: Run WAL checks**

Run:
```bash
cargo test --manifest-path services/ledger-rs/Cargo.toml wal::
cargo fmt --manifest-path services/ledger-rs/Cargo.toml --check
cargo clippy --manifest-path services/ledger-rs/Cargo.toml --all-targets -- -D warnings
```
Expected: all pass.

### Task 3: Storage and Cache Fallbacks

**Files:**
- Create: `services/ledger-rs/src/storage.rs`
- Modify: `services/ledger-rs/src/lib.rs` add `pub mod storage;`
- Test: `services/ledger-rs/src/storage.rs` unit tests

**Interfaces:**
- Consumes: `Settings`, `domain::Account`, `domain::Currency`, `domain::TransferReceipt`.
- Produces:
  - `StorageError`
  - `DbBackend` with `init`, `upsert_account`, `get_account`, `list_accounts`, `load_all_accounts`, `record_transfer`, `recent_transfers`
  - `CacheBackend` with `get`, `set`, `exists`
  - `PostgresBackend`, `SqliteBackend`, `UpstashCache`, `InMemoryCache`
  - `create_backends(&Settings) -> Result<(Box<dyn DbBackend>, Box<dyn CacheBackend>), StorageError>`
  - `db_label(&str)` and `cache_label(&str)` for `/health`
  - `TransferRecord<'a>` payload for DB persistence

- [ ] **Step 1: Write failing storage tests**

Test names:
- `sqlite_fallback_initializes_without_database_url`
- `sqlite_fallback_upserts_and_lists_accounts`
- `load_all_accounts_returns_hydrated_accounts`
- `in_memory_cache_falls_back_without_redis_url`
- `sqlite_backend_reports_fallback_label`
- `cache_backend_set_get_exists_round_trips`
- `postgres_invalid_url_falls_back_to_sqlite`
- `record_transfer_persists_metadata`

- [ ] **Step 2: Run storage tests to verify RED**

Run: `cargo test --manifest-path services/ledger-rs/Cargo.toml storage::`
Expected: COMPILATION FAIL because `storage` module/API does not exist.

- [ ] **Step 3: Implement storage and cache**

Requirements:
- SQLite local path defaults to `<wal_path>.db`. Use `tempfile::tempdir()` in tests.
- Postgres only selected when `DATABASE_URL` exists, `db_mode != Sqlite`, and connection succeeds. On failure, log a warning and fall back to SQLite.
- Redis only selected when `REDIS_URL` exists and connection succeeds. On failure, fall back to DashMap.
- `postgres_invalid_url_falls_back_to_sqlite` must set `DATABASE_URL=postgres://invalid` and `CHRONOS_DB_MODE=auto`, then assert actual backend is SQLite.
- `record_transfer` must accept metadata separately from `domain::TransferRequest`.
- Never log credentials or full secret-bearing URLs.

- [ ] **Step 4: Run storage checks**

Run:
```bash
cargo test --manifest-path services/ledger-rs/Cargo.toml storage::
cargo fmt --manifest-path services/ledger-rs/Cargo.toml --check
cargo clippy --manifest-path services/ledger-rs/Cargo.toml --all-targets -- -D warnings
```
Expected: all pass with no cloud credentials.

### Task 4: Axum API

**Files:**
- Create: `services/ledger-rs/src/api.rs`
- Modify: `services/ledger-rs/src/lib.rs` add `pub mod api;`
- Test: `services/ledger-rs/src/api.rs` route/unit tests

**Interfaces:**
- Consumes: config, engine, WAL, storage, cache.
- Produces: `ApiState`, `router(state) -> Router`, endpoint handlers and serialized response types.

- [ ] **Step 1: Write failing API tests**

Test names:
- `health_reports_sqlite_and_in_memory_fallbacks`
- `create_account_rejects_duplicate`
- `list_accounts_reports_invariant_ok_and_net_sum`
- `transfer_applies_and_returns_receipt`
- `duplicate_transfer_returns_idempotent_replay`
- `conflicting_transfer_returns_conflict`
- `state_hash_returns_hash_and_wal_seq`
- `replay_verify_reports_matching_hash`
- `bench_route_is_disabled_without_env_flag`
- `bench_route_is_enabled_with_env_flag`

- [ ] **Step 2: Run API tests to verify RED**

Run: `cargo test --manifest-path services/ledger-rs/Cargo.toml api::`
Expected: COMPILATION FAIL because `api` module/API does not exist.

- [ ] **Step 3: Implement routes and exact contracts**

Routes:
- `GET /health`
- `POST /v1/accounts`
- `GET /v1/accounts`
- `POST /v1/transfers`
- `GET /v1/transfers?limit=50`
- `GET /v1/ledger/state-hash`
- `POST /v1/ledger/replay-verify`
- `POST /v1/bench/run` only enabled by `CHRONOS_ENABLE_BENCH=true`

Error mapping:
- `InvalidAmount`, `SelfTransfer`, `CurrencyMismatch`, `UnknownAccount` -> 400
- `InsufficientFunds` -> 409
- `IdempotencyConflict` -> 409

CORS for local dev:
- allow any origin
- allow any method
- allow any header
- credentials not allowed

Exact JSON shapes:

```json
// GET /health
{
  "status": "ok",
  "db_backend": "postgres | sqlite_fallback",
  "cache_backend": "upstash | in_memory",
  "wal_seq": 0,
  "state_hash": "64-hex-sha256"
}
```

```json
// POST /v1/accounts
{
  "account_id": "alice",
  "version": 0
}
```

```json
// GET /v1/accounts
{
  "accounts": [
    {
      "account_id": "alice",
      "currency": "USD",
      "kind": "USER",
      "balance_minor": 10000,
      "version": 0
    }
  ],
  "invariant_ok": true,
  "net_sum_minor": 0
}
```

```json
// POST /v1/transfers
{
  "transfer_id": "engine-transfer-id",
  "sequence": 1,
  "idempotent_replay": false
}
```

```json
// GET /v1/ledger/state-hash
{
  "state_hash_sha256": "64-hex-sha256",
  "wal_seq": 1
}
```

```json
// POST /v1/ledger/replay-verify
{
  "shadow_hash_sha256": "64-hex-sha256",
  "live_hash_sha256": "64-hex-sha256",
  "match": true,
  "wal_seq": 1
}
```

`TransferReceipt.transfer_id` is the engine’s existing deterministic string. Do not replace it with a random UUID. API request may carry optional `metadata`; WAL and DB persist it, but engine hash/idempotency remains based on the canonical financial payload only.

- [ ] **Step 4: Run API checks**

Run:
```bash
cargo test --manifest-path services/ledger-rs/Cargo.toml api::
cargo fmt --manifest-path services/ledger-rs/Cargo.toml --check
cargo clippy --manifest-path services/ledger-rs/Cargo.toml --all-targets -- -D warnings
```
Expected: all pass.

### Task 5: Crash-Replay Integration Suite

**Files:**
- Create: `services/ledger-rs/tests/crash_replay.rs`
- Test: `services/ledger-rs/tests/crash_replay.rs`

**Interfaces:**
- Consumes: WAL writer/reader, engine replay hook, config defaults.
- Produces: required crash-replay integration tests.

- [ ] **Step 1: Write failing crash-replay tests**

Required test names:
- `crash_replay_5000_transfers_corrupt_trailing_bytes`
- `crash_replay_clean_eof_no_corruption`
- `crash_replay_partial_frame_at_eof`
- `group_commit_batch_preserves_order_and_atomicity`

- [ ] **Step 2: Run crash-replay tests to verify RED**

Run: `cargo test --manifest-path services/ledger-rs/Cargo.toml --test crash_replay`
Expected: COMPILATION FAIL because `wal` integration API/tests do not exist.

- [ ] **Step 3: Implement tests**

For the 5,000-transfer test:
1. Create a temp WAL path.
2. Set up zero-sum funded accounts.
3. Commit exactly 5,000 transfers through the WAL writer and replay apply path.
4. Record current sequence and live SHA-256 state hash.
5. Append a corrupted/truncated trailing frame.
6. Replay into a fresh engine.
7. Assert recovered sequence equals committed sequence.
8. Assert zero lost committed records.
9. Assert shadow SHA-256 hash equals live hash exactly.
10. Assert `net_sum_minor() == 0` and `invariant_ok()`.

For clean EOF, replay all frames without corruption. For partial EOF, ensure trailing partial frame is discarded. For group-commit, assert order and atomic commit under concurrent appends.

- [ ] **Step 4: Run crash-replay checks**

Run:
```bash
cargo test --manifest-path services/ledger-rs/Cargo.toml --test crash_replay
cargo fmt --manifest-path services/ledger-rs/Cargo.toml --check
cargo clippy --manifest-path services/ledger-rs/Cargo.toml --all-targets -- -D warnings
```
Expected: all pass.

### Task 6: Server Bootstrap and Full Verification

**Files:**
- Create: `services/ledger-rs/src/main.rs`
- Modify: `services/ledger-rs/src/lib.rs` export modules
- Modify: `services/ledger-rs/Cargo.toml` if bin target is needed

**Interfaces:**
- Consumes: Tasks 1–5 APIs.
- Produces: `main` binary that loads config, initializes backends, hydrates engine, replays WAL, starts group-commit writer, serves API.

- [ ] **Step 1: Implement bootstrap**

`main.rs` must:
- initialize tracing
- load settings
- create DB/cache backends
- initialize storage
- call `db.load_all_accounts()` and hydrate engine
- replay WAL using `replay_wal` and apply returned truncation
- create WAL writer at recovered sequence
- build API state/router
- bind configured port
- serve

- [ ] **Step 2: Smoke API locally**

Run:
```bash
cargo run --manifest-path services/ledger-rs/Cargo.toml
```

Then verify the full flow:
```bash
curl http://127.0.0.1:8080/health
curl -X POST http://127.0.0.1:8080/v1/accounts -H 'content-type: application/json' -d '{"account_id":"alice","currency":"USD","kind":"USER","balance_minor":10000}'
curl -X POST http://127.0.0.1:8080/v1/accounts -H 'content-type: application/json' -d '{"account_id":"bob","currency":"USD","kind":"USER","balance_minor":0}'
curl -X POST http://127.0.0.1:8080/v1/transfers -H 'content-type: application/json' -d '{"idempotency_key":"smoke-key-001","debit_account_id":"alice","credit_account_id":"bob","amount_minor":500,"currency":"USD"}'
curl http://127.0.0.1:8080/v1/accounts
curl http://127.0.0.1:8080/v1/ledger/state-hash
curl -X POST http://127.0.0.1:8080/v1/ledger/replay-verify
```

Expected: `/health` returns JSON, transfer returns receipt, replay verification returns `match=true`.

- [ ] **Step 3: Run full verification**

Run:
```bash
cargo fmt --manifest-path services/ledger-rs/Cargo.toml --check
cargo clippy --manifest-path services/ledger-rs/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path services/ledger-rs/Cargo.toml
cargo test --manifest-path services/ledger-rs/Cargo.toml --test crash_replay
```
Expected: no warnings, all tests pass, including existing Step 2 tests.

## Approved Parallel Execution Batches

### Batch 1: Foundation

- `coder` — Task 1 only
  - Scopes: `config.rs`, `Cargo.toml`, `lib.rs`, `tests/config_env.rs`
  - Gate: Task 1 commands pass.

### Batch 2: Parallel Core Modules

- `coder` — Task 2 WAL
  - Scopes: `wal.rs`, `lib.rs`, WAL engine hook in `engine.rs`
- `coder` — Task 3 Storage
  - Scopes: `storage.rs`, `lib.rs`
- No shared mutable files. `lib.rs` additions are additive module declarations only; final integration exports happen in Task 6.

### Batch 3: API and Integration Tests

- `coder` — Task 4 API
  - Scopes: `api.rs`, `lib.rs`
- `coder` — Task 5 Crash-Replay
  - Scopes: `tests/crash_replay.rs`
- Different files, may run in parallel after Batch 2.

### Batch 4: Bootstrap and Full Verification

- `coder` — Task 6 final integration
  - Scopes: `main.rs`, final `lib.rs` exports, `Cargo.toml` bin target if needed
- Orchestrator re-runs full verification before marking Step 3 complete.