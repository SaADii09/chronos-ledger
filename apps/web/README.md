# ChronosLedger Web Console (`apps/web`)

Next.js 16 (App Router) dashboard for the ChronosLedger ledger + forensics
services. Built in Step 6, Task 6 (app shell, accessibility, error boundaries,
final gates).

## Prerequisites

- Node.js >= 20.9 (Next 16.5.0 requires `engines.node >= 20.9.0`; host has
  Node v26.14.0)
- npm (comes with Node)

## Install

```
cd apps/web
npm install
```

## Run

Default dev server on port 3000:

```
npm run dev
```

Then open `http://127.0.0.1:3000/`.

### Port-conflict note for shared machines

Port 3000 may be occupied by another project's dev server (e.g. TraceVault on
this shared host). If `npm run dev` fails with `EADDRINUSE`, run on a unique
port instead — never kill processes you did not start:

```
npx next dev -p 3140
```

Then open `http://127.0.0.1:3140/`. The production build and gates are
port-independent.

## Environment variables

Defaults match `.env.example`, so the app runs with zero setup:

| Variable | Default | Purpose |
|---|---|---|
| `NEXT_PUBLIC_LEDGER_URL` | `http://127.0.0.1:8080` | Ledger (Axum) service base URL |
| `NEXT_PUBLIC_FORENSICS_URL` | `http://127.0.0.1:8000` | Forensics (FastAPI) service base URL |

Override via `.env` (gitignored) or the shell environment.

## Scripts

| Script | Purpose |
|---|---|
| `npm run dev` | Start dev server on port 3000 (`next dev -p 3000`) |
| `npm run build` | Production build (gate: exit 0) |
| `npm run start` | Start production server |
| `npm run lint` | ESLint (gate: exit 0, zero warnings) |
| `npx tsc --noEmit` | Type check (gate: exit 0) |

## The four panels

The page composes four section anchors, reachable from the header nav:

- `#ledger` — **Live Ledger & Chaos Trigger**: create accounts, submit
  transfers, and run four deterministic idempotency vectors (duplicate key,
  conflicting key, self-transfer, over-balance) showing real status codes and
  real bodies.
- `#wal` — **WAL Crash-Replay Verifier**: trigger `POST /v1/ledger/replay-verify`
  and inspect the live SHA-256 state hash vs. the rebuilt shadow hash, plus the
  WAL sequence. Also fetches `GET /v1/ledger/state-hash`.
- `#benchmarks` — **Benchmark Visualization**: measured TPS (`tps_mean` with
  `tps_stdev` error bars) from the committed `benchmarks/results.json` plotted
  against published PostgreSQL / TigerBeetle reference bands (kept separate
  from measured series). No synthetic numbers.
- `#forensics` — **Anomaly Forensics**: send a sample stream or custom batch to
  the forensics service and inspect flagged risk scores & reasons.

## Cold-start / offline behavior

The `HealthBanner` polls both `/health` endpoints concurrently with exponential
backoff (1s → 2s → 4s → 8s → 16s → 16s, max 6 attempts ≈ 47s, 5s per-request
timeout, ±200ms jitter). A backend that never responds 2xx is marked `offline`
and polling stops; click **Retry** to resume. No optimistic healthy state is
ever shown.

When the forensics service is unreachable, the forensics panel replays a
captured snapshot (`public/forensics-sample-fallback.json`) under a visible
"OFFLINE — captured snapshot" badge labeled with its endpoint, `n_transfers`,
and detector. No invented alerts.

Benchmark numbers are read at runtime from the committed
`benchmarks/results.json` (repo root) by the server-only loader
`src/lib/benchmarks.ts`. Nothing is copied into `apps/web`.

**Step 9 note:** `benchmarks/results.json` lives outside `apps/web`, so a
Vercel production build will not trace it automatically. Add it via
`outputFileTracingIncludes` in `next.config.ts` (or serve it at a deploy
path) before production builds reference this loader.

## Gates (all must pass, exit 0)

```
cd apps/web
npm run lint        # zero errors, zero warnings
npx tsc --noEmit    # zero type errors
npm run build       # Next 16 production build succeeds
```

## Project structure

```
src/
  app/          App Router (layout, globals.css, page, error, global-error, loading)
  lib/          config.ts, types.ts, api.ts, benchmarks.ts
  hooks/        useBackendHealth.ts
  components/
    HealthBanner.tsx, ui/StatusPill.tsx
    layout/     ConsoleHeader.tsx, ConsoleFooter.tsx
    ledger/     LiveLedgerPanel, AccountForm, AccountTable, TransferForm, ChaosTrigger, LedgerSection
    wal/        ReplayVerifierPanel, StateHashDisplay, WalSection
    benchmarks/ BenchmarkPanel, BenchmarkChart, BenchmarkSection
    forensics/  ForensicsPanel, AlertTable, ForensicsSection
```

## Testid contract

The pinned `data-testid` contract for Step 7's Playwright suite lives at
`docs/step6-testid-contract.md`. Every id there is verified against grep
reality at file:line.
