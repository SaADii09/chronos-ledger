# ChronosLedger — Free-First Deployment (Step 9A)

This document is the single source of truth for deploying ChronosLedger.
It covers the three target platforms and the exact environment variables each needs.
AWS IaC (`infra/aws-optional/`) is **deliberately deferred to Step 9B** and is
not part of this 100% free-no-CC deployment.

---

## Three Free-Tier Targets

### 1. Rust Ledger — Render Docker Web Service (Free plan)

- **Image**: `services/ledger-rs/Dockerfile` (multi-stage: `rust:1.99-slim` builder +
  `debian:bookworm-slim` runtime).
- **Port**: The container exposes `8080`. Render injects its own `$PORT` at runtime;
  the Dockerfile CMD honors both: prefer `PORT` then `LEDGER_PORT`.
  Set `LEDGER_PORT=8080` in the Render dashboard env vars.
- **Health**: `GET /health` → `{status, db_backend, cache_backend, wal_seq, state_hash}`.
- **Env vars** (in Render dashboard or `render.yaml`):
  - `LEDGER_PORT=8080` — Rust service default; Render overrides with `$PORT`.
  - `CHRONOS_DB_MODE=auto` — auto-detects backend: PostgreSQL if
    `DATABASE_URL` is set and reachable, otherwise falls back to SQLite.
  - `CHRONOS_WAL_PATH=/data/chronos.wal` — WAL file path. A volume mounted
    at `/data` persists the WAL across restarts. **Free Render disks are
    ephemeral**: if no disk is mounted, the WAL resets on cold start and the
    service rebuilds state from seeds + WAL replay (the designed recovery path).
  - `DATABASE_URL` — optional Neon Postgres URL. Leave empty for sqlite_fallback.
    When set and reachable → PostgreSQL backend; when absent or unreachable →
    SQLite fallback (honored by `create_db_backend` in storage.rs).
- **Free-tier caveats**:
  - Cold starts: 30–50s wake-up. The web console Health Banner implements
    non-blocking health-ping retry with exponential backoff and shows
    `"Warming up free-tier service..."` until the backend replies healthy.
  - No persistent disk by default on the free tier. Mount a Render Persistent
    Disk at `/data` if you need WAL persistence across restarts.
  - No custom domain without DNS setup outside the free tier.

### 2. Python Forensics — Render / Hugging Face Spaces (Free plan)

- **Image**: `services/forensics-py/Dockerfile` (python:3.13-slim, already honors
  `PORT` at runtime).
- **Port**: The Dockerfile sets `ENV PORT=8000` and runs
  `CMD uvicorn app.main:app --host 0.0.0.0 --port ${PORT:-8000}`.
  - Render sets its own `$PORT` → service binds to whatever Render assigns.
  - HF Spaces sets `PORT=7860` → same image deploys on port 7860 without
    any Dockerfile edits.
- **Health**: `GET /health` → `{"status": "ok", "detector": "...", "seed": 42}`.
- **Env vars** (in Render dashboard or `render.yaml`):
  - `PORT=8000` — honored by the Dockerfile CMD. Render overrides with its
    `$PORT`; for HF Spaces set `PORT=7860`.
  - `FORENSICS_PORT=8000` — used by `python -m app` / `__main__.py` locally;
    kept for parity with `.env.example`.
  - `CHRONOS_WAL_PATH=/data/chronos.wal` — documented for parity; the
    forensics service does not require WAL (it is a read-only analysis API).
- **Free-tier caveats**:
  - Cold starts: 30–50s wake-up. Same Health Banner mitigation as the ledger.
  - No persistent disk needed for basic forensics (stateless analysis API).
  - HF Spaces cold-start behavior is identical to Render (warm-up banner).

### 3. Web Console — Vercel (Frontend, free tier)

- **Framework**: Next.js 16.5.0 (`apps/web`).
- **Config**: `apps/web/vercel.json` (minimal; only what Vercel needs).
- **Env vars** (in Vercel dashboard, per deployment):
  - `NEXT_PUBLIC_LEDGER_URL` — base URL of the deployed ledger API
    (e.g. `https://chr-ledger-xyz.render.com`). Pointed at the deployed
    Render ledger-rs service URL.
  - `NEXT_PUBLIC_FORENSICS_URL` — base URL of the deployed forensics API
    (e.g. `https://forensics-xyz.hf.space` or Render URL). Pointed at the
    deployed forensics service URL.
- **Build**: `next build` → outputs static files hosted by Vercel.
- **Free-tier caveats**:
  - Vercel free tier puts deployments to sleep after inactivity (similar
    cold-start behavior). The Health Banner warm-up mitigation applies.
  - Edge functions may have limitations; this config uses standard Node.js
    builds only.
  - No custom domain without Vercel DNS or external DNS pointing.

---

## Environment Variable Summary

| Variable | Meaning | Required? | Deploy target(s) |
|---|---|---|---|
| `CHRONOS_DB_MODE` | `auto` → sqlite if no DATABASE_URL, else postgres | Yes (for ledger) | Render ledger |
| `DATABASE_URL` | Neon Postgres connection string (optional) | No; omitted → sqlite_fallback | Render ledger |
| `CHRONOS_WAL_PATH` | Path to WAL file (default `/data/chronos.wal`) | Yes (for ledger) | Render ledger |
| `LEDGER_PORT` | Rust API port (default `8080`) | Yes (for ledger) | Render ledger |
| `PORT` | Forwarded by Dockerfile CMD (Render/HF override) | Yes (forensics) | Render forensics, HF Spaces |
| `FORENSICS_PORT` | Used by `python -m app` locally (default `8000`) | Recommended | Both forensics |
| `NEXT_PUBLIC_LEDGER_URL` | Ledger API base URL for the web console | Yes (for web) | Vercel |
| `NEXT_PUBLIC_FORENSICS_URL` | Forensics API base URL for the web console | Yes (for web) | Vercel |
| `WEB_PORT` | Web console port (default `3000`) | No | Local dev only |

---

## WAL Persistence & Free-Tier Tradeoff

The write-ahead log (`CHRONOS_WAL_PATH`) is the durability mechanism for the
ledger. On Render free tier:

- **With a Persistent Disk mounted at `/data`**: the WAL file survives
  restarts and cold starts. State is fully persistent.
- **Without a disk** (default free tier): the `/data` directory is ephemeral.
  On container restart the WAL file is lost. The service starts with a fresh
  log (sequence 0), and state is rebuilt from the durable account snapshots
  in SQLite (or the in-memory fallback) + WAL replay. This is the designed
  recovery path — no data is corrupted, but any WAL entries since the last
  deployment are discarded.

**Mitigation**: If you need WAL persistence across restarts, upgrade to a
Render paid plan (which includes persistent disks) or externalize the WAL
and account state to Neon Postgres + Upstash Redis. The service code
already supports `CHRONOS_DB_MODE=auto` with clean sqlite fallback.

---

## Cold-Start Warm-Up Banner ( web console )

The web console (`apps/web`) implements a Health Banner that:

1. Polls `/health` on both the ledger and forensics backends.
2. Shows `"Warming up free-tier service..."` while either backend is not yet healthy.
3. Uses exponential backoff (retry with increasing delays, up to ~47s total).
4. Transitions to `"online"` status once both backends respond `200`.
5. If a backend sleeps >45s, the banner offers an offline/demo snapshot mode
   (the console can fall back to the last measured benchmark data from
   `benchmarks/results.json`).

This banner is the mitigation for free-tier cold starts across all three
target platforms (Render, HF Spaces, Vercel).

---

## Step 9A vs 9B

- **9A (this document)**: 100% free, no credit card required. Deploys to
  Render (free tier) + Vercel (free tier) + HF Spaces (free tier).
  All manifests (Dockerfiles, render.yaml, vercel.json, README_HF_SPACES.md)
  are designed for the free tier only.

- **9B (optional, deferred)**: AWS IaC via Terraform in
  `infra/aws-optional/`. This includes `main.tf`, `variables.tf`, and
  `README.md` marked **Optional — Free Tier / Not Required**. Run
  `terraform validate` if `terraform` is installed, otherwise syntax-check
  HCL cleanly. This step is **not** part of 9A and should not be created
  here.

---

## Verification (no Docker on this host)

Since Docker is not installed on this Windows host, images cannot be built
or run. Validation is done by reading the manifests against the real service
code:

- **Dockerfile CMD/env consistency**:
  - `services/ledger-rs/Dockerfile`: `ENV LEDGER_PORT=8080`, `CMD ledger-rs` —
    binary name matches `Cargo.toml [[bin]] name = "ledger-rs"`; env vars
    `CHRONOS_DB_MODE`, `CHRONOS_WAL_PATH`, `DATABASE_URL` match `config.rs`
    `Settings::load()` keys.
  - `services/forensics-py/Dockerfile`: `ENV PORT=8000`, `CMD uvicorn ... --port ${PORT:-8000}`
    — honors `PORT` env var (7860 for HF Spaces, default 8000 for Render).
  - `apps/web/next.config.ts`: standard Next.js 16.5.0 config; `vercel.json`
    only contains build/env/headers/routes that Vercel needs (no framework-
    invalid overrides).

- **YAML validation**: `render.yaml` structure matches Render's expected
  format (services, env, healthCheck). `vercel.json` is valid JSON.

- **No secrets committed**: All env vars are documented as empty strings or
  defaults; no credentials or connection strings are hardcoded.

- **Consistency check**: Every `EXPOSE`, `ENV`, and `CMD` shape matches the
  real service entrypoints (ledger binary name, python `uvicorn app.main:app`,
  next build start).

---

## Honest Free-Tier Summary

| Platform | Free tier works? | Cold-start mitigation | WAL persistence |
|---|---|---|---|
| Render (ledger) | Yes | Health Banner retry (~47s) | Ephemeral disk by default; mount Persistent Disk for persistence |
| Render (forensics) | Yes | Health Banner retry (~47s) | Not required (stateless) |
| HF Spaces (forensics) | Yes | Health Banner retry (~47s) | Not required (stateless) |
| Vercel (web console) | Yes | Health Banner retry (~47s) | N/A (frontend only) |

All three targets are deployable on a true 100% free tier with no credit
card. The only real limitation is the ephemeral disk on Render (mitigated by
the designed WAL replay recovery path or a paid Persistent Disk upgrade).