# Build Progress — ChronosLedger (`PROGRESS.md`)

> **Status:** `in_progress` · **Current Step:** `7 (Full Self-Evaluation & Playwright E2E)`  
> **Machine-Readable Counterpart:** [`PROGRESS.json`](./PROGRESS.json)

## Step Tracker

| Step | Title | Status | Notes / Evidence |
|---:|---|---|---|
| 0 | Environment & Toolchain Verification | `completed` | `rustc 1.99.1`, `cargo 1.99.1`, `Python 3.13.1`, `pip 25.0.1`, `Node v26.14.0`, `npm 11.19.0`, `Git 2.56.1`; Docker optional not installed; Rust host `x86_64-pc-windows-gnu` |
| 1 | Monorepo Scaffold & Env Templates | `completed` | Scaffold, `.env.example`, and PowerShell scripts created; `check_env.ps1` exits 0; Docker optional warning is clean |
| 2 | Rust Double-Entry Core & Invariant Tests | `completed` | `cargo test`: 28 passed / 0 failed; `cargo fmt --check` clean; `cargo clippy -D warnings` clean; no `f32`/`f64`; 10k concurrent invariant test passed |
| 3 | WAL Crash-Replay, Storage & Axum API | `completed` | `cargo test` 97 passed / 0 failed (60 lib + 3 bin bootstrap + 25 config_env + 4 crash_replay + 5 step-2 property); fmt/clippy clean; CRC32 WAL with group commit (de0f739/070a6cb), SQLite/Postgres + Upstash/in-memory fallbacks (dd846a9/64d554d), Axum API (7cbb99b/131cb16), crash-replay suite (17ec1e6/72c269b), Windows WAL truncation fix (5ecb3ec/6546c80), bootstrap with live restart-recovery smoke (a7b76a1); 5k-transfer replay proves exact SHA-256 shadow==live; all tasks reviewed (approve) |
| 4 | Uniform & Zipfian Skew Benchmarks vs Baseline | `completed` | `cargo test` 153/153; fmt/clippy clean; `benchmarks/results.json` + `REPORT.md` committed (107219c). Measured (2,000 transfers/cell x 3 runs, i7-7820HQ, sqlite_fallback): Mode A naive SQLite row-lock 75-168 TPS; Mode B single-transfer WAL 1.5k-7.2k TPS; Mode C group-commit 18.6k-47.0k TPS at batch (1024,1000); errors 0 in all 36 cells (uniform + Zipfian 80%-top-5 x concurrency 16/64/128); cold replay 100k x 3: 366-391ms (256k-273k TPS), identical SHA-256 across runs |
| 5 | Python FastAPI Anomaly Forensics & Pytest | `completed` | `pytest` 191 passed / 0 failed / 7 skipped (sklearn ML-path skips honest per FALLBACKS.md); all 6 tasks merged+verified: plan dd2ffcc, skeleton 8b090ac (36/36), detectors c9e98d5 (108/108, cross-process determinism), scorer e7b719b (137/137, planted shapes 0.42–0.99 vs 0.25 baseline), endpoints e7a3b28 (171/171, all four rules fire in the sample stream), acceptance edc80be (measured FPs = 0 per 1,000 clean transfers, zero medium/high), runtime 66d37fe (uvicorn entry, Dockerfile `PORT` for HF/Render, README, pinned requirements); live smoke: `/health` → `deterministic_fallback_plus_rules`, `POST /analyze/sample` n=200 → flagged=5 with all four rule names |
| 6 | Next.js Interactive Console & Cold-Start Banner | `completed` | `npm run lint` 0 errors/0 warnings, `npx tsc --noEmit` clean, `npm run build` pass (next 16.5.0); all 6 tasks merged (`10258f4` scaffold, `12ced49` ledger+chaos, `b9a29c4` WAL replay verifier, `e439982` benchmark charts, `73bddac` forensics panel, `6b2adc1` shell/a11y/boundaries) + orchestrator fixes `4970fba`/`6dae568`/`f852638`/`aebee30`; board-approved by antigravity (`msg_4052aa09_2`). Orchestrator end-to-end smoke with both real backends: duplicate key replays the same `transfer_id`, conflicting key → 409, `replay-verify` `match=true` identical SHA-256, forensics sample `flagged=5` all four rules, console SSR 200 with all panel markers; testid contract (`docs/step6-testid-contract.md`) grep-verified against source |
| 7 | Full Self-Test Suite & Playwright E2E | `pending` | Headless Playwright E2E + full unit/integration runner |
| 8 | GitHub Actions CI & Acceptance Verification | `pending` | `.github/workflows/ci.yml` + `ACCEPTANCE_CRITERIA.md` check |
| 9 | Free-First Deploy Manifests & Optional AWS IaC | `pending` | Render, HF Spaces, Vercel, Neon/Upstash + `infra/aws-optional/` |

## Test & Benchmark Heartbeat
- **Rust Tests:** `153 passed / 0 failed` (60 lib + 3 bin bootstrap + 25 config_env + 4 crash_replay + 5 step-2 property + Step 4 bench tests); fmt/clippy clean
- **WAL Crash-Replay Determinism:** `passed` — 5,000-transfer replay with corrupted trailing frame: recovered seq 5000, zero lost records, shadow SHA-256 == live hash exactly; 100k cold replay x3: 366–391ms (256k–273k TPS), identical SHA-256 across runs
- **Python Pytest:** `191 passed / 0 failed / 7 skipped` (sklearn ML-path tests skip honestly — FALLBACKS.md case; `deterministic_fallback_plus_rules` is the active detector)
- **Next.js Build & Lint:** `passed` — `npm run lint` 0 errors / 0 warnings, `npx tsc --noEmit` clean, `npm run build` exit 0 (next 16.5.0, react 19.3.1)
- **Step 6 E2E (orchestrator-run, real backends):** ledger account→transfer→duplicate replay (same `transfer_id`, `idempotent_replay=true`)→conflict 409; `replay-verify` `match=true` identical shadow/live SHA-256 at `wal_seq=1`; forensics `/analyze/sample` n=200 → `flagged=5`, all four rule names; console SSR HTTP 200 with every panel's `data-testid` marker present
- **Playwright E2E:** `not_run`
- **Benchmarks (`benchmarks/results.json`):** `measured` (2,000 transfers/cell; full 100k/cell matrix = Step 8 CI job)

## Fallbacks & Blockers Log
- **Model Health (Step 2):** `nvidia/ds-flash-256k` EOL -> `nvidia/glm-flash-256k` -> `nvidia/step-256k` (Global Safety Net primary)
- **Workspace Conflict (Step 3):** Off-script subagent sessions (probing models) wrote wal.rs/storage.rs/api.rs and false "Step 3/4 complete" entries into PROGRESS.json/PROGRESS.md; root cause identified, files quarantined, progress restored to ground truth, orchestrator confirmed exclusive ownership for Tasks 2-4
- **Model Health (Step 5):** `nvidia/glm-flash-256k` -> `nvidia/vl-super-128k` — Task 5 acceptance dispatch died immediately on account-level HTTP 429; role chain rotated per rule, re-dispatched, rotation committed `e69f630`
