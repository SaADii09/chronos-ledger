# ChronosLedger

**Deterministic Double-Entry Financial Ledger, Crash-Replay Engine & Anomaly Forensics Suite**

ChronosLedger is a systems-engineering flagship combining **Rust** (high-throughput deterministic double-entry core + write-ahead log replay), **Python** (FastAPI statistical + Isolation Forest transaction anomaly forensics), **Next.js / TypeScript** (live replay, Zipfian contention visualizer & cold-start-aware console), and **100% free, zero-credit-card cloud deployments** (with optional AWS Free Tier Terraform last).

## Why This Exists
In the AI coding era, CRUD apps and chatbot wrappers prove nothing. ChronosLedger targets hard systems invariants that interviewers test directly:
- **Zero floating-point drift:** All monetary amounts use integer minor units (`i64` / `i128`) with strict balanced-debit/credit invariants (`sum(debits) == sum(credits)`).
- **Idempotency & deterministic WAL replay:** Crash-kill recovery produces the exact same SHA-256 ledger state hash after replay.
- **Measured concurrency under Zipfian skew:** Benchmarks compare our batched Rust engine directly against naive PostgreSQL row-locking (`SELECT ... FOR UPDATE`) and publish reproducible latency/TPS curves anchored to published **PostgreSQL vs. TigerBeetle** OLTP baselines.

## Published Baseline Reference (See `BENCHMARKS.md`)
| Engine / Pattern | Throughput (TPS) | High-Contention (Zipfian) Behavior | I/O / Latency Profile |
|---|---|---|---|
| **PostgreSQL OLTP** (`SELECT ... FOR UPDATE` / tuned) | ~3,300–15,000 TPS | Degrades sharply under hot-account lock contention | Disk `fsync()` dominates (80–90% wall-clock) |
| **TigerBeetle** (Specialized Batched State Machine) | ~42,000–48,000+ TPS local (100k+ cluster) | Flat curve (~4.6× higher throughput under skew) | 90% I/O in 64–512 µs via batching |
| **ChronosLedger (Measured Locally + CI)** | *Recorded after Step 4* | *Recorded after Step 4* | *Recorded after Step 4* |

## Free Deployment Architecture (No Credit Card Required)
1. **Frontend (`apps/web` — Next.js):** Vercel Hobby or Cloudflare Pages
2. **Rust Ledger Engine (`services/ledger-rs` — `axum`):** Render Free Web Service (Docker)
3. **Python Forensics API (`services/forensics-py` — FastAPI):** Hugging Face Spaces (Docker CPU, 16 GB RAM) or Render
4. **PostgreSQL:** Neon Free Serverless Postgres (persistent, no 30-day wipe)
5. **Redis / Rate-Limit & Stream Cache:** Upstash Free Serverless Redis
6. **CI & Automated E2E + Benchmarks:** GitHub Actions
7. **Optional Last Step (`infra/aws-optional/`):** AWS Free Tier Terraform (`t2.micro`/ECS/RDS templates — never required)

## Autonomous Agent Build Entrypoint
If you are an AI agent building this repository, start by reading [`AGENT_INSTRUCTIONS.md`](./AGENT_INSTRUCTIONS.md) and [`PROGRESS.json`](./PROGRESS.json).
