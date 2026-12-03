# Build Progress — ChronosLedger (`PROGRESS.md`)

> **Status:** `ready_for_agent` · **Current Step:** `0 (Environment & Toolchain Verification)`  
> **Machine-Readable Counterpart:** [`PROGRESS.json`](./PROGRESS.json)

## Step Tracker

| Step | Title | Status | Notes / Evidence |
|---:|---|---|---|
| 0 | Environment & Toolchain Verification | `pending` | Check `rustc`, `cargo`, `python`, `node`, `npm`, `playwright`, `docker` |
| 1 | Monorepo Scaffold & Env Templates | `pending` | Folder layout, `.env.example`, dev & test PowerShell scripts |
| 2 | Rust Double-Entry Core & Invariant Tests | `pending` | Integer minor units, overdraft & idempotency tests |
| 3 | WAL Crash-Replay, Storage & Axum API | `pending` | CRC32 WAL, SHA-256 state hash, Postgres/SQLite + HTTP API |
| 4 | Uniform & Zipfian Skew Benchmarks vs Baseline | `pending` | Mode A vs B vs C + 100k WAL replay -> `benchmarks/results.json` |
| 5 | Python FastAPI Anomaly Forensics & Pytest | `pending` | Statistical rules + seeded Isolation Forest + `pytest` |
| 6 | Next.js Interactive Console & Cold-Start Banner | `pending` | Ledger explorer, replay verifier, charts, forensics feed |
| 7 | Full Self-Test Suite & Playwright E2E | `pending` | Headless Playwright E2E + full unit/integration runner |
| 8 | GitHub Actions CI & Acceptance Verification | `pending` | `.github/workflows/ci.yml` + `ACCEPTANCE_CRITERIA.md` check |
| 9 | Free-First Deploy Manifests & Optional AWS IaC | `pending` | Render, HF Spaces, Vercel, Neon/Upstash + `infra/aws-optional/` |

## Test & Benchmark Heartbeat
- **Rust Tests:** `not_run`
- **WAL Crash-Replay Determinism:** `not_run`
- **Python Pytest:** `not_run`
- **Next.js Build & Lint:** `not_run`
- **Playwright E2E:** `not_run`
- **Benchmarks (`benchmarks/results.json`):** `not_run`

## Fallbacks & Blockers Log
- *(None yet — initialized cleanly on 2026-12-03.)*
