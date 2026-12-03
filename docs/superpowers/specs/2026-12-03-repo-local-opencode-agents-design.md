# Repo-Local Multi-Agent OpenCode Configuration — Design

**Date:** 2026-12-03
**Project:** `chronos-ledger`
**Scope:** Repository-local OpenCode agent configuration only. Provider/agent setup does not modify global OpenCode configuration; a separate user-requested global `worktree.directory` rule sets new worktrees one level above the project root.

## Intent

Create a repository-local, NVIDIA-only multi-agent setup for ChronosLedger. The primary agent must delegate work to specialized subagents, fan out independent work in parallel, and run an autonomous verification loop against this repository.

## Current State

This repository is currently documentation-only. It contains planning docs (`SPEC.md`, `STEPS.md`, `PROGRESS.json`, etc.) but no package, Rust crates, Python services, or web app files yet. Planned stack from `SPEC.md` is Rust + Python FastAPI + Next.js/TypeScript.

The global OpenCode configuration exposes a provider keyed as `nvidia`. The exact configured NVIDIA model keys available are:

- `step-256k`
- `step-1m`
- `minimax-256k`
- `laguna-256k`
- `glm-flash-128k`
- `glm-flash-256k`
- `glm-flash-1m`
- `ds-flash-256k`
- `ds-flash-1m`
- `vl-super-128k`
- `lightning-256k`
- `ultra-256k`
- `glimmer-128k`

These requested names are **not configured under NVIDIA** and will not be bound: Kimi K3.1 Pro, Mistral Large 4, Nemotron 3.5 Bolt E4B.

## Constraints

- NVIDIA provider only.
- No global OpenCode config modification.
- Repo-local files only.
- Do not modify `.gitignore` without asking.
- The only global OpenCode change is the user-requested `worktree.directory: ".."` rule in `~/.config/opencode/opencode.jsonc`; it is not part of this repository’s tracked changes.
- OpenCode V2 schema accepts one active `model` per agent; it has no native agent model fallback array and no agent-level context cap field.
- OpenCode agent directory is `.opencode/agents/`, not `.opencode/agent/`.
- Model context caps belong under `providers.nvidia.models.<model-id>.limit.context`.

## Approved Agent Model Mapping

Primary agent:

- Default/primary agent: `build`
- Default model: `nvidia/step-256k`

Specialized subagents:

| Agent ID | Primary NVIDIA model | Approved NVIDIA-only role chain | Global safety net |
|---|---:|---|---|
| `planner` | `nvidia/ultra-256k` | `nvidia/ultra-256k` → `nvidia/step-1m` → `nvidia/glm-flash-1m` | `nvidia/step-256k` → `nvidia/vl-super-128k` → `nvidia/lightning-256k` |
| `coder` | `nvidia/ds-flash-256k` | `nvidia/ds-flash-256k` → `nvidia/glm-flash-256k` → `nvidia/minimax-256k` → `nvidia/step-1m` | same global safety net |
| `sweeper` | `nvidia/laguna-256k` | `nvidia/laguna-256k` → `nvidia/glm-flash-1m` → `nvidia/step-1m` | same global safety net |
| `fast-worker` | `nvidia/lightning-256k` | `nvidia/lightning-256k` → `nvidia/glm-flash-128k` → `nvidia/laguna-256k` → `nvidia/minimax-256k` | same global safety net |
| `vision-qa` | `nvidia/vl-super-128k` | `nvidia/vl-super-128k` → `nvidia/step-256k` → `nvidia/minimax-256k` | same global safety net |

## Architecture

Create a repo-local `opencode.json` that:

- Sets the default model to `nvidia/step-256k`.
- Sets `default_agent` to `build`.
- Defines each specialized subagent’s active single model.
- Preserves/declares NVIDIA model context and output limits locally.
- Uses policies to allow only the `nvidia` provider and deny all other providers.
- Gives the primary `build` agent permission to launch only the five specialized subagents.

Create `.opencode/agents/*.md` agent files that carry each subagent’s role, permissions, and full model-chain instructions in the Markdown body because OpenCode cannot natively rotate fallback models.

Create `.opencode/switch-model.mjs` as a NVIDIA-only model rotator. It will update only the repository-local `opencode.json`, validate that selected models exist under `providers.nvidia.models`, progress through an agent’s role chain, then the Global Safety Net.

Create or update repository-root `AGENTS.md` with orchestration rules:

- Delegate planning to `planner`.
- Delegate deep reads to `sweeper`.
- Fan out independent work to multiple `coder` or `fast-worker` subagents with non-overlapping file scopes.
- Use `vision-qa` for UI/screenshot/browser verification.
- Run this repository’s real checks and loop failures to the appropriate subagent.
- Switch NVIDIA models on health failures and continue.

## Files Created or Modified

- Create: `opencode.json`
- Create: `.opencode/agents/planner.md`
- Create: `.opencode/agents/coder.md`
- Create: `.opencode/agents/sweeper.md`
- Create: `.opencode/agents/fast-worker.md`
- Create: `.opencode/agents/vision-qa.md`
- Create: `.opencode/switch-model.mjs`
- Create or update: `AGENTS.md`
- Create: `docs/superpowers/specs/2026-12-03-repo-local-opencode-agents-design.md`
- Create: `docs/superpowers/plans/2026-12-03-repo-local-opencode-agents.md`

## Non-Goals

- Do not build the Rust, Python, or Next.js implementation in this task.
- Do not change global OpenCode configuration.
- Do not modify `.gitignore`.
- do not connect or configure MCP servers as part of this repo-local setup.