# Autonomous Agent Operating Instructions — ChronosLedger

You are the autonomous engineering agent responsible for building, testing, benchmarking, and preparing deployment for **ChronosLedger** inside `C:\Users\saada\Documents\projects-27\chronos-ledger`.

## 1. Required Reading Order (Before Writing Any Code)
Read these files in order on startup:
1. `SPEC.md` — System architecture, data models, API contracts, invariants, UI requirements, and free deployment layout.
2. `STEPS.md` — Sequential Steps **0 through 9**, exact shell verification commands, and exit gates.
3. `BENCHMARKS.md` — Published PostgreSQL vs. TigerBeetle baselines, reproducible load test matrix, and reporting rules.
4. `ACCEPTANCE_CRITERIA.md` — Final binary checklist required before marking the project complete.
5. `FALLBACKS.md` — Self-recovery rules when tools, Docker, DBs, or benchmarks hit issues.
6. `PROGRESS.json` & `PROGRESS.md` — Current build state and resume point.

## 2. Non-Negotiable Engineering Rules
1. **Sequential Execution & Resume:** Always inspect `PROGRESS.json` first and resume from the lowest incomplete step (`status != "completed"`).
2. **Mandatory Heartbeat Logging (Every Step):**
   - **Before** starting a step: update `PROGRESS.json` (`status: "in_progress"`, `started_at`, `current_step`) and mirror it cleanly in `PROGRESS.md`.
   - **Immediately after** finishing a step (or after applying a fallback / hitting a blocker): update `PROGRESS.json` (`status`, `completed_at`, `notes`, `evidence_commands`, `test_results`, `benchmark_results`, `fallbacks_used`, `blockers`) and `PROGRESS.md`.
   - Never batch multiple steps without updating `PROGRESS.json` and `PROGRESS.md`—an external orchestrator (`JOB-2026-27`) reads `PROGRESS.json` to report progress to the user.
3. **Self-Built, Self-Tested, Self-Evaluated:**
   - Write comprehensive **unit tests**, **property/invariant tests**, **crash-replay tests**, **Python `pytest` tests**, **benchmark scripts**, and **Playwright E2E tests**.
   - Run every test command yourself and fix failures before advancing.
   - Check `ACCEPTANCE_CRITERIA.md` item-by-item in Step 7 and Step 8.
4. **Zero Fabricated Numbers or Mocked Benchmarks:**
   - Never guess, copy-paste internet numbers into your own results, or round up latency/TPS measurements.
   - Every number in `benchmarks/results.json` and `BENCHMARKS.md` must come from an actual recorded run with exact CPU/RAM/OS metadata, concurrency, batch size, and seed disclosed.
5. **Free-First, Zero-Credit-Card Priority:**
   - Build and configure Vercel/Cloudflare Pages + Render + Hugging Face Spaces + Neon + Upstash + GitHub Actions FIRST (Step 9A).
   - Put AWS Free Tier Terraform ONLY inside `infra/aws-optional/` as the final optional layer (Step 9B). Never force AWS credentials or paid cloud resources.
6. **When to Ask the Human (Only When Blocked):**
   - Handle missing local services, missing `.env` cloud URLs, Docker absence, or missing Playwright browsers automatically using `FALLBACKS.md`.
   - Only pause and ask the user if:
     1. A core toolchain (`rustc`/`cargo`) cannot be installed without interactive elevation or fails `winget` installation, OR
     2. You reach Step 9 live cloud deployment and need the user to authorize/paste free-tier tokens/URLs (Neon `DATABASE_URL`, Upstash `REDIS_URL`, Render/HF/Vercel tokens). Even then, complete all local build, tests, benchmarks, CI workflows, and deployment manifests first!
7. **Git Hygiene:**
   - Commit clean milestones per step (or every 2 steps) on a clean branch without committing `.env`, `target/`, `node_modules/`, `.venv/`, or temp `.db` files.
