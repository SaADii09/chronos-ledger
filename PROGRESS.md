# Build Progress — ChronosLedger (`PROGRESS.md`)

> **Status:** `in_progress` · **Current Step:** `3 (WAL Crash-Replay, Storage & Axum API)`  
> **Machine-Readable Counterpart:** [`PROGRESS.json`](./PROGRESS.json)

## Step Tracker

| Step | Title | Status | Notes / Evidence |
|---:|---|---|---|
| 0 | Environment & Toolchain Verification | `completed` | `rustc 1.99.1`, `cargo 1.99.1`, `Python 3.13.1`, `pip 25.0.1`, `Node v26.14.0`, `npm 11.19.0`, `Git 2.56.1`; Docker optional not installed; Rust host `x86_64-pc-windows-gnu` |
| 1 | Monorepo Scaffold & Env Templates | `completed` | Scaffold, `.env.example`, and PowerShell scripts created; `check_env.ps1` exits 0; Docker optional warning is clean |
| 2 | Rust Double-Entry Core & Invariant Tests | `completed` | `cargo test`: 28 passed / 0 failed; `cargo fmt --check` clean; `cargo clippy -D warnings` clean; no `f32`/`f64`; 10k concurrent invariant test passed |
| 3 | WAL Crash-Replay, Storage & Axum API | `in_progress` | Started `2026-12-03T14:35:00+05:00`; Task 1 committed and verified (3ef34fd, 3a79bf2, 7b34072; 53 tests green: 23 lib + 25 config_env + 5 property); Tasks 2-4 (WAL, storage, API, crash-replay) in flight in worktrees, not yet merged |
| 4 | Uniform & Zipfian Skew Benchmarks vs Baseline | `pending` | Mode A vs B vs C + 100k WAL replay -> `benchmarks/results.json` |
| 5 | Python FastAPI Anomaly Forensics & Pytest | `pending` | Statistical rules + seeded Isolation Forest + `pytest` |
| 6 | Next.js Interactive Console & Cold-Start Banner | `pending` | Ledger explorer, replay verifier, charts, forensics feed |
| 7 | Full Self-Test Suite & Playwright E2E | `pending` | Headless Playwright E2E + full unit/integration runner |
| 8 | GitHub Actions CI & Acceptance Verification | `pending` | `.github/workflows/ci.yml` + `ACCEPTANCE_CRITERIA.md` check |
| 9 | Free-First Deploy Manifests & Optional AWS IaC | `pending` | Render, HF Spaces, Vercel, Neon/Upstash + `infra/aws-optional/` |

## Test & Benchmark Heartbeat
- **Rust Tests:** `53 passed / 0 failed` (23 lib + 25 config_env + 5 property; Step 3 Task 1 scope only)
- **WAL Crash-Replay Determinism:** `not_run`
- **Python Pytest:** `not_run`
- **Next.js Build & Lint:** `not_run`
- **Playwright E2E:** `not_run`
- **Benchmarks (`benchmarks/results.json`):** `not_run`

## Fallbacks & Blockers Log
- **Model Health (Step 2):** `nvidia/ds-flash-256k` EOL -> `nvidia/glm-flash-256k` -> `nvidia/step-256k` (Global Safety Net primary)
- **Workspace Conflict (Step 3):** Off-script subagent sessions (probing models) wrote wal.rs/storage.rs/api.rs and false "Step 3/4 complete" entries into PROGRESS.json/PROGRESS.md; root cause identified, files quarantined, progress restored to ground truth, orchestrator confirmed exclusive ownership for Tasks 2-4
