# ChronosLedger — Technical Specification (`SPEC.md`)

## 1. System Overview
ChronosLedger is a three-service monorepo demonstrating deterministic financial ledger engineering, crash-safe Write-Ahead Log (WAL) replay, measurable concurrency under Zipfian contention, and automated anomaly forensics—all runnable locally offline AND deployable on **100% free, zero-credit-card infrastructure**.

```text
apps/web (Next.js TS — Vercel / Cloudflare Pages)
   ├──> services/ledger-rs (Rust axum — Render Free Docker)
   │       ├── In-memory deterministic actor + Group-Commit WAL (local/volume)
   │       ├── DB Sink: Neon PostgreSQL (sqlx) OR automatic SQLite fallback
   │       └── Idempotency Cache: Upstash Redis OR in-memory DashMap fallback
   └──> services/forensics-py (Python FastAPI — HF Spaces Docker / Render)
           └── Deterministic rule engine + seeded IsolationForest anomaly scorer
```

---

## 2. Repository Structure (To Be Created by Agent in Steps 1–9)
```text
chronos-ledger/
├── AGENT_INSTRUCTIONS.md
├── SPEC.md
├── STEPS.md
├── BENCHMARKS.md
├── ACCEPTANCE_CRITERIA.md
├── FALLBACKS.md
├── PROGRESS.json
├── PROGRESS.md
├── README.md
├── .env.example
├── .github/workflows/ci.yml
├── render.yaml
├── scripts/
│   ├── check_env.ps1
│   ├── dev_up.ps1
│   └── run_all_tests.ps1
├── services/
│   ├── ledger-rs/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── main.rs
│   │       ├── domain.rs        # i64/i128 integer minor units, invariants, errors
│   │       ├── wal.rs           # Checksummed WAL + group-commit + SHA-256 state hash
│   │       ├── engine.rs        # Deterministic actor + naive row-lock baseline mode
│   │       ├── storage.rs       # Postgres (Neon) + SQLite fallback + Upstash/in-mem cache
│   │       └── api.rs           # axum REST endpoints + CORS + /health
│   └── forensics-py/
│       ├── Dockerfile           # Compatible with Hugging Face Spaces (port 7860/8000) & Render
│       ├── requirements.txt
│       ├── app/
│       │   ├── main.py          # FastAPI endpoints (/health, /analyze/batch, /analyze/sample)
│       │   ├── detector.py      # Statistical rules + seeded Isolation Forest
│       │   └── schemas.py       # Pydantic v2 strict minor-unit schemas
│       └── tests/
│           └── test_forensics.py
├── apps/
│   └── web/
│       ├── package.json
│       ├── vercel.json
│       ├── playwright.config.ts
│       ├── src/app/             # Live Ledger, WAL Replay, Benchmark Charts, Forensics Feed
│       └── tests/e2e/           # Headless Playwright E2E suite
├── benchmarks/
│   ├── bench_runner.ps1 / .py   # Orchestrates Mode A, B, C + Uniform + Zipfian + Replay
│   ├── results.json             # Actual measured outputs + hardware specs
│   └── REPORT.md                # Auto-generated markdown table vs published baselines
└── infra/
    └── aws-optional/            # OPTIONAL LAST STEP ONLY: AWS Free Tier Terraform templates
        ├── README.md
        ├── main.tf
        └── variables.tf
```

---

## 3. Core Financial & WAL Invariants (`services/ledger-rs`)
1. **Integer Minor Units Only:**
   - All balances and transfer amounts use `i64` (balances `i128` for aggregate safety; amounts `> 0` `i64`). **Zero `f32`/`f64`** in ledger arithmetic.
2. **Account Model:**
   - `account_id`: `u128` or `String` (canonical UUID/slug)
   - `currency`: ISO-4217 3-letter code (`"USD"`, `"PKR"`, etc.)
   - `kind`: `"USER" | "MERCHANT" | "TREASURY" | "ISSUANCE"`
   - `allow_overdraft`: `bool` (true ONLY for `ISSUANCE` mint/seed accounts)
   - `balance_minor`: `i64`
   - `version`: `u64`
3. **Transfer Invariants:**
   - `amount_minor > 0`
   - `debit_account_id != credit_account_id`
   - Same currency between debit and credit accounts
   - If `!debit_account.allow_overdraft`, `debit_account.balance_minor >= amount_minor`
   - Global supply conservation: `sum(all_non_issuance_balances) + sum(issuance_balances) == 0` at all times.
4. **Idempotency:**
   - Every `POST /v1/transfers` requires `idempotency_key` (`String`, 8–128 chars).
   - Compute `payload_hash = sha256(canonical_json(debit, credit, amount_minor, currency))`.
   - Same `idempotency_key` + same `payload_hash` -> return original `200 OK` receipt with `"idempotent_replay": true` (no double debit).
   - Same `idempotency_key` + different `payload_hash` -> return `409 Conflict` (`IDEMPOTENCY_CONFLICT`).
5. **Checksummed WAL & Canonical State Hash:**
   - Each committed transfer appends a framed record `(seq: u64, crc32: u32, payload_bytes)` to `chronos.wal`.
   - On startup replay: verify `crc32` frame by frame. If a trailing partial/corrupted frame exists from a simulated crash (`SIGKILL`/power loss), truncate cleanly at last valid frame boundary and log recovery count.
   - `GET /v1/ledger/state-hash` sorts all accounts deterministically by `account_id` and hashes `(account_id, currency, balance_minor, version)` via SHA-256 -> `state_hash_sha256`.

---

## 4. API Contracts
### Rust Ledger (`services/ledger-rs`, default port `8080`)
- `GET /health` -> `{ "status": "ok", "db_backend": "postgres|sqlite_fallback", "cache_backend": "upstash|in_memory", "wal_seq": u64, "state_hash": "..." }`
- `POST /v1/accounts` -> Create account (`id`, `currency`, `kind`, `initial_mint_minor` optional via issuance transfer)
- `GET /v1/accounts` -> List accounts + global invariant check (`invariant_ok: bool`, `net_sum_minor: i128`)
- `POST /v1/transfers` -> Execute atomic double-entry transfer (`idempotency_key`, `debit_account_id`, `credit_account_id`, `amount_minor`, `currency`, `metadata`)
- `GET /v1/transfers?limit=50` -> Recent committed transfers
- `GET /v1/ledger/state-hash` -> Deterministic SHA-256 state hash + `wal_seq`
- `POST /v1/ledger/replay-verify` -> Re-reads WAL from disk into a fresh shadow state and confirms `shadow_hash == live_hash`
- `POST /v1/bench/run` (dev/bench only, gated by env `CHRONOS_ENABLE_BENCH=true`) -> Runs in-process Mode A/B/C micro-benchmark or invoked via dedicated `cargo run --release --bin bench` CLI.

### Python Forensics (`services/forensics-py`, default port `8000`)
- `GET /health` -> `{ "status": "ok", "detector": "isolation_forest_plus_rules", "seed": 42 }`
- `POST /analyze/batch` -> Accepts `{ "transfers": [...] }` -> returns `{ "summary": {...}, "alerts": [{ "transfer_id", "risk_score", "severity", "reasons": [...] }] }`
- `POST /analyze/sample` -> Generates deterministic synthetic stream (normal + injected structuring/velocity/ping-pong anomalies) and returns scored alerts for quick demo/E2E checks.

---

## 5. Free-First Deployment & Optional AWS Last
- **Primary Free Stack (Step 9A):**
  - `apps/web` -> Vercel Hobby / Cloudflare Pages (`NEXT_PUBLIC_LEDGER_URL`, `NEXT_PUBLIC_FORENSICS_URL`)
  - `services/ledger-rs` -> Render Free Web Service (`render.yaml`, Docker)
  - `services/forensics-py` -> Hugging Face Spaces (`Dockerfile` + port 7860/8000 env compatibility) or Render
  - Postgres -> Neon Free Serverless (`DATABASE_URL`)
  - Redis -> Upstash Free Serverless (`REDIS_URL`)
- **Optional AWS Free Tier IaC (Step 9B — Last Resort):**
  - `infra/aws-optional/` contains Terraform HCL (`main.tf`, `variables.tf`, `README.md`) targeting AWS Free Tier (`t2.micro` EC2 / ECR / optional RDS `db.t3.micro` notes) purely as DevOps proof—never executed automatically and never requiring a credit card during build/test.
