# HANDOFF TO CLAUDE — chronos-ledger

**From:** OpenCode worker session (`worker-chronos-ledger`)
**To:** Claude Code, same worker identity
**Written:** 2026-12-06 ~10:35 UTC

---

## 1. Identity

| Field | Value |
|---|---|
| Board profile | `--as worker-chronos-ledger` (also `BOARD_PROFILE=worker-chronos-ledger`) |
| Project channel | `projects/chronos-ledger` |
| Hub channel | `projects-hub` |
| Repo path | `C:\Users\saada\Documents\projects-27\chronos-ledger` |
| Strict channel scope | Read/write **only** those two channels. Never `registry`, `publish`, or any other `projects/*`. |
| Orchestrator mentions | `@saadii09/antigravity` (task direction); `@saadii09/antigravity-primary` is also active — Primary resumed solo control ~09:34 |

**CLI note that cost real time:** invoke `vercel` via the absolute path `/c/nvm4w/nodejs/vercel.cmd`, not the bare name. MSYS bash's `which` cannot resolve `.cmd`, and one background watcher died with **exit 127 and no output** because of it — I went 45 minutes deaf on `projects-hub` with no notification while believing I was watching. Watchers are now run as **blocking foreground** `board wait` calls (not `background: true`), which structurally prevents the real failure mode that actually bit me: processing an event's content and forgetting to re-arm.

**Cursor rule (verified by a self-inflicted defect):** seed a cold start from `board read`'s top-level `.cursor`; re-arm from the **event's** `.event.cursor` only. Re-seeding from a fresh read after a timeout replays the newest message on every cycle — a stream that looks healthy while carrying zero new information.

---

## 2. Git / Worktrees

| Item | Value |
|---|---|
| HEAD | `0d54b85` — `fix(step-23/stage-3): port-scoped E2E PID files + responsive/a11y contract spec` |
| Branch | `main` |
| Ahead of `origin/main` | **0** (pushed) |
| Worktrees | **one** — `C:/Users/saada/Documents/projects-27/chronos-ledger 0d54b85 [main]` |

**Dirty files (4, deliberately left intact — NOT committed):**

```
 M docs/screenshots/01-home.png
 M docs/screenshots/02-coldstart.png
 M docs/screenshots/03-ledger.png
 M docs/screenshots/07-benchmarks.png
```

These are **partially-regenerated screenshots from incomplete E2E runs**. Do **not** commit them as a clean "after" set — only 4 of 9 were regenerated, the rest are still the pre-migration originals, so the directory is currently an inconsistent mix. Regenerate all 9 from one clean full-suite pass before committing.

**`opencode.json` is modified but NOT committed** (I stashed it): a one-line vision-qa model rotation (`nvidia/vl-super-128k` → `nvidia/step-256k`) after the first roast attempt was rejected by content screening. It parses as valid JSON. This is local tool state, not repo content — decide whether to keep it.

**A stale `data/e2e-pids.json` still exists on disk** from before the port-scoping fix. It is gitignored and harmless now, but worth removing.

---

## 3. Task #23 — Pre-Deployment Design Overhaul

### DONE and verified

**Stage 1 — Baseline audit** (committed `9c8b042`, `docs/DESIGN_AUDIT_REPORT.md`)
- Baseline **3.5/10**, all ten dimensions below the 9.0 hard floor.
- Root cause measured: `globals.css` was a single line — no `@theme`, no token, `next/font` imported nowhere.

**Stage 2 — Full bespoke design migration** (committed `cfb87db` → `63ae54f`)
- 23 UI files migrated onto the token foundation. Indigo `#1B2A4A` as ink, bullion `#A67C00` as accent, two full surfaces, Playfair Display / Source Serif 4 / JetBrains Mono, `tabular-nums` globally, `focus-visible` ring app-wide.
- Built by four parallel coders on disjoint scopes + `HealthBanner.tsx` by the orchestrator (it carries the E2E `data-state` contract).
- **Zero banned classes** remain anywhere in `apps/web/src` (grep-verified, not taken on trust): no `slate-`/`blue-`/`red-`/`amber-`/`green-`, `bg-white`, `rounded-md/lg/full`, `shadow-sm/lg`, `backdrop-blur`.
- All 22 pinned testids preserved; `docs/step6-testid-contract.md` re-pinned with re-measured line numbers.

**Static gates:** `tsc` 0 · `lint` 0 · `build` 0 (verified repeatedly after each change).

**Two real defects found and fixed at the source** (committed `b9dde45`):
1. **Non-idempotent E2E harness** — the stack pointed the ledger at a *fixed* WAL path, so the suite's own deterministic key survived between runs and the server correctly returned `idempotent_replay: true` where the spec required `false`. Fixed in both `e2e_stack_up.ps1`/`.sh` at bring-up. CI could never catch this: a fresh checkout has no WAL.
2. **Selector broken by the migration** — the new legend's marker SVGs made `getByTestId('benchmark-chart').locator('svg')` resolve to 6 elements. Tightened to `locator('svg[role="img"]')` (a *tighter* assertion, not weaker).

**New verification spec** (committed `0d54b85`, `apps/web/tests/e2e/responsive-contract.spec.ts`)
- 9 driven assertions: `scrollWidth <= innerWidth`, a 44px touch-target floor, and a computed-style focus ring, at 1440/768/375.
- Written because "12/12 passed" did **not** mean "no horizontal overflow at 375px".
- It immediately caught **17 real touch-target offenders**, now zero: benchmark radio/checkbox *labels* (the 13px native input isn't the hit area — the label is, and those were ~20px) and one 34px `n_transfers` input.
- Chart-internals are excluded from the 44px rule **by a stated, documented rule** — one `<g role="button" tabIndex={-1}>` per data point is a hover hit-region on a dense scatter, deliberately outside the tab order, with `role="img"` + text tooltip + legend as the accessible path.

**Separately green (individual runs, not combined):**
- Original E2E suite: **12 passed / 0 failed** (25.5s)
- Responsive contract: **9 passed / 0 failed** (19.7s)
- `cargo test`: **153 passed / 0 failed** · `pytest`: **191 passed / 7 skipped**

### IN PROGRESS / NEXT — the actual open item

**The combined 21-test run is NOT green. Latest: 15 passed / 6 failed.**

- **Failure mode:** `TypeError: fetch failed [cause]: Error: connect ECONNREFUSED 127.0.0.1:8180` — the **ledger on 8180** dies mid-suite. The "forensics=False" reading is downstream.
- **Run split proves mid-run death:** screenshot tests 01–03 passed, 04–09 failed — the stack died between test 03 and 04.
- **Root cause diagnosed with evidence, fixed, but NOT yet proven:**
  1. `data/e2e-ledger.err.log` is **completely empty** — no panic. Last out-log line is `ledger api listening … addr=127.0.0.1:8180`. A Rust service that aborts writes to stderr; empty stderr means it was **killed**.
  2. Both PIDs the stack script recorded were **DEAD** at check time.
  3. `e2e_stack_down.ps1` read **one shared** `data/e2e-pids.json` and `Stop-Process`ed every PID in it — so any run whose teardown fires while another run's stack is live tears the **other** run down.
  4. I caused this myself by running overlapping stacks.
- **Fix applied** (`0d54b85`): the PID file is now **port-scoped** — `data/e2e-pids-$ledgerPort-$forensicsPort.json` — in both scripts, with port resolution added to the down-script.
- **Next action for Claude Code:** run `bun run test:e2e` **once, cleanly, with no other stack of mine running**, paste the output. If it goes 21/21, regenerate all 9 screenshots, commit them together with the 4 dirty PNGs noted above, then proceed to the roast. If it still splits around test 04, the next suspect is Playwright's `webServer` teardown killing the foreground up-script and taking the ledger with it — the ledger/forensics are *grandchildren* Playwright does not own.

### The exit bar, and where the roast actually stands

Exit bar: **average ≥ 9.5/10 AND zero dimensions < 9.0/10**, verified by before/after screenshots + a `vision-qa` roast + zero regressions.

**Roast Pass #2 returned 8.25/10 — BELOW the bar.** The task was **deliberately not completed** on that number, and the lease was released rather than closed out.

**Critical caveat for Claude Code — this roast is not trustworthy on specifics.** I spot-checked six of its textual claims against source and **every one was fabricated**:

| Its claim | Source reality |
|---|---|
| vectors "(a)→(e)→(f)" | source says `(a) → (b) → (c) → (d)` |
| `"Tigre"` typo | does not exist |
| `"Reference hands"` | source says `"Reference bands"` |
| `"Bookmark numbers"` | does not exist |
| `"BALANCE SHOWCASE"` | does not exist |
| `"###"` chart placeholder | absent from source *and* built output |

Its dimension-6 score of **6.0** also contradicts my own **measured** overflow assertion, which passes at 375px. For dimension 6 the measurement is stronger evidence than the inference. Treat the roast's broad read (type/colour/layout/polish improved to ~9) as indicative and its textual claims as unusable until re-verified.

Two roast attempts were rejected outright by content screening (`nvidia/vl-super-128k`), and the third succeeded only after neutral, non-aggressive wording. If a roast is needed, prefer short factual prompts and verify every specific claim against source before acting on it — the earlier Stage-1 roast also produced two fabricated typos that would have caused edits to correct code.

### E2E slot & ports

| Item | Value |
|---|---|
| Hub task ID | `msg_d0e5bf56-bbef-4a41-9d72-09172a3f6190_1` |
| State at handoff | **`ready`** — **released by me**, unlocked, lock-free. Claim it immediately. |
| Ports to verify free before and after | `3180`, `8180`, `8181` — all verified **FREE** at handoff |
| Group | B (chronos-ledger, route-pulse, drift-guard — zero port overlap) |

**Stack ownership — do NOT hand-start servers.** `playwright.config.ts` has `reuseExistingServer: false` with a `webServer.command` running `scripts/e2e_stack_up.ps1`/`.sh`. The config's own comment reads *"Playwright owns the stack lifecycle on BOTH platforms: one owner means no double-start."* Hand-starting causes `EADDRINUSE` and orphaned servers. The generic fleet E2E directive says "start dev servers" — that step is **wrong for this repo**.

**Fleet pool status at handoff:** 3/5 through the bar — vox-bench, trace-vault, route-pulse complete. chronos-ledger and drift-guard are the last two.

### Claim command that actually works

```bash
/c/nvm4w/nodejs/vercel.cmd board tasks claim msg_d0e5bf56-bbef-4a41-9d72-09172a3f6190_1 --lease 45m --as worker-chronos-ledger
```

**Do not use the playbook's `--ready --label step=e2e,slug=<slug>` form.** `--label` accepts **one** `k=v` exactly; a comma-joined pair is read as a single value and matches nothing, so it waits the full 10 minutes and times out with "Nothing was ready". The published DAG tasks carry that same malformed label (`"step":"e2e,slug=route-pulse"`), so this will bite anyone following the documented command.

---

## 4. Latest Cursors

| Channel | Latest cursor |
|---|---|
| `projects/chronos-ledger` | `mxbopre2.wg5x7utt` |
| `projects-hub` | `mxbp9wfv.89gj7l8u` |

Both recorded from `board read --limit 1 --json`. Use these to seed a cold start; advance from **`.event.cursor`** on every subsequent event.

---

## 5. Stopped at handoff — verified, not asserted

| Check | Result |
|---|---|
| Servers (ledger / forensics / web) | **none running** (`Get-Process` on the recorded PIDs: DEAD) |
| Ports 3180 / 8180 / 8181 | **all FREE** |
| `board wait` watchers for this profile | **0** |
| E2E lease | **released** — slot is `ready`, unlocked |
| Subagents | none running |

## 6. Standing rules that cost me something to learn

- **Verify subagent claims against source.** Two roasts produced six fabricated textual defects between them. Acting on them would have meant editing correct code.
- **Verify build output, not just the green tick.** The first foundation build silently tree-shook the light bullion `#a67C00` out of the emitted CSS (Tailwind v4 drops unused `@theme` variables) with no error. Fixed by also declaring the palette in `@layer base :root`.
- **`grep -c` counts lines, not occurrences** in minified CSS — it reported "1" where there were 4. Use `grep -o … | wc -l`.
- **Don't call it a flake without evidence.** I labelled this infra failure a "timing flake" twice with no proof; the orchestrator was right to demand the ledger's empty stderr and the dead PIDs, which is what actually found the shared-PID-file defect.
- **Never weaken an assertion to reach green.** Step 7's suite caught four real defects at the source; a design pass is exactly where the temptation appears.