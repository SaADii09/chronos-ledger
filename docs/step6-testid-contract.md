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
(commit `TBD-TESTID-COMMIT`) after the Step 6 end-to-end verification found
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

| Testid | File:line | Element |
|---|---|---|
| `account-form` | src/components/ledger/AccountForm.tsx:72 | `<form>` Create account |
| `health-banner` | src/components/HealthBanner.tsx:15 / :29 | Banner root (online strip and warm-up section; `data-health-*` states in the online variant) |
| `health-status-ledger` | src/components/HealthBanner.tsx:24 / :40 | `sr-only` ledger state span (`data-state`) |
| `health-status-forensics` | src/components/HealthBanner.tsx:27 / :49 | `sr-only` forensics state span (`data-state`) |
| `health-retry` | src/components/HealthBanner.tsx:~62 | Retry button (conditional — see above) |
| `chaos-result-duplicate` | src/components/ledger/ChaosTrigger.tsx:217 | Vector (a) result wrapper (`data-status-code`) |
| `chaos-result-conflict` | src/components/ledger/ChaosTrigger.tsx:217 | Vector (b) result wrapper |
| `chaos-result-self` | src/components/ledger/ChaosTrigger.tsx:217 | Vector (c) result wrapper |
| `chaos-result-funds` | src/components/ledger/ChaosTrigger.tsx:217 | Vector (d) result wrapper |
| `account-table` | src/components/ledger/AccountTable.tsx:60 | Error branch wrapper |
| `account-table` | src/components/ledger/AccountTable.tsx:78 | Success branch wrapper (same id, two branches) |
| `invariant-badge` | src/components/ledger/AccountTable.tsx:96 | Double-entry invariant pill |
| `transfer-form` | src/components/ledger/TransferForm.tsx:85 | `<form>` Submit transfer |
| `chaos-trigger` | src/components/ledger/ChaosTrigger.tsx:259 | `<section>` Chaos Trigger |
| `replay-verifier` | src/components/wal/ReplayVerifierPanel.tsx:43 | `<section>` Replay verifier |
| `replay-verify-button` | src/components/wal/ReplayVerifierPanel.tsx:52 | Verify replay button |
| `replay-match` | src/components/wal/ReplayVerifierPanel.tsx:69 | SHADOW == LIVE / MISMATCH verdict |
| `replay-shadow-hash` | src/components/wal/ReplayVerifierPanel.tsx:99 | Shadow hash value (`testid` prop at :99; `data-testid={testid}` attribute applied at :158) |
| `replay-live-hash` | src/components/wal/ReplayVerifierPanel.tsx:104 | Live hash value (`testid` prop at :104; `data-testid={testid}` attribute applied at :158) |
| `replay-wal-seq` | src/components/wal/ReplayVerifierPanel.tsx:111 | WAL sequence value (literal `data-testid="replay-wal-seq"`) |
| `state-hash-display` | src/components/wal/StateHashDisplay.tsx:45 | `<section>` State hash |
| `state-hash-refresh-button` | src/components/wal/StateHashDisplay.tsx:54 | Refresh state hash button |
| `state-hash-sha256` | src/components/wal/StateHashDisplay.tsx:72 | State hash value (`testid` prop at :72; `data-testid={testid}` attribute applied at :119) |
| `state-hash-wal-seq` | src/components/wal/StateHashDisplay.tsx:77 | WAL sequence value (`testid` prop at :77; `data-testid={testid}` attribute applied at :119) |
| `benchmark-chart` | src/components/benchmarks/BenchmarkChart.tsx:140 | `<section>` Benchmark chart |
| `benchmark-reference-legend` | src/components/benchmarks/BenchmarkChart.tsx:365 | Published reference legend |
| `forensics-panel` | src/components/forensics/ForensicsPanel.tsx:132 | `<section>` Forensics panel |
| `forensics-sample-button` | src/components/forensics/ForensicsPanel.tsx:164 | Analyze sample button |
| `forensics-json-input` | src/components/forensics/ForensicsPanel.tsx:178 | Custom batch textarea |
| `forensics-summary` | src/components/forensics/ForensicsPanel.tsx:230 | Summary stat cards grid |
| `forensics-alerts-table` | src/components/forensics/AlertTable.tsx:21 | `<table>` Flagged alerts |

Total: 22 unique testids across 23 render sites (`account-table` appears in both the error and success branches of `AccountTable.tsx`).

## Honesty note

The contract records what actually exists in the shipped UI. Step 7's Playwright
suite should assert against this document, not the plan's original proposed
list, because several proposed ids were never implemented and several real ids
were never proposed.
