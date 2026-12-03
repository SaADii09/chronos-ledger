# Sequential Build Steps — ChronosLedger (`STEPS.md`)

Execute Steps **0 -> 9** in order.
**Rule:** Before starting each step AND right after finishing each step, update BOTH `PROGRESS.json` and `PROGRESS.md`.

---

## Step 0: Environment & Toolchain Verification (With Auto-Fallbacks)
**Goal:** Inspect the Windows environment and resolve any missing toolchains before writing application code.
- Check commands:
  - `rustc --version` and `cargo --version`
  - `python --version` and `pip --version`
  - `node --version` and `npm --version`
  - `docker --version` (optional; use native fallback per `FALLBACKS.md` if absent)
  - `git --version`
- **Auto-fallbacks if missing:**
  - If `rustc`/`cargo` missing: run `winget install -e --id Rustlang.Rustup` and refresh PATH (`$env:Path += ";$env:USERPROFILE\.cargo\bin"`). Check MSVC linker vs `stable-x86_64-pc-windows-gnu` per `FALLBACKS.md`.
  - Create Python `.venv` inside `services/forensics-py` (can be created in Step 1/5) and record available tool versions in `PROGRESS.json`.
- **Exit Gate:** `rustc`, `cargo`, `python`, `node`, and `npm` all execute cleanly (or exact blocker recorded if admin UAC stopped an install).

---

## Step 1: Monorepo Scaffold & Environment Templates
**Goal:** Create the directory skeleton (`services/ledger-rs`, `services/forensics-py`, `apps/web`, `benchmarks`, `scripts`, `infra/aws-optional`) and `.env.example`.
- Write `scripts/check_env.ps1`, `scripts/dev_up.ps1`, and `scripts/run_all_tests.ps1`.
- Ensure `.env.example` documents `DATABASE_URL` (optional Neon), `REDIS_URL` (optional Upstash), `CHRONOS_DB_MODE=auto`, `CHRONOS_WAL_PATH`, `LEDGER_PORT=8080`, `FORENSICS_PORT=8000`, `NEXT_PUBLIC_LEDGER_URL`, `NEXT_PUBLIC_FORENSICS_URL`.
- **Verify:** `scripts/check_env.ps1` runs cleanly without error.

---

## Step 2: Rust Double-Entry Core (`services/ledger-rs`) + Unit & Property Tests
**Goal:** Implement `domain.rs` (integer `i64`/`i128` accounts, transfers, overdraft guard, idempotency hash check, global conservation invariant) and `engine.rs`.
- Write **at least 10 unit + randomized stress tests** covering:
  - Balanced double-entry invariant across 10,000 randomized concurrent transfers
  - Overdraft rejection on `USER`/`MERCHANT` accounts
  - Allowed negative balance on `ISSUANCE` mint account (`sum == 0` globally)
  - Idempotent replay returning original receipt without double-debiting
  - Idempotency key collision with mismatched payload returning `IDEMPOTENCY_CONFLICT`
  - Self-transfer & zero/negative amount rejection
- **Verify:** `cargo test --manifest-path services/ledger-rs/Cargo.toml` passes 100%.

---

## Step 3: Checksummed WAL Crash-Replay + Storage Layer (`wal.rs`, `storage.rs`, `api.rs`)
**Goal:** Implement append-only CRC32-framed WAL, group-commit batching, canonical SHA-256 state hash, Neon Postgres (`sqlx`) + automatic SQLite fallback, Upstash Redis + in-memory cache fallback, and `axum` HTTP API.
- Write **crash-replay integration tests** that:
  1. Commit 5,000 transfers to WAL.
  2. Append corrupted/truncated trailing bytes simulating mid-write `SIGKILL`.
  3. Replay WAL on clean state -> confirm `0` lost committed entries and **exact SHA-256 state hash match**.
- **Verify:** `cargo test --manifest-path services/ledger-rs/Cargo.toml` passes 100%, and `GET /health` + `POST /v1/ledger/replay-verify` work via HTTP smoke test.

---

## Step 4: Reproducible Benchmark Suite (`benchmarks/`)
**Goal:** Build `cargo run --release --bin bench` (plus wrapper `benchmarks/bench_runner.py` or `.ps1`) comparing:
- **Mode A:** Naive row-locking DB baseline (`postgres_row_lock` if `DATABASE_URL` is set, else honestly labeled `sqlite_row_lock_fallback`)
- **Mode B:** ChronosLedger Rust Single-Transfer WAL
- **Mode C:** ChronosLedger Rust Batched Group-Commit WAL
- Run **all 3 workloads** from `BENCHMARKS.md`:
  1. Uniform 10,000 accounts (`concurrency=16, 64, 128`)
  2. Zipfian hot-account skew (80% of transfers hit top 5 accounts)
  3. 100,000-transfer cold WAL crash-replay speed + SHA-256 hash verification
- Save actual measured JSON to `benchmarks/results.json` and generate `benchmarks/REPORT.md` comparing against published **PostgreSQL vs. TigerBeetle** baselines (clearly separated as reference vs. measured).
- **Verify:** `benchmarks/results.json` validates against schema and `invariant_ok == true` on every workload.

---

## Step 5: Python Anomaly Forensics Service (`services/forensics-py`) + `pytest`
**Goal:** Build FastAPI service (`app/main.py`, `app/detector.py`, `app/schemas.py`) implementing:
- Deterministic rule detectors: velocity bursts, structuring/smurfing just below reporting thresholds, round-amount spikes, and circular A->B->A ping-pong loops.
- ML anomaly scorer: `scikit-learn` `IsolationForest(random_state=42)` (or deterministic `numpy`/`scipy` fallback per `FALLBACKS.md` if wheels fail).
- Write comprehensive `pytest` suite (`services/forensics-py/tests/test_forensics.py`) testing synthetic planted anomalies, normal baseline false-positive bounds, deterministic reproducibility across repeated runs, and schema validation.
- **Verify:** `.venv\Scripts\python -m pytest -v` passes 100%.

---

## Step 6: Next.js Web Console (`apps/web`)
**Goal:** Build polished TypeScript Next.js App Router dashboard (`apps/web`) featuring:
1. **Free-Tier Cold-Start Warm-Up Banner:** Polls `/health` on both backends with retry/backoff and clear `"Warming up free-tier service..."` indicator + offline benchmark-snapshot mode.
2. **Live Ledger & Chaos Trigger:** Create accounts, submit transfers, test duplicate/conflicting idempotency keys live.
3. **WAL Crash-Replay Verifier:** Trigger `/v1/ledger/replay-verify` and inspect live SHA-256 state hash + WAL sequence.
4. **Uniform vs. Zipfian Benchmark Visualization:** Interactive SVG/Recharts chart displaying measured `benchmarks/results.json` curves side-by-side with labeled PostgreSQL/TigerBeetle reference bands.
5. **Anomaly Forensics Panel:** Send live/sample transaction batch to FastAPI `/analyze/sample` or `/analyze/batch` and inspect flagged risk scores & reasons.
- **Verify:** `npm run build` and `npm run lint` inside `apps/web` pass with zero errors.

---

## Step 7: Full Self-Evaluation & Playwright E2E Suite
**Goal:** Write Playwright E2E tests (`apps/web/tests/e2e/chronos.spec.ts`) and run the entire stack end-to-end.
- Install Playwright browsers if needed (`npx playwright install chromium` or Edge fallback per `FALLBACKS.md`).
- Playwright tests MUST verify:
  - Dashboard renders with healthy backend status (or cold-start banner transitions to ready)
  - Creating accounts & executing a transfer updates balances and preserves `net_sum_minor == 0`
  - Duplicate idempotency key replays cleanly; conflicting payload surfaces `409 Conflict`
  - WAL replay verification shows matching SHA-256 hash
  - Benchmark charts display real values from `results.json`
  - Forensics scan displays planted anomaly alerts
- **Verify:** `scripts/run_all_tests.ps1` runs `cargo test` + `pytest` + `npm run build` + `npx playwright test` cleanly with 0 failures.

---

## Step 8: GitHub Actions CI & Verification Report
**Goal:** Create `.github/workflows/ci.yml` executing Rust tests, Python `pytest`, Next.js build, Playwright E2E, and benchmark smoke run on push/PR.
- Verify YAML syntax and confirm all paths match the repo layout.
- Walk through every checkbox in `ACCEPTANCE_CRITERIA.md` and record verification outputs in `PROGRESS.json`.

---

## Step 9: Free-First Deployment Manifests + Optional AWS IaC
**Goal:** Prepare 100% free no-CC deployment configs FIRST, then optional AWS Free Tier Terraform last:
- **9A (Free First):**
  - `render.yaml` for `services/ledger-rs` (Docker Web Service, Free plan)
  - `services/forensics-py/Dockerfile` + Hugging Face Spaces config (`README_HF_SPACES.md` or Space metadata notes for port `7860`)
  - `apps/web/vercel.json` + Cloudflare Pages static/Next instructions in `README.md`
  - Clear Neon + Upstash free setup steps in `README.md`
- **9B (Optional Last Resort):**
  - `infra/aws-optional/main.tf`, `variables.tf`, `README.md` (AWS Free Tier `t2.micro` / ECS / security group templates clearly marked **Optional — Free Tier / Not Required**). Run `terraform validate` if `terraform` is installed, else syntax-check HCL cleanly.
- Final Git commit on clean tree + final `PROGRESS.json` & `PROGRESS.md` update marking `overall_status: "ready_for_review"`.
