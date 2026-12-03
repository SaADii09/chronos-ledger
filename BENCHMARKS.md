# ChronosLedger Benchmarks & Grounded Baselines

## 1. Published Internet Baselines (Reference Targets — Never Claim These As Your Own!)

Based on published OLTP double-entry ledger benchmarks (**PostgreSQL vs. TigerBeetle** / SoftwareMill & systems evaluations):

| Baseline System | Workload Pattern | Published Throughput / Latency | Bottleneck / Mechanism |
|---|---|---|---|
| **PostgreSQL OLTP** (row-locking `SELECT ... FOR UPDATE` / tuned) | Uniform double-entry transfers | **~3,300 – 15,000 TPS** (upper bound only with heavy batching) | Synchronous `fsync()` calls consume ~80–90% of wall-clock time under write load |
| **PostgreSQL OLTP** | High-contention **Zipfian skew** (hot treasury/fee accounts) | Sharp collapse due to row-lock serialization | Multiple transactions wait sequentially on the same account row lock |
| **TigerBeetle** (specialized state machine) | Single-node batched double-entry | **~42,000 – 48,000+ TPS** local (**100,000+ TPS** multi-node cluster) | Deterministic batching + sequential I/O (`90%` of I/O ops in **64–512 µs**) |
| **TigerBeetle vs. PostgreSQL** | Heavy Zipfian hotspot skew | **~4.6× higher throughput** vs. Postgres under skew | Eliminates row-lock thrashing via deterministic transfer queues |

---

## 2. What ChronosLedger Must Actually Measure & Publish

Instead of claiming TigerBeetle numbers, ChronosLedger ships an **apples-to-apples local + CI benchmark harness** (`benchmarks/`) comparing **3 real modes** on the exact same machine and dataset:

1. **Mode A — Naive PostgreSQL Row-Locking Baseline** (or SQLite `BEGIN IMMEDIATE` fallback if Postgres unavailable locally, clearly labeled as `sqlite_fallback` and never mislabeled as Postgres):
   - Standard `SELECT ... FOR UPDATE` balance check + debit/credit insert per HTTP/transaction call.
2. **Mode B — ChronosLedger Rust Engine (Single-Transfer WAL + In-Memory State)**:
   - Deterministic Rust actor/state-machine with integer minor-unit arithmetic + append-only WAL.
3. **Mode C — ChronosLedger Rust Batched Engine (Group-Commit WAL + Async DB Sink)**:
   - Micro-batched group commit (e.g., batch sizes `1`, `64`, `256`, `1024`) flushing WAL + batching SQL persistence.

### Required Benchmark Matrix (Run in Step 4 & CI Step 8)
- **Workload 1 — Uniform Random Accounts (10,000 accounts):**
  - Measure TPS, p50, p95, p99 latency (ms), and error/retry rate across concurrency `16`, `64`, `128`.
- **Workload 2 — Zipfian Hot-Account Skew (80% of transfers hit top 5 hot treasury/merchant accounts):**
  - Measure TPS degradation ratio (`zipfian_tps / uniform_tps`) and p99 tail latency vs. Mode A.
- **Workload 3 — Crash-Replay Recovery Speed:**
  - Append `100,000` committed transfers to WAL -> kill/restart process -> measure cold WAL replay duration (ms + transfers/sec) and verify identical **SHA-256 canonical state hash**.

---

## 3. Target Engineering Thresholds (Realistic Local / CI Goals)
- **Correctness:** `0` failed accounting invariants across `100,000+` concurrent/skewed transfers (`sum(all_accounts) == initial_minted_supply`).
- **Speedup vs. Naive Row-Locking:** Mode C (Batched) should achieve **>= 3× higher TPS** than Mode A under Zipfian hot-account skew on the same machine, and **>= 10,000 TPS** (in-process / local HTTP batched) on standard developer hardware. *(If hardware is constrained or disk fsync slows Mode C, tune group-commit batching honestly and record exact results—never fake numbers.)*
- **Replay Determinism:** 100% SHA-256 state hash match across `3` independent crash-and-replay runs.

---

## 4. Required Output Schema (`benchmarks/results.json`)
Every benchmark run MUST overwrite/append to `benchmarks/results.json` with:
```json
{
  "run_id": "2026-12-03T12:00:00Z",
  "environment": {
    "os": "Windows 11 / Ubuntu CI",
    "cpu_model": "...",
    "cpu_cores": 8,
    "ram_gb": 16,
    "storage_type": "NVMe SSD / CI runner",
    "rust_version": "...",
    "db_backend": "postgres_local | neon | sqlite_fallback"
  },
  "baselines_reference": {
    "source": "Published PostgreSQL vs TigerBeetle OLTP benchmarks",
    "postgres_oltp_tps_range": "3300-15000",
    "tigerbeetle_local_tps_range": "42000-48000+",
    "tigerbeetle_skew_multiplier": "4.6x"
  },
  "measured": {
    "uniform": [],
    "zipfian_skew": [],
    "wal_replay": {}
  }
}
```
