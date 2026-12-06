# Step 6 `data-testid` contract

Pinned contract for Step 7's Playwright suite. Every `data-testid` listed below
was verified against the shipped source with `grep` at the recorded file:line.

## Verification method

Ran `rg "data-testid" apps/web/src` over the four panels (`ledger`, `wal`,
`benchmarks`, `forensics`) plus `HealthBanner.tsx`, and cross-checked each id
against the plan's proposed list. Two rules were applied:

1. **Remove any id that does not exist in the code.** (No fabrication.)
2. **Add any id that exists but was missing from the plan's proposed list.** (Accuracy over completeness.)

## Removed from the plan (not present in code)

*(None. The seven ids previously listed here — `health-banner`,
`health-status-ledger`, `health-status-forensics`, `health-retry`,
`chaos-result-duplicate`, `chaos-result-conflict`, `chaos-result-self`,
`chaos-result-funds` — were subsequently IMPLEMENTED as orchestrator glue
(commit `aebee30`) after the Step 6 end-to-end verification found
them missing. They now exist in code and appear in the pinned contract below;
Step 7's mandated assertions (duplicate replay, 409 conflict, cold-start
banner transitions) depend on them.)

## Conditional visibility (assert with care in Step 7)

| Testid | Renders when |
|---|---|
| `health-retry` | Only after a backend exhausts its 6 polling attempts (~47s) — not visible during warm-up or when both backends are online |
| `health-status-ledger` / `health-status-forensics` | Always (in both the online strip and the warm-up section); the `sr-only` span carries `data-state={checking\|online\|offline}` |
| `chaos-result-*` | Always (all four wrappers render from the first paint in `Queued` state; `data-status-code` is empty until the vector runs) |

## Added (exist in code, missing from the plan)

| Testid | File:line | Notes |
|---|---|---|
| `replay-verifier` | src/components/wal/ReplayVerifierPanel.tsx:43 | Wrap section of the replay panel |
| `state-hash-display` | src/components/wal/StateHashDisplay.tsx:45 | Wrap section of the state-hash panel |
| `state-hash-refresh-button` | src/components/wal/StateHashDisplay.tsx:54 | Refresh button |
| `state-hash-sha256` | src/components/wal/StateHashDisplay.tsx:72 | State hash value |
| `state-hash-wal-seq` | src/components/wal/StateHashDisplay.tsx:77 | WAL sequence value |
| `forensics-panel` | src/components/forensics/ForensicsPanel.tsx:132 | Wrap section of the forensics panel |

## Pinned contract (verified)

**Re-pinned 2026-12-06 after the Task #23 Stage 2 design migration.** Every line number below was
re-measured with `rg -n 'data-testid=' src` against the migrated tree. Several positions are
*unchanged* — the restyle edited classes in place rather than adding lines. The testid set itself is
byte-identical to the pre-migration contract: zero ids added, zero removed, zero renamed.

| Testid | File:line | Element |
|---|---|---|
| `account-form` | src/components/ledger/AccountForm.tsx:72 | `<form>` Create account |
| `health-banner` | src/components/HealthBanner.tsx:16 / :40 | Banner root (online strip and warm-up section; `data-health-*` states in the online variant) |
| `health-status-ledger` | src/components/HealthBanner.tsx:23 / :51 | `sr-only` ledger state span (`data-state`) |
| `health-status-forensics` | src/components/HealthBanner.tsx:27 / :63 | `sr-only` forensics state span (`data-state`) |
| `health-retry` | src/components/HealthBanner.tsx:76 | Retry button (conditional — see above) |
| `chaos-result-duplicate` | src/components/ledger/ChaosTrigger.tsx:224 | Vector (a) result wrapper (`data-status-code`) — rendered via `` data-testid={`chaos-result-${id}`} `` |
| `chaos-result-conflict` | src/components/ledger/ChaosTrigger.tsx:224 | Vector (b) result wrapper |
| `chaos-result-self` | src/components/ledger/ChaosTrigger.tsx:224 | Vector (c) result wrapper |
| `chaos-result-funds` | src/components/ledger/ChaosTrigger.tsx:224 | Vector (d) result wrapper |
| `account-table` | src/components/ledger/AccountTable.tsx:60 | Error branch wrapper |
| `account-table` | src/components/ledger/AccountTable.tsx:78 | Success branch wrapper (same id, two branches) |
| `invariant-badge` | src/components/ledger/AccountTable.tsx:96 | Double-entry invariant badge (de-pilled to a square ledger stamp; text `OK`/`VIOLATED`/`checking…` unchanged) |
| `transfer-form` | src/components/ledger/TransferForm.tsx:85 | `<form>` Submit transfer |
| `chaos-trigger` | src/components/ledger/ChaosTrigger.tsx:271 | `<section>` Chaos Trigger |
| `replay-verifier` | src/components/wal/ReplayVerifierPanel.tsx:43 | `<section>` Replay verifier |
| `replay-verify-button` | src/components/wal/ReplayVerifierPanel.tsx:52 | Verify replay button |
| `replay-match` | src/components/wal/ReplayVerifierPanel.tsx:70 | SHADOW == LIVE / MISMATCH verdict |
| `replay-shadow-hash` | src/components/wal/ReplayVerifierPanel.tsx | Shadow hash value — `data-testid={testid}` render site now at :167 |
| `replay-live-hash` | src/components/wal/ReplayVerifierPanel.tsx | Live hash value — same `data-testid={testid}` site at :167 |
| `replay-wal-seq` | src/components/wal/ReplayVerifierPanel.tsx:116 | WAL sequence value (literal `data-testid="replay-wal-seq"`) |
| `state-hash-display` | src/components/wal/StateHashDisplay.tsx:45 | `<section>` State hash |
| `state-hash-refresh-button` | src/components/wal/StateHashDisplay.tsx:54 | Refresh state hash button |
| `state-hash-sha256` | src/components/wal/StateHashDisplay.tsx | State hash value — `data-testid={testid}` render site now at :120 |
| `state-hash-wal-seq` | src/components/wal/StateHashDisplay.tsx | WAL sequence value — same `data-testid={testid}` site at :120 |
| `benchmark-chart` | src/components/benchmarks/BenchmarkChart.tsx:181 | `<section>` Benchmark chart |
| `benchmark-reference-legend` | src/components/benchmarks/BenchmarkChart.tsx:438 | Published reference legend |
| `forensics-panel` | src/components/forensics/ForensicsPanel.tsx:132 | `<section>` Forensics panel |
| `forensics-sample-button` | src/components/forensics/ForensicsPanel.tsx:164 | Analyze sample button |
| `forensics-json-input` | src/components/forensics/ForensicsPanel.tsx:178 | Custom batch textarea |
| `forensics-summary` | src/components/forensics/ForensicsPanel.tsx:241 | Summary stat cards grid |
| `forensics-alerts-table` | src/components/forensics/AlertTable.tsx:24 | `<table>` Flagged alerts — testid deliberately stays ON the `<table>`; the new `overflow-x-auto` wrapper is outside it |

Total: 22 unique testids across 23 render sites (`account-table` appears in both the error and success branches of `AccountTable.tsx`).

### Migration invariants that were verified, not assumed

Checked after the Stage 2 restyle, because a design pass is exactly where these get dropped:

- **Zero testids added, removed or renamed** — verified by comparing this census against the
  pre-migration contract, not by trusting the four component agents' reports.
- **`chaos-result-*` are template-literal ids.** A literal grep for `"chaos-result-duplicate"` finds
  nothing and must not be read as a missing id; the code renders
  `` data-testid={`chaos-result-${id}`} `` at `ChaosTrigger.tsx:224`.
- **`replay-shadow-hash` / `replay-live-hash` and `state-hash-sha256` / `state-hash-wal-seq` are
  prop-driven**, each pair sharing one `data-testid={testid}` render site.
- **Receipt `<pre>` nodes are contract-adjacent and were protected.** `AccountForm.tsx:165` and
  `TransferForm.tsx:204` render `{response}` inside `<pre className="text-xs text-info break-all
  whitespace-pre-wrap">`. `chronos.spec.ts` asserts
  `/"transfer_id":\s*"([0-9a-f]{64})"/` against that node's `textContent()`. Only the colour class
  changed across the migration (`text-blue-800` → `text-info`); the element, its binding, and the
  whitespace-handling classes are byte-identical, so the whitespace-tolerant regex is unaffected.
- **`forensics-alerts-table` gained a scroll wrapper, not a moved testid.** The Stage 2 fix for
  horizontal overflow at 375px wrapped the table in `<div className="w-full max-w-full overflow-x-auto">`
  with `min-w-[540px]` on the table itself; the testid stays on the `<table>` per this contract.

## Honesty note

The contract records what actually exists in the shipped UI. Step 7's Playwright
suite should assert against this document, not the plan's original proposed
list, because several proposed ids were never implemented and several real ids
were never proposed.
