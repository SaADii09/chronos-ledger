# Plan — Step 6: Next.js Interactive Web Console (`apps/web`)

## Provenance and validation status

- Structure produced by the `planner` role (`ultra-256k`); the plan document itself is
  authored and pinned by the orchestrator because the planner role is configured
  read-only (`edit` denied in `.opencode/agents/planner.md`) and could not write it.
  Three planner reports claimed file writes that never happened — the orchestrator
  verified the filesystem each time and authored this document instead.
- Every contract below was read from the real source by the orchestrator:
  `services/ledger-rs/src/api.rs` (route table + DTO shapes), `services/ledger-rs/src/domain.rs`
  (Account / TransferRequest / TransferReceipt), `services/forensics-py/app/main.py`
  (endpoints + sample stream), `benchmarks/results.json` (measured data shape),
  `.env.example` (ports + public URLs).
- Version pins were verified against the **live npm registry on 2026-12-04**
  (`registry.npmjs.org/next|react|tailwindcss/latest`): **next@16.5.0**,
  **react@19.3.1**, **tailwindcss@4.3.5**. next@16.5.0 declares `engines.node >= 20.9.0`
  (host has Node v26.14.0) and peer deps `react ^19.0.0` / `react-dom ^19.0.0`, so React
  19.3.1 is the correct pairing. No other runtime dependencies are permitted (see
  "Dependency policy").
- This plan is a gate: it is not executed until a validation subagent returns
  `approve` on the checklist in "Validation checklist".

## Goal (from STEPS.md Step 6, lines 77-84)

Build a polished TypeScript Next.js App Router dashboard (`apps/web`) featuring:
1. Free-Tier Cold-Start Warm-Up Banner: polls `/health` on **both** backends with
   retry/backoff and a clear "Warming up free-tier service..." indicator + offline
   benchmark-snapshot mode.
2. Live Ledger & Chaos Trigger: create accounts, submit transfers, test
   duplicate/conflicting idempotency keys live.
3. WAL Crash-Replay Verifier: trigger `POST /v1/ledger/replay-verify`, inspect live
   SHA-256 state hash + WAL sequence.
4. Uniform vs. Zipfian Benchmark Visualization: interactive chart of **measured**
   `benchmarks/results.json` curves side-by-side with labeled
   PostgreSQL/TigerBeetle **reference** bands (reference vs measured clearly separated).
5. Anomaly Forensics Panel: send a live/sample batch to the FastAPI
   `/analyze/sample` or `/analyze/batch` endpoint and inspect flagged risk scores & reasons.

Verify: `npm run build` and `npm run lint` inside `apps/web` pass with **zero errors**
(plus `npx tsc --noEmit` for type strictness).

## Verified API contracts (do not deviate — read from source)

### Ledger service (Axum, `services/ledger-rs/src/api.rs`)

| Route | Contract |
|---|---|
| `GET /health` | `{status, db_backend, cache_backend, wal_seq, state_hash}` |
| `POST /v1/accounts` | body `{account_id, currency, kind, balance_minor?}` → `{account_id, version}` |
| `GET /v1/accounts` | `{accounts: [{account_id, currency, kind, balance_minor, version}], invariant_ok, net_sum_minor}` |
| `POST /v1/transfers` | body `{idempotency_key, debit_account_id, credit_account_id, amount_minor, currency, metadata?}` → `{transfer_id, sequence, idempotent_replay}` |
| `GET /v1/transfers?limit=N` | `{transfers: [...]}` newest-first; `limit` 1..=1000, default 50 |
| `GET /v1/ledger/state-hash` | `{state_hash_sha256, wal_seq}` |
| `POST /v1/ledger/replay-verify` | `{shadow_hash_sha256, live_hash_sha256, match, wal_seq}` |
| `POST /v1/bench/run` | benchmark report; **404 unless `CHRONOS_ENABLE_BENCH=true`** — not used by this step |

- Error mapping: 400 (`InvalidAmount`/`SelfTransfer`/`CurrencyMismatch`/`UnknownAccount`),
  409 (`InsufficientFunds`/`IdempotencyConflict`), 500 (infrastructure); error body
  `{"error": "..."}`. The chaos panel exercises the 409-conflicting-key and 400-self-transfer
  paths, and the duplicate-key path returns `idempotent_replay: true` with the original
  `transfer_id`.
- Idempotency key travels **inside the JSON body** (not a header) and must be 8-128 chars.
- CORS: `CorsLayer::permissive()` — any origin, no credentials. Browser fetch from
  `http://127.0.0.1:3000` works in local dev without a proxy.

### Forensics service (FastAPI, `services/forensics-py/app/main.py`)

| Route | Contract |
|---|---|
| `GET /health` | `{status, detector, seed}` (honest detector name; `deterministic_fallback_plus_rules` on this host) |
| `POST /analyze/batch` | body `{transfers: [TransferIn, ...]}` → `AnalysisResponse` |
| `POST /analyze/sample?n_transfers=N` | deterministic sample stream → `AnalysisResponse` (`N` default 200, bounds 0..=5000) |

`AnalysisResponse`: `{summary: {total, flagged, by_severity: {low, medium, high}, by_rule: {velocity_burst, structuring, round_amount, ping_pong}}, alerts: [{transfer_id, risk_score, severity, reasons[]}], detector, seed}`.

### Measured benchmark data (`benchmarks/results.json`, committed ground truth)

- Top level: `{run_id, environment, baselines_reference, measured}`.
- `baselines_reference`: `{source: "Published PostgreSQL vs TigerBeetle OLTP benchmarks", postgres_oltp_tps_range: "3300-15000", tigerbeetle_local_tps_range: "42000-48000+", tigerbeetle_skew_multiplier: "4.6x"}` — these strings are the reference bands and must be rendered verbatim.
- `measured`: `{uniform: [18 cells], zipfian_skew: [...], wal_replay: {...}}`; each cell:
  `{accounts, batch_config, concurrency, db_backend_label, errors, mode, p50_ms, p95_ms, p99_ms, runs, tps_mean, tps_median, tps_stdev, transfers, workload}`.
- Mode C batched cells carry `batch_config` (e.g. `{max_batch, commit_interval_ms}`); Mode A/B cells have `batch_config: null`.

## Dependency policy

- **Zero runtime npm dependencies beyond the scaffold.** Charts are hand-rolled inline
  SVG (`<svg>` + TSX) — no recharts/chart.js (they would add React 19 peer-dep risk and
  hydration surface). Toast/notification UI is a small custom component. No RNG library.
- Scaffold dependencies come from `create-next-app` itself (next, react, react-dom,
  typescript, @types/*, tailwindcss + @tailwindcss/postcss, eslint + eslint-config-next).
- **Pin exact installed versions in `apps/web/package.json` and record the resolved
  `npm ls` output in the Task 1 report** (same discipline as Step 5's requirements pinning).
- Do NOT add `scikit-learn`, chart libs, state managers, or data-fetching libraries.

## Task breakdown (6 tasks, 3 batches)

### Task 1 — Scaffold, config, typed API layer, warm-up banner (Batch 1, sequential gate)

Files: the whole `apps/web` scaffold (created by `create-next-app`), plus
`src/lib/config.ts`, `src/lib/types.ts`, `src/lib/api.ts`, `src/lib/benchmarks.ts`,
`src/hooks/useBackendHealth.ts`, `src/components/HealthBanner.tsx`,
`src/components/ui/StatusPill.tsx`, modified `src/app/layout.tsx`,
modified `src/app/globals.css`, `src/app/page.tsx` (initial shell only),
`apps/web/README.md`.

Steps:
1. Run `npx create-next-app@16.5.0 --help` inside the repo and **record the real flag
   list** (Next 16 CLI has changed across majors — do not scaffold from memorized flags).
   Then scaffold with the verified flags: `npx create-next-app@16.5.0 apps/web --typescript
   --tailwind --eslint --app --src-dir --import-alias "@/*" --use-npm` (plus whatever the
   verified `--help` shows for React Compiler / Turbopack prompts, chosen to MINIMIZE risk:
   React Compiler opt-in OFF, Turbopack CLI default accepted as-is). If any flag is
   rejected by the CLI, retry without it and record exactly which flags were rejected.
2. `src/lib/config.ts`: read `NEXT_PUBLIC_LEDGER_URL` (default `http://127.0.0.1:8080`) and
   `NEXT_PUBLIC_FORENSICS_URL` (default `http://127.0.0.1:8000`), matching
   `.env.example` (`WEB_PORT=3000`, `LEDGER_PORT=8080`, `FORENSICS_PORT=8000`). Defaults in
   code so the app runs with zero env setup. `.env.example` already documents both vars —
   no change needed there.
3. `src/lib/types.ts`: TypeScript types mirroring the contracts above (HealthResponse,
   Account, CreateAccountRequest/Response, TransferRequest/Receipt, StateHashResponse,
   ReplayVerifyResponse, AnalysisResponse, Alert, Summary, BenchCell, BenchData).
4. `src/lib/api.ts`: typed fetch wrappers returning `Result<T, ApiError>` discriminated
   unions (never throw); 5s AbortController timeout on every call.
5. `src/lib/benchmarks.ts`: server-only loader. `fs.readFileSync` of
   `<repoRoot>/benchmarks/results.json` resolved as
   `path.resolve(process.cwd(), "../../benchmarks/results.json")` (Next cwd = `apps/web`),
   parsed and validated against a local shape check; on failure it returns an explicit
   `{ok: false, reason}` — never synthetic numbers. Single source of truth: no copy of the
   JSON is committed into `apps/web` (duplication risk). A comment records that Step 9's
   Vercel deploy must include the file in tracing (`outputFileTracingIncludes`) or provide
   it at a deploy path.
6. `src/hooks/useBackendHealth.ts`: client hook polling both `/health` endpoints
   concurrently. **Exact parameters (pinned, validator-corrected):** initial delay 1s,
   exponential backoff ×2 capped at 16s (delays: 1, 2, 4, 8, 16, 16s), **max 6 attempts
   ≈ 47s total elapsed**, 5s per-request timeout, ±200ms jitter, then the backend is
   marked `offline` and polling STOPS (no infinite loop; the user clicks Retry). The
   47s budget is derived from FALLBACKS.md line 14 ("automatic switch to offline/demo
   snapshot replay if backend sleeps >45s"): attempts 1-5 cover 31s (a 30-50s cold start
   usually wakes inside this window), attempt 6 crosses 45s+2s of margin, and the switch
   to offline happens immediately after it. Polling only runs in the browser
   (`typeof window !== "undefined"` guard).
7. `src/components/HealthBanner.tsx` (`"use client"`): headline exactly
   `Warming up free-tier Rust/Python engine (~30s)…` (the wording FALLBACKS.md line 14
   mandates), with a live per-backend status row (`checking` / `online` / `offline` +
   attempt counter); when both are online it collapses to a compact status strip; when a
   backend exhausts attempts it shows `OFFLINE` and an explicit Retry button. It must never
   display a healthy state that was not observed.
8. `src/app/page.tsx` initial shell + `layout.tsx` metadata (title "ChronosLedger Console").
9. `apps/web/README.md`: run instructions, env vars, offline behavior.
10. `package.json`: set `"dev": "next dev -p 3000"` (explicit port, avoids collisions).

Acceptance: `npm run build` exit 0; `npm run lint` exit 0 with zero warnings;
`npx tsc --noEmit` exit 0; starting `npm run dev` with both backends DOWN shows the
warm-up banner and never crashes; with both backends UP shows online status.

### Task 2 — Live Ledger & Chaos Trigger panel (Batch 2)

Files: `src/components/ledger/LiveLedgerPanel.tsx`, `AccountForm.tsx`,
`TransferForm.tsx`, `AccountTable.tsx`, `ChaosTrigger.tsx` (`"use client"`).

- Create account form → `POST /v1/accounts` (fields exactly per contract:
  `account_id`, `currency`, `kind`, optional `balance_minor`).
- Transfer form → `POST /v1/transfers` (body `{idempotency_key, debit_account_id,
  credit_account_id, amount_minor, currency}`; key must be 8-128 chars — generate a
  deterministic default key in the UI, e.g. `web-<form-scope>-<counter>`).
- Account table → `GET /v1/accounts`, showing `invariant_ok` and `net_sum_minor` from the
  response (the double-entry invariant the console exists to demonstrate).
- Chaos Trigger with four hardcoded deterministic vectors, each labeled with its expected
  outcome, and each result rendered with the ACTUAL status code and body:
  (a) duplicate idempotency key → `idempotent_replay: true` + original `transfer_id`;
  (b) same key, different payload → 409 `IdempotencyConflict`;
  (c) self-transfer → 400;
  (d) transfer of more than the balance from a non-overdraft account → 409.
  The panel submits them in that order with fixed key patterns (e.g.
  `chaos-dup-0001`, `chaos-conflict-0001`, `chaos-self-0001`, `chaos-funds-0001`) so a
  second click reuses the SAME keys and replays the same vectors deterministically.
- Every failure surface is rendered honestly: real status code, real error body text.

### Task 3 — WAL Crash-Replay Verifier panel (Batch 3 of file scopes; Batch 2 of execution order)

Files: `src/components/wal/ReplayVerifierPanel.tsx`, `StateHashDisplay.tsx`
(`"use client"`).

- Button → `POST /v1/ledger/replay-verify`; render `match`, `shadow_hash_sha256`,
  `live_hash_sha256` (truncated middle, full value in `<title>`/copy button), `wal_seq`.
- Also `GET /v1/ledger/state-hash` for the live comparison row.
- `match === true` renders a green "SHADOW == LIVE" verdict; `false` renders a red
  mismatch verdict with both full hashes; offline renders the banner's offline state
  (never a fake match).
- A one-line explainer: replay rebuilds state from the WAL and compares the SHA-256 hash.

### Task 4 — Benchmark Visualization panel

Files: `src/components/benchmarks/BenchmarkPanel.tsx`, `BenchmarkChart.tsx`,
`chart-geometry.ts` (pure functions), reading the server-loaded data from
`src/lib/benchmarks.ts` (Task 1 file — READ ONLY, do not modify).

- Renders measured TPS (`tps_mean`, with `tps_stdev` as an error bar) for Mode A / B / C
  against concurrency (16/64/128), for `uniform` and `zipfian_skew` selected per cell.
- Chart selection rule (pinned): a Mode C series uses, per concurrency, the cell with the
  **highest `tps_mean`** among that concurrency's batch configs (documented in
  `chart-geometry.ts`); Mode A/B series are the `batch_config === null` cells.
- Reference bands: horizontal bands labeled `PostgreSQL reference 3,300-15,000 TPS` and
  `TigerBeetle reference 42,000-48,000+ TPS` (verbatim from `baselines_reference`, with the
  `source` string attributed in the caption). Bands are drawn dashed/hatched and styled
  distinctly from measured series; the legend separates "ChronosLedger measured" from
  "Published reference". Reference bands only appear on TPS charts (published baselines
  carry no latency bands — do not invent any).
- Tooltip/hover states show exact cell metadata (`mode`, `concurrency`, `runs`, `errors`,
  `transfers`, `workload`). Offline/degenerate cases (missing file, single cell) render an
  explicit reason instead of an empty chart.
- Pure SVG, no runtime deps, deterministic geometry functions (no clock, no randomness).

### Task 5 — Anomaly Forensics panel

Files: `src/components/forensics/ForensicsPanel.tsx`, `AlertTable.tsx`
(`"use client"`), and `apps/web/public/forensics-sample-fallback.json`.

- "Analyze sample" button → `POST /analyze/sample?n_transfers=200`; a JSON textarea allows a
  custom batch → `POST /analyze/batch` with the parsed transfers array.
- Renders `summary` (total, flagged, by_severity, by_rule) and the alerts table
  (`transfer_id`, `severity`, `risk_score`, `reasons[]` joined) using the real response.
- Offline mode replays `public/forensics-sample-fallback.json` with a visible
  "OFFLINE — captured snapshot from <capture note>" badge. The snapshot is produced ONCE,
  honestly, by the implementer running the service locally and saving the real response
  (the file records which n_transfers and detector produced it). No invented alerts, ever.

### Task 6 — App shell, accessibility, error boundaries, final gates (Batch 3)

Files: `src/app/page.tsx` (final composition), `src/components/layout/ConsoleHeader.tsx`,
`src/components/layout/ConsoleFooter.tsx`, `src/app/error.tsx`, `src/app/global-error.tsx`,
`src/app/loading.tsx`, `apps/web/README.md` (final), `docs/step6-testid-contract.md`.

- Compose: HealthBanner full-width on top, then a responsive CSS grid (1/2/3 columns) of the
  four panels; sections anchored (`#ledger`, `#wal`, `#benchmarks`, `#forensics`) with a
  header nav.
- `error.tsx` / `global-error.tsx` boundaries with reset buttons; `loading.tsx` skeleton.
- Accessibility: semantic landmarks, labeled form inputs, `aria-live` on the health banner
  status, focus-visible styles, keyboard-operable buttons (all native `<button>`), table
  headers `<th scope="col">`, and a light theme (default) with sufficient contrast.
- `docs/step6-testid-contract.md`: the exact `data-testid` values Step 7's Playwright suite
  will assert (pinned contract):
  `health-banner`, `health-status-ledger`, `health-status-forensics`, `health-retry`,
  `account-form`, `account-table`, `invariant-badge`, `transfer-form`, `chaos-trigger`,
  `chaos-result-duplicate`, `chaos-result-conflict`, `chaos-result-self`,
  `chaos-result-funds`, `replay-verify-button`, `replay-match`, `replay-shadow-hash`,
  `replay-live-hash`, `replay-wal-seq`, `benchmark-chart`, `benchmark-reference-legend`,
  `forensics-sample-button`, `forensics-json-input`, `forensics-summary`,
  `forensics-alerts-table`.

## Approved Parallel Execution Batches

Single-folder-first applies. Batches 2's tasks have disjoint file scopes, but per the
fleet rate-limit advisory (`projects-hub` FLEET RATE-LIMIT ADVISORY) they are executed
**serially, one coder at a time**, in this order; worktrees are created ONLY if two tasks
must genuinely overlap (they do not, unless the orchestrator decides otherwise at dispatch
time and records the reason here).

- **Batch 1 (sequential gate):** Task 1 (`coder`). Gate = the three verification commands
  exit 0. Nothing in Batch 2 starts before this gate passes.
- **Batch 2 (serialized, file-disjoint):** Task 2 → Task 3 → Task 4 → Task 5 (`coder` each).
  Each owns only the files listed above; `src/lib/*` and `src/app/layout.tsx` from Task 1
  are read-only to them. If a task needs a change in a Task 1 file, it STOPS and reports.
- **Batch 3 (sequential):** Task 6 (`fast-worker`), which re-runs all gates to green and
  composes the final page.

## Anti-fabrication rules (binding on every task)

1. No benchmark number appears in the UI unless it was read from
   `benchmarks/results.json` at runtime. Reference bands come only from the
   `baselines_reference` strings.
2. A backend is displayed `online` only after an observed 2xx `/health` response; otherwise
   `checking` or `offline`. No optimistic healthy states.
3. Chaos-vector expectations are labels of what SHOULD happen; the displayed result is
   always the real status code and real body.
4. The offline forensics snapshot is a real captured response, labeled as such.
5. No `TODO` stubs left in `src/`; no disabled lint rules to force the gate green.

## Gates (all must pass, exit 0)

```bash
cd apps/web
npm run lint          # zero errors AND zero warnings
npx tsc --noEmit      # zero type errors
npm run build         # Next 16 production build succeeds
```

Plus, after Batch 3, an orchestrator-run smoke: `npm run start` (or `npm run dev`) brings
the console up on port 3000; with both backends stopped the warm-up banner and offline
modes render; with the ledger + forensics services running locally, each panel returns
real data (ledger `invariant_ok` visible, replay `match: true`, benchmark chart shows the
committed numbers, forensics `flagged` > 0 on the sample stream).

## Validation checklist (for the validation subagent)

1. Task scopes are file-disjoint and the batch order has no hidden dependency.
2. API contracts match `services/ledger-rs/src/api.rs` / `services/forensics-py/app/main.py`
   exactly (routes, bodies, status codes, `idempotency_key` in the body).
3. Benchmark data sourcing is the committed `results.json` only, with reference bands from
   `baselines_reference`, and reference-vs-measured separation is explicit.
4. Offline/cold-start behavior is deterministic (exact polling parameters, no infinite
   loops, no fabricated healthy state).
5. Version pins are current and consistent (next 16.5.0 + react 19.3.1 + tailwindcss 4.3.5,
   Node >= 20.9.0 satisfied) and the scaffold step verifies CLI flags instead of assuming.
6. Gates are measurable and honest; no task may weaken lint/type rules to pass.
7. Every STEPS.md Step 6 requirement has an owning task and an acceptance criterion.
8. Nothing in the plan requires Docker or unavailable tooling.