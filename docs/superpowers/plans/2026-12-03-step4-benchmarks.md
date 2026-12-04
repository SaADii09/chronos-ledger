# Step 4 Reproducible Benchmark Suite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development for implementation. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `cargo run --release --bin bench` measuring Mode A (naive row-locking baseline, SQLite fallback honestly labeled), Mode B (single-transfer WAL engine), Mode C (batched group-commit WAL) across uniform (10,000 accounts, concurrency 16/64/128) and Zipfian-skew (80% → top 5 accounts) workloads, plus a 100,000-transfer cold WAL crash-replay benchmark with SHA-256 verification across 3 independent runs; emit `benchmarks/results.json` (exact schema) and `benchmarks/REPORT.md` comparing measured numbers against clearly-separated published PostgreSQL/TigerBeetle reference bands.

**Architecture:** New `bench` module inside the existing `ledger-rs` crate (`src/bench/*`) + a `[[bin]] bench` target. Benchmarks drive the REAL merged engine/WAL/DB — no reimplementation of ledger logic. Mode A is a naive SQLite transaction baseline using the already-vendored sqlx (no Postgres locally; labeled `sqlite_row_lock_fallback`). Deterministic seeded PRNG (inline, no new dep, integer-only) drives workload generation so runs are reproducible. All numbers come from real measurements; nothing is fabricated or copied from reference tables.

**Tech Stack:** Rust 2021, tokio, sqlx (SQLite), existing ledger-rs modules (engine/wal/storage/config), serde_json for results output.

**Spec:** `SPEC.md`, `STEPS.md` (Step 4), `BENCHMARKS.md`, `PROGRESS.json`

## Global Constraints

- NVIDIA-only agent models; no provider edits.
- No floating-point ledger arithmetic (benchmark *statistics* may use f64; ledger math may not).
- Never fake, extrapolate, or copy baseline numbers; reference bands are cited as reference only.
- Mode A must be labeled honestly: `sqlite_row_lock_fallback` unless a real Postgres is reachable.
- Tests/bench must pass with `DATABASE_URL`/`REDIS_URL` unset.
- Do not modify `domain.rs`/`engine.rs`/`wal.rs`/`storage.rs`/`api.rs`/`config.rs` public behavior (read/use only). If a benchmark genuinely cannot be built without a small additive API, STOP and report instead of editing those modules.
- All scratch data goes to `tempfile::tempdir()`; never create repo `data/`.
- Keep changes inside `services/ledger-rs/src/bench/*`, `services/ledger-rs/src/bin/bench.rs`, `services/ledger-rs/Cargo.toml` (bin target only), `services/ledger-rs/src/lib.rs` (module declaration only), `benchmarks/*`.

## Review Focus

- Any benchmark that reports numbers without actually driving the real code path (simulation instead of measurement).
- Mode A implemented so naively (e.g. no transaction, no locking) that the comparison is dishonest, or mislabeled as Postgres.
- Group-commit mode that batches but never syncs, or single-transfer mode that accidentally batches.
- Latency percentiles computed incorrectly (p50 ≠ median, p99 index math).
- Results schema drift from `BENCHMARKS.md` §4 (field names, types).
- Zipfian generator that isn't actually skewed (verify the top-5 share is ~80% by assertion in a test).
- Replay benchmark that doesn't kill/restart semantics (fresh engine replay of an existing log, not in-memory pass-through), or that skips SHA-256 verification.
- Any wall-clock inflation from debug builds or uncontended single-threaded measurement where concurrency is claimed.

---

### Task 1: Bench Harness Scaffold (timing, stats, schema, env capture)

**Files:**
- Create: `services/ledger-rs/src/bench/mod.rs`, `services/ledger-rs/src/bench/stats.rs`, `services/ledger-rs/src/bench/schema.rs`, `services/ledger-rs/src/bench/prng.rs`
- Modify: `services/ledger-rs/src/lib.rs` add `pub mod bench;`
- Modify: `services/ledger-rs/Cargo.toml` add `[[bin]] name = "bench" path = "src/bin/bench.rs"` (Task 1 creates a stub `src/bin/bench.rs` printing usage)
- Test: unit tests inside the bench modules

**Interfaces:**
- Produces:
  - `StatsSummary { count, tps, p50_ms, p95_ms, p99_ms, errors, retries }` (f64 stats only — never ledger math) and `RunsSummary { runs, mean_tps, median_tps, stdev_tps, best_tps, samples: Vec<StatsSummary> }` for multi-run cells
  - `BenchResult { run_id, environment, baselines_reference, measured }` with serde structs matching `BENCHMARKS.md` §4 exactly; `run_id` is exact RFC3339 UTC with seconds precision (e.g. `2026-12-03T12:00:00Z`)
  - `EnvironmentInfo::capture()` — os/arch from `std::env::consts`, cores/ram best-effort (use `std::thread::available_parallelism`; RAM left `unknown` unless trivially obtainable WITHOUT new deps — never add a dependency for this), cpu_model via `std::process::Command` (e.g. `wmic cpu get name` on Windows) with graceful `"unknown"` fallback, rust version from `rustc --version` captured via build script or left `unknown`, `storage_type` from env var `CHRONOS_BENCH_STORAGE_LABEL` (bench-local read only; NOT added to `Settings`/`.env.example`), default `unknown`; `db_backend` label
  - `prng::BenchRng::from_seed(u64) -> BenchRng` with `next_u64()`, `next_usize(max)` (deterministic SplitMix64; integer-only; no new dependency)
  - `pub type AccountSelector = fn(&mut BenchRng) -> (usize, usize);` (account INDEX pair selector — defined here in the shared scaffold so Task 2 compiles before Task 4 exists; concrete workloads in Task 4 are plain functions of this type, no trait needed)

- [ ] **Step 1: Write failing tests** for percentiles (known distributions: p50 of 1..=100 is median; p99 single-element; empty -> errors), run_id format (UTC RFC3339-ish string), env capture defaults.
- [ ] **Step 2: Verify RED** (`cargo test --manifest-path services/ledger-rs/Cargo.toml bench::stats`).
- [ ] **Step 3: Implement** scaffold + stub bin.
- [ ] **Step 4: Gates**: fmt, clippy `-D warnings`, `cargo test bench::`.

### Task 2: Mode A — Naive Row-Locking Baseline (SQLite fallback, honestly labeled)

**Files:**
- Create: `services/ledger-rs/src/bench/mode_a.rs`
- Test: unit tests inside `mode_a.rs`

**Interfaces:**
- Consumes: Task 1 stats/schema/PRNG, `bench::AccountSelector` (from Task 1 scaffold), `Settings` (SQLite at `<wal_path>.bench_a.db` in tempdir), sqlx SqlitePool.
- Produces: `run_mode_a(accounts: usize, transfers: usize, concurrency: usize, seed: u64, selector: AccountSelector) -> Result<ModeAResult, BenchError>` using a naive per-transfer transaction: SQLite `BEGIN IMMEDIATE` (deferred `BEGIN` is NOT acceptable — the baseline must take the write lock immediately to be an honest row-locking baseline), `SELECT balance`, check funds, `UPDATE debit`, `UPDATE credit`, `INSERT audit row`, `COMMIT` — one round trip per transfer, no batching, no connection pooling tricks beyond a plain `SqlitePool`. The `db_backend` label MUST be the canonical `"sqlite_fallback"` (same string `storage::db_label` returns and `/health` reports) whenever `DATABASE_URL` is unset/unreachable.

- [ ] **Step 1: Write failing tests**: `mode_a_runs_and_reports_tps`, `mode_a_rejects_overdraft_and_counts_errors`, `mode_a_label_is_sqlite_fallback_without_database_url` (asserts the exact canonical label string), `mode_a_uses_immediate_locking` (assert the implementation opens transactions with `BEGIN IMMEDIATE` — greppable via a const/string in the source or a behavioral read-lock observation).
- [ ] **Step 2: Verify RED**.
- [ ] **Step 3: Implement** (SQLite `BEGIN IMMEDIATE` per transfer; label from `Settings`.
- [ ] **Step 4: Gates**.

### Task 3: Modes B & C — Real Engine + WAL (single-transfer vs group-commit)

**Files:**
- Create: `services/ledger-rs/src/bench/mode_bc.rs`
- Test: unit tests inside `mode_bc.rs`

**Interfaces:**
- Consumes: Task 1 stats/schema/PRNG, `bench::AccountSelector`; existing `LedgerEngine::commit_transfer_with_wal` / `WalWriter::open_from_settings` (READ ONLY — never edit wal.rs/engine.rs).
- Produces:
  - `run_mode_b(accounts, transfers, concurrency, seed, selector)` — one `commit_transfer_with_wal` per transfer with default writer settings; MUST also be measured at concurrency 16/64/128 in the matrix (same cells as Mode C) so scaling differences are visible.
  - `run_mode_c(accounts, transfers, concurrency, seed, selector, batch_configs: &[(batch_max: usize, window_us: u64)])` — configs to measure at least `(1, 0), (64, 100), (256, 100), (1024, 1000)` — for each config a separate run (fresh engine/writer/tempdir) so the tradeoff surface (batch size AND window) is honest. Concurrent workers drive commits into the SAME writer to exercise real group coalescing.

- [ ] **Step 1: Write failing tests**: `mode_b_commits_n_transfers`, `mode_c_batches_and_syncs_per_batch` — THE CRITICAL ANTI-CHEAT TEST: with `batch_max=64`, appending 1,000 frames must produce ~16 flushes/syncs, not 1,000 (prove via a test-visible flush counter or observable batch boundaries; if `WalWriter` exposes neither, prove via file mtime/len sampling or report the API gap — do NOT edit wal.rs), `mode_b_and_c_conserve_supply` (net sum invariant after run, errors = 0), `mode_c_orders_frames_monotonically` (on-disk frame sequence strictly ascending), `mode_c_variants_all_conserve_supply` (every batch config).
- [ ] **Step 2: Verify RED**.
- [ ] **Step 3: Implement**.
- [ ] **Step 4: Gates**.

### Task 4: Workload Generators (uniform 10k + Zipfian skew) and Matrix Runner

**Files:**
- Create: `services/ledger-rs/src/bench/workloads.rs`
- Test: unit tests inside `workloads.rs`

**Interfaces:**
- Consumes: Task 1 PRNG (`bench::prng::BenchRng`), Task 1 stats/schema, Task 2 `ModeAResult`, Task 3 `ModeBCResult`.
- Produces: `Workload::{Uniform{accounts:10_000}, Zipfian{accounts:10_000, hot:5}}`; concrete `AccountSelector` functions (`uniform_selector`, `zipfian_selector`); account seeding helper (zero-sum funded accounts through the mode under test); runner `run_matrix(transfers_per_cell: usize = 100_000, runs_per_cell: usize = 3, concurrency: &[16, 64, 128])` — each (mode × workload × concurrency) cell runs **100,000 transfers across 10,000 accounts**, **3 measured runs per cell** (with warm-up handled by the CLI in Task 6), reporting `RunsSummary` (mean/median/stdev/best) — results entries carry `{mode, workload, concurrency, accounts, transfers, tps_mean, tps_median, tps_stdev, p50_ms, p95_ms, p99_ms, errors, db_backend_label, runs}`. NOTE: 10,000 is the account count; the transfer count per cell is the parameter above (BENCHMARKS.md's "10,000 accounts" refers to accounts, not transfers).

- [ ] **Step 1: Write failing tests**: skew assertion over **≥100,000 selections** (top-5 share ~80% ±5pp; a smaller sample cannot establish ±5pp), uniformity check (no account selected > 2× mean over ≥100k selections), determinism (same seed → identical first 100 selections), runner smoke on a SMALL scale (e.g. 200 accounts × 2,000 transfers × concurrency 2, 1 run — NOT the full matrix) as a unit test with a generous timeout.
- [ ] **Step 2: Verify RED**.
- [ ] **Step 3: Implement**.
- [ ] **Step 4: Gates**.

### Task 5: Crash-Replay Recovery Benchmark (100k transfers, 3 runs, SHA-256 verified)

**Files:**
- Create: `services/ledger-rs/src/bench/replay_bench.rs`
- Test: unit tests inside `replay_bench.rs` (scaled-down: 5k variant) + the real 100k path behind an env flag or default-on with a longer timeout

**Interfaces:**
- Consumes: Task 1 stats/schema/PRNG; `WalWriter`, `replay_wal`, `compute_state_hash`, `LedgerEngine` (READ ONLY).
- Produces: `run_replay_benchmark(transfers: 100_000, runs: 3)` — per run: fresh tempdir; commit 100k transfers through `commit_transfer_with_wal` + final flush (measure this **commit phase** wall time separately); compute the live hash; DROP both `WalWriter` and `LedgerEngine` (no in-memory carry-over); create a NEW engine and call `replay_wal(path, &engine)` (measure this **replay phase** wall time); assert the WAL file was actually read (file length matches expected bytes and `valid_frames == transfers`), shadow hash == live hash **byte-exact**, invariants hold, `net_sum_minor() == 0`; 3 independent iterations (fresh tempdir each) with all 3 hashes identical → `results["measured"]["wal_replay"] = { runs, transfers_per_run, commit_ms_per_run, replay_ms_per_run, replay_tps, sha256_match: true, hashes: [...] }`.

- [ ] **Step 1: Write failing tests**: scaled 5k variant proves correctness (hash match + both timing fields present + file-size proof the log was read); 100k full path runs in CI/manual invocation.
- [ ] **Step 2: Verify RED**.
- [ ] **Step 3: Implement**.
- [ ] **Step 4: Gates** (100k run is allowed to take minutes; record real wall-clock).

### Task 6: REPORT.md Generation + Final Wiring and Full Verification

**Files:**
- Create: `services/ledger-rs/src/bench/report.rs`, `services/ledger-rs/src/bin/bench.rs` (full CLI: `--mode all|a|b|c|replay`, `--accounts`, `--transfers`, `--concurrency 16,64,128`, `--out benchmarks/results.json`)
- Create: `benchmarks/REPORT.md` (generated, with reference bands clearly separated as REFERENCE vs MEASURED)
- Modify: `benchmarks/.gitignore` — never; write results.json + REPORT.md as untracked outputs? Decision: results.json and REPORT.md are committed artifacts of the final run.
- Modify: `services/ledger-rs/src/bench/mod.rs` wire modules
- Modify: `Cargo.toml` only if Task 1 stub needs adjusting

- [ ] **Step 1: Write failing tests**: REPORT contains a REFERENCE section that reproduces the `BENCHMARKS.md` §1 table verbatim under the header "REFERENCE (PUBLISHED BASELINES — NOT OUR MEASUREMENTS)" and a separate MEASURED section; schema round-trip (parse results.json back into structs and field-compare).
- [ ] **Step 2: Verify RED**.
- [ ] **Step 3: Implement** REPORT.md generator (reference table verbatim from `BENCHMARKS.md` §1 + measured tables interpolated from this run) + full bin wiring. CLI: `--mode all|a|b|c|replay`, `--accounts` (default 10_000), `--transfers` (default 100_000), `--concurrency 16,64,128`, `--runs` (default 3), `--warmup-transfers` (default 10_000, discarded before measured runs to avoid cold-start effects), `--out benchmarks/results.json`.
- [ ] **Step 4: Run the REAL full suite** and record every number: `cargo run --release --manifest-path services/ledger-rs/Cargo.toml --bin bench -- --mode all` (warm-up → 3 measured runs per cell of the uniform + zipfian matrix + 3× 100k replay) → writes `benchmarks/results.json` + `benchmarks/REPORT.md`. Invariants must hold (`invariant_ok == true` per workload, `sha256_match: true`, expected failures 0). **Decision (final): `benchmarks/results.json` and `benchmarks/REPORT.md` are COMMITTED artifacts** of this step — they are the verified output of Step 4, not ignored build outputs. Record the actual TPS/latency table in the report; do NOT edit numbers.
- [ ] **Step 5: Full gates**: fmt, clippy `-D warnings`, `cargo test` (incl. Step 2 property tests + crash_replay), verify `benchmarks/results.json` validates against schema, and `PROGRESS.json` + `PROGRESS.md` updated by the orchestrator afterwards.

## Approved Parallel Execution Batches

### Batch 1 (sequential gate)
- `coder` — Task 1 (scaffold: stats/schema/env/PRNG + stub bin)

### Batch 2 (parallel, after Task 1)
- `coder` — Task 2 (mode_a.rs)
- `coder` — Task 3 (mode_bc.rs)
- Disjoint files; both depend on Task 1 traits only.

### Batch 3 (after Tasks 2-3)
- `coder` — Task 4 (workloads + matrix runner; depends on mode result types)

### Batch 4 (parallel with Batch 3 only if no dependency; else sequential)
- `coder` — Task 5 (replay_bench.rs; depends only on Task 1 + wal/engine read-only — can run parallel to Task 4)
- Rule: Task 4 (workloads.rs) and Task 5 (replay_bench.rs) are file-disjoint and dependency-disjoint → parallel after Batch 2.

### Batch 5 (sequential)
- `coder` — Task 6 (report + bin wiring + full run)
- Orchestrator re-runs the full gate and records real numbers into progress files; never fabricate.