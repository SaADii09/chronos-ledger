# Build Progress — ChronosLedger (`PROGRESS.md`)

> **Status:** `in_progress` · **Current Step:** `3 (WAL Crash-Replay, Storage & Axum API)`  
> **Machine-Readable Counterpart:** [`PROGRESS.json`](./PROGRESS.json)

## Step Tracker

| Step | Title | Status | Notes / Evidence |
|---:|---|---|---|
| 0 | Environment & Toolchain Verification | `completed` | `rustc 1.99.1`, `cargo 1.99.1`, `Python 3.13.1`, `pip 25.0.1`, `Node v26.14.0`, `npm 11.19.0`, `Git 2.56.1`; Docker optional not installed; Rust host `x86_64-pc-windows-gnu` |
| 1 | Monorepo Scaffold & Env Templates | `completed` | Scaffold, `.env.example`, and PowerShell scripts created; `check_env.ps1` exits 0; Docker optional warning is clean |
| 2 | Rust Double-Entry Core & Invariant Tests | `completed` | `cargo test`: 28 passed / 0 failed; `cargo fmt --check` clean; `cargo clippy -D warnings` clean; no `f32`/`f64`; 10k concurrent invariant test passed |
| 3 | WAL Crash-Replay, Storage & Axum API | `completed` | `cargo test` 97 passed / 0 failed (60 lib + 3 bin bootstrap + 25 config_env + 4 crash_replay + 5 step-2 property); fmt/clippy clean; CRC32 WAL with group commit (de0f739/070a6cb), SQLite/Postgres + Upstash/in-memory fallbacks (dd846a9/64d554d), Axum API (7cbb99b/131cb16), crash-replay suite (17ec1e6/72c269b), Windows WAL truncation fix (5ecb3ec/6546c80), bootstrap with live restart-recovery smoke (a7b76a1); 5k-transfer replay proves exact SHA-256 shadow==live; all tasks reviewed (approve) |
| 4 | Uniform & Zipfian Skew Benchmarks vs Baseline | `pending` | Mode A vs B vs C + 100k WAL replay -> `benchmarks/results.json` |
| 5 | Python FastAPI Anomaly Forensics & Pytest | `pending` | Statistical rules + seeded Isolation Forest + `pytest` |
| 6 | Next.js Interactive Console & Cold-Start Banner | `pending` | Ledger explorer, replay verifier, charts, forensics feed |
| 7 | Full Self-Test Suite & Playwright E2E | `pending` | Headless Playwright E2E + full unit/integration runner |
| 8 | GitHub Actions CI & Acceptance Verification | `pending` | `.github/workflows/ci.yml` + `ACCEPTANCE_CRITERIA.md` check |
| 9 | Free-First Deploy Manifests & Optional AWS IaC | `pending` | Render, HF Spaces, Vercel, Neon/Upstash + `infra/aws-optional/` |

## Test & Benchmark Heartbeat
- **Rust Tests:** `97 passed / 0 failed` (60 lib + 3 bin bootstrap + 25 config_env + 4 crash_replay + 5 step-2 property)
- **WAL Crash-Replay Determinism:** `passed` — 5,000-transfer replay with corrupted trailing frame: recovered seq 5000, zero lost records, shadow SHA-256 == live hash exactly; 100k replay not yet run (Step 4)
- **Python Pytest:** `not_run`
- **Next.js Build & Lint:** `not_run`
- **Playwright E2E:** `not_run`
- **Benchmarks (`benchmarks/results.json`):** `not_run`

## Fallbacks & Blockers Log
- **Model Health (Step 2):** `nvidia/ds-flash-256k` EOL -> `nvidia/glm-flash-256k` -> `nvidia/step-256k` (Global Safety Net primary)
- **Workspace Conflict (Step 3):** Off-script subagent sessions (probing models) wrote wal.rs/storage.rs/api.rs and false "Step 3/4 complete" entries into PROGRESS.json/PROGRESS.md; root cause identified, files quarantined, progress restored to ground truth, orchestrator confirmed exclusive ownership for Tasks 2-4
