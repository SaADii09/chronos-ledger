# ChronosLedger Web Console (`apps/web`)

Next.js 16 (App Router) dashboard for the ChronosLedger ledger + forensics
services. Built in Step 6, Task 1.

## Stack

- Next.js 16.5.0, React 19.3.1, Tailwind CSS 4.3.3, TypeScript 5.9.3
- App Router, `src/` directory, `@/*` import alias
- Zero runtime dependencies beyond the scaffold (no chart libraries, no state
  managers, no data-fetching libraries). Charts are hand-rolled inline SVG.

## Environment

Defaults match `.env.example` so the app runs with zero setup:

| Variable | Default |
|---|---|
| `NEXT_PUBLIC_LEDGER_URL` | `http://127.0.0.1:8080` |
| `NEXT_PUBLIC_FORENSICS_URL` | `http://127.0.0.1:8000` |

Override via `.env` (gitignored) or the shell environment.

## Scripts

| Script | Purpose |
|---|---|
| `npm run dev` | Start dev server on port 3000 (`next dev -p 3000`) |
| `npm run build` | Production build (gate: exit 0) |
| `npm run start` | Start production server |
| `npm run lint` | ESLint (gate: exit 0, zero warnings) |
| `npx tsc --noEmit` | Type check (gate: exit 0) |

## Cold-start behavior

The `HealthBanner` polls both `/health` endpoints concurrently with exponential
backoff (1s → 2s → 4s → 8s → 16s → 16s, max 6 attempts ≈ 47s, 5s per-request
timeout, ±200ms jitter). A backend that never responds 2xx is marked `offline`
and polling stops; click **Retry** to resume. No optimistic healthy state is
ever shown.

## Benchmarks data

Measured numbers are read at runtime from the committed
`benchmarks/results.json` (repo root) by the server-only loader
`src/lib/benchmarks.ts`. Nothing is copied into `apps/web`.

**Step 9 note:** `benchmarks/results.json` lives outside `apps/web`, so a
Vercel production build will not trace it automatically. Add it via
`outputFileTracingIncludes` in `next.config.ts` (or serve it at a deploy
path) before production builds reference this loader.

## Project structure

```
src/
  app/          App Router (layout, globals.css, page)
  lib/          config.ts, types.ts, api.ts, benchmarks.ts
  hooks/        useBackendHealth.ts
  components/   HealthBanner.tsx, ui/StatusPill.tsx
```
