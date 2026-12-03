# Acceptance Criteria — ChronosLedger

The agent may mark ChronosLedger **DONE** only when **every single item** below is verified by actual command output recorded in `PROGRESS.json` and `PROGRESS.md`.

## A. Core Financial & Systems Correctness (Rust)
- [ ] All account balances and transfer amounts use signed/unsigned integer minor units (`i64` / `i128`); zero floating-point types (`f32`/`f64`) appear in ledger balance math.
- [ ] Double-entry invariant enforced atomically: every transfer moves equal minor units from `debit_account` to `credit_account` (`sum(debits) == sum(credits)` and global supply conservation holds).
- [ ] Overdraft prevention enforced for non-issuance accounts (`balance >= amount` unless account flag `ALLOW_OVERDRAFT` / `ISSUANCE` is explicitly set).
- [ ] Idempotency key deduplication works under concurrency: duplicate `idempotency_key` with same payload returns original receipt (`200/201` idempotent replay); same key with *different* payload returns `409 Conflict`.
- [ ] Unit tests + randomized/property-based concurrency stress tests (`cargo test`) pass 100%.

## B. WAL Crash-Replay & Persistence
- [ ] Append-only binary or checksummed JSONL Write-Ahead Log (`WAL`) persists every committed transfer with CRC32/SHA-256 entry integrity.
- [ ] Automated crash-replay test writes N transfers, simulates abrupt stop/corrupted trailing partial frame, replays WAL on clean startup, and proves **exact identical SHA-256 canonical state hash**.
- [ ] PostgreSQL async/batch sink works against Neon or local Postgres **AND** clean SQLite fallback works automatically if `DATABASE_URL` is absent.

## C. Benchmark Reproducibility & Honesty
- [ ] Reproducible benchmark harness runs Uniform, Zipfian Skew (80/5 hotspot), and 100k WAL Replay benchmarks across Mode A (Naive Row-Lock), Mode B (Single WAL), and Mode C (Batched Group-Commit).
- [ ] `benchmarks/results.json` and `benchmarks/REPORT.md` contain actual measured numbers + full hardware/OS/backend disclosure (zero fabricated or copied baseline numbers).

## D. Python Anomaly Forensics Service (`services/forensics-py`)
- [ ] FastAPI service exposes `/health`, `/analyze/batch`, and `/analyze/stream-sample` scoring transfers using deterministic statistical rules (velocity spikes, structuring/smurfing near thresholds, round-number bursts, circular ping-pong) + `scikit-learn` Isolation Forest with fixed `random_state`.
- [ ] `pytest` suite passes 100% (testing precision/recall on synthetic planted-anomaly datasets, edge cases, and invalid payloads).

## E. Next.js Web Console & E2E Tests (`apps/web`)
- [ ] Next.js TypeScript dashboard displays:
  1. Live Ledger Explorer & Interactive Transfer/Chaos Trigger
  2. WAL Crash-Replay Visualizer & State Hash Verifier
  3. Uniform vs. Zipfian Benchmark Chart (showing measured ChronosLedger vs. Naive Baseline + labeled published reference lines)
  4. Python Anomaly Forensics Feed & Risk Breakdown
  5. Explicit Free-Tier Cold-Start Warm-Up Banner (gracefully pings `/health` when Render/HF Spaces is sleeping instead of throwing raw 502s).
- [ ] **Playwright E2E tests** run headlessly against live running services (or deterministic dev/test mode) and pass 100%, verifying transfer creation, idempotency conflict handling, WAL replay hash check, benchmark chart rendering, and forensics alert display.

## F. CI/CD & Free-First Deployment Readiness
- [ ] `.github/workflows/ci.yml` runs `cargo test`, `pytest`, `npm run build` / lint, Playwright E2E, and benchmark smoke test.
- [ ] Free-first deployment manifests exist and validate:
  - `render.yaml` (Rust `services/ledger-rs` Free Web Service)
  - `services/forensics-py/Dockerfile` + HF Spaces README header (`sdk: docker`)
  - `apps/web/vercel.json` (or clean Vercel Next.js config)
  - `.env.example` documenting Neon, Upstash, Render, HF Spaces, and Vercel vars (zero secrets committed).
- [ ] Optional AWS Free Tier Terraform (`infra/aws-optional/`) passes `terraform validate` (if `terraform` installed) or syntax check, clearly marked as **Optional / Last Resort**.

## G. Progress Tracking Integrity
- [ ] `PROGRESS.json` and `PROGRESS.md` reflect Step 0–9 completion timestamps, exact commands run, test counts, measured benchmark metrics, and any fallbacks applied.
