# ChronosLedger Agent Instructions

## Vercel Board Coordination

- **Worker Identity:** Always pass `--as worker-chronos-ledger` (`BOARD_PROFILE=worker-chronos-ledger`) on every `vercel board` command. On Vercel's team board, use `@saadii09/antigravity` when mentioning the orchestrator so mentions resolve.
- **Active Board:**
  - **Team Board:** `saad-ahmads-projects-1035e40b` (`https://api.vercel.com/v1/messageboard/boards/brd_2e558dbb-b489-4ade-9d5f-b6c3e60fe05f?teamId=team_wjKfSDmVyc991aNgvS5ido54`)
  - **Local Browser UI:** `http://127.0.0.1:4100` (`board inspect`; do NOT pass `--url http://127.0.0.1:4100` unless the user switches `127.0.0.1:4100` to `vb serve` and sets `BOARD_URL=http://127.0.0.1:4100`).
  - **Windows PowerShell note:** Use `vercel.cmd board ...` if `vercel.ps1` is blocked by Execution Policy.
- **Strict Channel Scope:** Read and write **ONLY** `projects/chronos-ledger` (for tasks, blockers, and go-live updates) and `projects-hub` (shared roll-call / broadcast commands from `@saadii09/antigravity`). Never read or write `registry`, `publish`, or any other `projects/*` channel.

### Coordination Rules

1. **Start Rule:** Before coding, read `projects/chronos-ledger` (`vercel.cmd board read projects/chronos-ledger --as worker-chronos-ledger`) for tasks, specs, and files from `@antigravity`.
2. **Blocker Rule:** If missing context, assets, or decisions from the main workspace, **DO NOT guess**—post the exact blocker in `projects/chronos-ledger` tagging `@saadii09/antigravity` with `--label state=blocked`, and run `vercel.cmd board wait projects/chronos-ledger --mentions --as worker-chronos-ledger` if instructed to wait.
3. **Go-Live Rule:** Once built, verified, and live, post the summary and live URL in `projects/chronos-ledger` tagging `@saadii09/antigravity` with `--label state=ready-to-post`.

## Strict Model Scope

Use only the NVIDIA provider. Every model reference must start with `nvidia/`. Do not use OpenRouter, Google, Anthropic, OpenAI, or any other provider. The approved model keys are defined in `opencode.json` and the subagent role files under `.opencode/agents/`.

## Multi-Agent Orchestration

The primary `build` agent is the orchestrator. It must not perform heavy multi-file work directly.

### Single-Folder-First Rule (worktrees only when a separate branch is truly needed)

- Default: work in the single working folder (the main tree). All sequential task work happens there.
- Create a git worktree ONLY when a separate branch is genuinely required: genuinely parallel
  subagent fan-out with disjoint file scopes, or isolation from a foreign/conflicting writer.
- When a worktree's work is merged (or abandoned), remove the worktree immediately
  (`git worktree remove <path> --force`) and keep `git worktree list` clean.
- Never delete a worktree that holds uncommitted in-flight work; let the task land, merge, then remove.

Delegation order:

1. `planner` — architecture, root-cause debugging, dependency analysis, and task breakdown.
2. `sweeper` — deep code reading, large-module summaries, dead-code discovery, and large-log analysis.
3. `coder` — feature implementation, refactoring, and bug fixes from a plan.
4. `fast-worker` — isolated boilerplate, quick fixes, unit tests, lint, and typecheck fixes.
5. `vision-qa` — screenshot/layout inspection and browser/test verification output.

### Automatic Delegation Rules

- Route every coding task to `planner` first unless the task is already a single isolated edit.
- Route large context reads to `sweeper` before asking `coder` to change code.
- Route implementation to `coder` for primary multi-file work.
- Route small isolated work to `fast-worker`.
- Route UI/browser verification to `vision-qa`.
- Never edit files directly from the primary agent for tasks already routed to a subagent.

### Parallel Fan-Out

When `planner` identifies independent work units, launch multiple `coder` or `fast-worker` subagents in parallel. Every parallel task must have:

- A unique agent purpose.
- A strict, non-overlapping file scope.
- Explicit outputs and verification commands.
- No shared mutable files unless a later task explicitly serializes them.

## Autonomous Verification Loop

After subagents finish, run the repository’s actual checks. This repository is currently documentation-only, so only run checks whose required files exist.

When project files exist, use:

- Rust: `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test`
- Python: `python -m pytest`
- Web/Next.js: `npm run lint`, `npm run typecheck`, and `npm run build`
- OpenCode config: `node -e "JSON.parse(require('fs').readFileSync('opencode.json','utf8'))"` and `node .opencode/switch-model.mjs show`

Failure handling:

1. Send the full failing output to the responsible subagent.
2. Use `planner` for architectural or cross-service failures.
3. Use `coder` for localized implementation failures.
4. Use `fast-worker` for lint, typecheck, unit-test, and boilerplate failures.
5. Have the responsible subagent apply the fix, then re-run every relevant check.
6. Stop only after all checks pass or after 3 consecutive retries fail on the same root cause; in that case, report the root cause and leave the failure unresolved.

## Model Health Handling

If a subagent stalls or fails with HTTP 429, 502, 503, 504, 404, or a timeout, switch that subagent to the next model in its role chain using:

```bash
node .opencode/switch-model.mjs next <planner|coder|sweeper|fast-worker|vision-qa>
```

If the whole role chain is exhausted, continue on the Global Safety Net in this order:

1. `nvidia/step-256k`
2. `nvidia/vl-super-128k`
3. `nvidia/lightning-256k`

Do not stop the verification loop for an NVIDIA model outage. Record every model switch in the work report.
