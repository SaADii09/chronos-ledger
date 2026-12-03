# Repo-Local Multi-Agent OpenCode Configuration Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Create a repository-local, NVIDIA-only OpenCode multi-agent setup for ChronosLedger without modifying global OpenCode configuration.

**Architecture:** Put active agent models and NVIDIA-only provider limits in repo-local `opencode.json`; put subagent role instructions and permissions in `.opencode/agents/*.md`; provide a local NVIDIA-only model rotator; document orchestration in repo-root `AGENTS.md`.

**Tech Stack:** OpenCode V2 `opencode.json`, Markdown agent files, Node.js ESM script.

**Spec:** `docs/superpowers/specs/2026-12-03-repo-local-opencode-agents-design.md`

## Global Constraints

- NVIDIA provider key is exactly `nvidia`.
- Allowed model keys are exactly: `step-256k`, `step-1m`, `minimax-256k`, `laguna-256k`, `glm-flash-128k`, `glm-flash-256k`, `glm-flash-1m`, `ds-flash-256k`, `ds-flash-1m`, `vl-super-128k`, `lightning-256k`, `ultra-256k`, `glimmer-128k`.
- Active agent models:
  - `planner` → `nvidia/ultra-256k`
  - `coder` → `nvidia/ds-flash-256k`
  - `sweeper` → `nvidia/laguna-256k`
  - `fast-worker` → `nvidia/lightning-256k`
  - `vision-qa` → `nvidia/vl-super-128k`
  - default model → `nvidia/step-256k`
- Role chains and Global Safety Net are exactly as specified in the design document.
- Repository-local paths only; no global config changes.
- `.gitignore` must not be modified.

## Review Focus

- A non-NVIDIA provider reference accidentally enters `opencode.json` or `switch-model.mjs`; configuration must fail validation before it can run.
- A model key is spelled from a display name instead of the configured NVIDIA key; the file must reject unavailable keys.
- The primary agent cannot launch a specialized subagent because `build` lacks the `subagent` permission.
- The model rotator edits the global config instead of the repo-local config; script must resolve `opencode.json` beside the repository root.
- `AGENTS.md` tells the primary agent to do heavy work itself instead of delegating; orchestration must route all heavy work through subagents.

---

### Task 1: Create repo-local OpenCode NVIDIA-only configuration

**Files:**

- Create: `opencode.json`

**Interfaces:**

- Consumes: Approved NVIDIA model keys, active agent model mapping, NVIDIA provider policy.
- Produces: Valid repo-local OpenCode config with `model`, `default_agent`, `policies`, `providers.nvidia.models`, and `agents` entries.

- [ ] **Step 1: Write the repo-local `opencode.json`**

Create `opencode.json` with:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "model": "nvidia/step-256k",
  "default_agent": "build",
  "policies": [
    { "action": "provider.use", "resource": "*", "effect": "deny" },
    { "action": "provider.use", "resource": "nvidia", "effect": "allow" }
  ],
  "providers": {
    "nvidia": {
      "models": {
        "step-256k": { "limit": { "context": 262144, "output": 65536 } },
        "step-1m": { "limit": { "context": 1000000, "output": 131072 } },
        "ultra-256k": { "limit": { "context": 262144, "output": 32768 } },
        "ds-flash-256k": { "limit": { "context": 262144, "output": 65536 } },
        "glm-flash-256k": { "limit": { "context": 262144, "output": 65536 } },
        "minimax-256k": { "limit": { "context": 262144, "output": 65536 } },
        "laguna-256k": { "limit": { "context": 262144, "output": 16384 } },
        "glm-flash-1m": { "limit": { "context": 1000000, "output": 131072 } },
        "lightning-256k": { "limit": { "context": 262144, "output": 16384 } },
        "glm-flash-128k": { "limit": { "context": 131072, "output": 32768 } },
        "vl-super-128k": { "limit": { "context": 131072, "output": 8192 } }
      }
    }
  },
  "agents": {
    "build": {
      "permissions": [
        { "action": "subagent", "resource": "*", "effect": "deny" },
        { "action": "subagent", "resource": "planner", "effect": "allow" },
        { "action": "subagent", "resource": "sweeper", "effect": "allow" },
        { "action": "subagent", "resource": "coder", "effect": "allow" },
        { "action": "subagent", "resource": "fast-worker", "effect": "allow" },
        { "action": "subagent", "resource": "vision-qa", "effect": "allow" }
      ]
    },
    "planner": { "model": "nvidia/ultra-256k" },
    "coder": { "model": "nvidia/ds-flash-256k" },
    "sweeper": { "model": "nvidia/laguna-256k" },
    "fast-worker": { "model": "nvidia/lightning-256k" },
    "vision-qa": { "model": "nvidia/vl-super-128k" }
  }
}
```

- [ ] **Step 2: Verify JSON and NVIDIA-only model references**

Run:

```bash
node -e "const fs=require('fs'); const c=JSON.parse(fs.readFileSync('opencode.json','utf8')); const refs=[c.model,...Object.values(c.agents).filter(a=>a.model).map(a=>a.model)]; if(!refs.every(m=>m.startsWith('nvidia/'))) throw new Error('non-NVIDIA model: '+refs.join(',')); console.log(refs.join('\n'))"
```

Expected: prints `nvidia/step-256k` and the five NVIDIA subagent models with no error.

### Task 2: Create `planner`, `coder`, and `sweeper` agent definitions

**Files:**

- Create: `.opencode/agents/planner.md`
- Create: `.opencode/agents/coder.md`
- Create: `.opencode/agents/sweeper.md`

**Interfaces:**

- Consumes: Agent IDs and active models from `opencode.json`.
- Produces: OpenCode Markdown agents named `planner`, `coder`, and `sweeper` with subagent mode, permissions, and role-chain instructions.

- [ ] **Step 1: Create `.opencode/agents/planner.md`**

Frontmatter:

```yaml
---
name: planner
description: Architecture, root-cause debugging, dependency analysis, and task breakdown
mode: subagent
permissions:
  - { action: read, resource: "*", effect: allow }
  - { action: glob, resource: "*", effect: allow }
  - { action: grep, resource: "*", effect: allow }
  - { action: edit, resource: "*", effect: deny }
  - { action: shell, resource: "*", effect: deny }
  - { action: subagent, resource: "*", effect: deny }
---
```

Body must state planning role and NVIDIA-only chain: `nvidia/ultra-256k` → `nvidia/step-1m` → `nvidia/glm-flash-1m`, then Global Safety Net `nvidia/step-256k` → `nvidia/vl-super-128k` → `nvidia/lightning-256k`.

- [ ] **Step 2: Create `.opencode/agents/coder.md`**

Frontmatter:

```yaml
---
name: coder
description: Feature implementation, refactoring, and bug fixes from a plan
mode: subagent
permissions:
  - { action: read, resource: "*", effect: allow }
  - { action: glob, resource: "*", effect: allow }
  - { action: grep, resource: "*", effect: allow }
  - { action: edit, resource: "*", effect: allow }
  - { action: shell, resource: "*", effect: allow }
  - { action: subagent, resource: "*", effect: deny }
---
```

Body must state implementation role and NVIDIA-only chain: `nvidia/ds-flash-256k` → `nvidia/glm-flash-256k` → `nvidia/minimax-256k` → `nvidia/step-1m`, then Global Safety Net.

- [ ] **Step 3: Create `.opencode/agents/sweeper.md`**

Frontmatter:

```yaml
---
name: sweeper
description: Deep code reading, repository audits, dead-code discovery, and large-log analysis
mode: subagent
permissions:
  - { action: read, resource: "*", effect: allow }
  - { action: glob, resource: "*", effect: allow }
  - { action: grep, resource: "*", effect: allow }
  - { action: edit, resource: "*", effect: deny }
  - { action: shell, resource: "*", effect: deny }
  - { action: subagent, resource: "*", effect: deny }
---
```

Body must state read-only sweep role and NVIDIA-only chain: `nvidia/laguna-256k` → `nvidia/glm-flash-1m` → `nvidia/step-1m`, then Global Safety Net.

### Task 3: Create `fast-worker` and `vision-qa` agent definitions

**Files:**

- Create: `.opencode/agents/fast-worker.md`
- Create: `.opencode/agents/vision-qa.md`

**Interfaces:**

- Consumes: Agent IDs and active models from `opencode.json`.
- Produces: OpenCode Markdown agents named `fast-worker` and `vision-qa` with subagent mode, permissions, and role-chain instructions.

- [ ] **Step 1: Create `.opencode/agents/fast-worker.md`**

Frontmatter:

```yaml
---
name: fast-worker
description: Parallel micro-tasks, boilerplate, quick fixes, unit tests, lint, and typecheck recovery
mode: subagent
permissions:
  - { action: read, resource: "*", effect: allow }
  - { action: glob, resource: "*", effect: allow }
  - { action: grep, resource: "*", effect: allow }
  - { action: edit, resource: "*", effect: allow }
  - { action: shell, resource: "*", effect: allow }
  - { action: subagent, resource: "*", effect: deny }
---
```

Body must state fast isolated work role and NVIDIA-only chain: `nvidia/lightning-256k` → `nvidia/glm-flash-128k` → `nvidia/laguna-256k` → `nvidia/minimax-256k`, then Global Safety Net.

- [ ] **Step 2: Create `.opencode/agents/vision-qa.md`**

Frontmatter:

```yaml
---
name: vision-qa
description: UI verification, screenshot inspection, layout checks, and browser/test output review
mode: subagent
permissions:
  - { action: read, resource: "*", effect: allow }
  - { action: glob, resource: "*", effect: allow }
  - { action: grep, resource: "*", effect: allow }
  - { action: edit, resource: "*", effect: deny }
  - { action: shell, resource: "*", effect: allow }
  - { action: subagent, resource: "*", effect: deny }
---
```

Body must state visual verification role and NVIDIA-only chain: `nvidia/vl-super-128k` → `nvidia/step-256k` → `nvidia/minimax-256k`, then Global Safety Net.

### Task 4: Create NVIDIA-only local model rotator helper

**Files:**

- Create: `.opencode/switch-model.mjs`

**Interfaces:**

- Consumes: Repository-local `opencode.json` and approved role chains/Global Safety Net.
- Produces: CLI `show`, `next <agent>`, `set <agent> <provider/model>`, and `reset <agent>` commands that edit only repo-local `opencode.json`.

- [ ] **Step 1: Implement `.opencode/switch-model.mjs`**

Create an executable Node ESM script with:

- Repo-local config path computed from `import.meta.url`/current working directory, not the global OpenCode config.
- Hard-coded NVIDIA-only chains from the design document.
- Validation that every model starts with `nvidia/` and exists in the local `providers.nvidia.models` map.
- `next <agent>` moves through role chain then Global Safety Net.
- `set <agent> <provider/model>` validates and writes the selected model.
- `reset <agent>` writes the approved primary model.
- JSON output using 2-space indentation and a trailing newline.

- [ ] **Step 2: Verify the rotator can show and rotate models**

Run:

```bash
node .opencode/switch-model.mjs show
node .opencode/switch-model.mjs next planner
node .opencode/switch-model.mjs reset planner
```

Expected: show prints all agent models; `next planner` changes to `nvidia/step-1m`; `reset planner` changes back to `nvidia/ultra-256k`.

### Task 5: Create repository orchestration instructions

**Files:**

- Create or update: `AGENTS.md`

**Interfaces:**

- Consumes: Agent IDs, roles, permissions, chains, and repo verification commands.
- Produces: Root OpenCode instructions that force primary-agent delegation and autonomous verification.

- [ ] **Step 1: Create `AGENTS.md` with orchestration rules**

Include:

- Primary/build agent must not perform heavy multi-file work directly.
- Route planning to `planner`.
- Route deep reads to `sweeper`.
- Route implementation to `coder` or `fast-worker`.
- Route UI/browser verification to `vision-qa`.
- Parallel fan-out only with explicit non-overlapping file scopes.
- Verification commands must match existing repo files; current docs-only repo has no package scripts yet.
- Failure loop: localize errors, send to `planner`, `coder`, or `fast-worker`, re-run checks, stop only after all pass or 3 consecutive same-root-cause retries.
- Model failure rules for HTTP 429/502/503/504/404/timeout and use of `.opencode/switch-model.mjs`.

- [ ] **Step 2: Verify orchestration files and configuration together**

Run:

```bash
git status --short
node .opencode/switch-model.mjs show
node -e "const fs=require('fs'); JSON.parse(fs.readFileSync('opencode.json','utf8')); console.log('opencode.json valid')"
```

Expected: repo-local files are listed, active models print as NVIDIA-only, and config parsing succeeds.