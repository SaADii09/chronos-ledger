'use server';

/**
 * Server-only loader for committed benchmark ground truth.
 *
 * Reads `benchmarks/results.json` from the repo root (Next cwd = `apps/web`,
 * so resolve `../../benchmarks/results.json`), parses it, shape-checks it
 * against a local schema, and returns `{ok: true, data}` or
 * `{ok: false, reason}`. Never fabricates synthetic numbers.
 *
 * NOTE: this module imports `fs`/`path` and is server-only. It must NOT be
 * imported by client components ('use client'). Import it only from Server
 * Components or Route Handlers.
 *
 * Step 9 note: when deploying to Vercel, the committed
 * `benchmarks/results.json` lives outside `apps/web`, so the build output
 * will not trace it automatically. Add it via `outputFileTracingIncludes` in
 * `next.config.ts` (or serve it at a deploy path) before production builds
 * reference this loader.
 */

import fs from "fs";
import path from "path";
import type { BenchCell, BenchData } from "./types";

const RESULTS_PATH = path.resolve(process.cwd(), "../../benchmarks/results.json");

function isBenchCell(value: unknown): value is BenchCell {
  if (!value || typeof value !== "object") return false;
  const c = value as Record<string, unknown>;
  const num = (k: string): boolean => typeof c[k] === "number";
  return (
    typeof c.accounts === "number" &&
    num("concurrency") &&
    num("errors") &&
    num("p50_ms") &&
    num("p95_ms") &&
    num("p99_ms") &&
    num("runs") &&
    num("tps_mean") &&
    num("tps_median") &&
    num("tps_stdev") &&
    num("transfers") &&
    (c.batch_config === null ||
      (typeof c.batch_config === "object" && !Array.isArray(c.batch_config))) &&
    typeof c.db_backend_label === "string" &&
    typeof c.mode === "string" &&
    typeof c.workload === "string"
  );
}

function isBenchData(value: unknown): value is BenchData {
  if (!value || typeof value !== "object") return false;
  const d = value as Record<string, unknown>;
  if (typeof d.run_id !== "string") return false;
  if (typeof d.environment !== "object" || !d.environment) return false;
  if (!d.baselines_reference || typeof d.baselines_reference !== "object")
    return false;
  const br = d.baselines_reference as Record<string, unknown>;
  if (
    typeof br.source !== "string" ||
    typeof br.postgres_oltp_tps_range !== "string" ||
    typeof br.tigerbeetle_local_tps_range !== "string" ||
    typeof br.tigerbeetle_skew_multiplier !== "string"
  ) {
    return false;
  }
  if (!d.measured || typeof d.measured !== "object") return false;
  const measured = d.measured as Record<string, unknown>;

  // The two cell-array workloads are required and must be non-empty: the
  // chart's series come from them. (Earlier this guard required EVERY key
  // under `measured` to be a cell array, which rejected the real committed
  // file because `measured.wal_replay` is a summary object, not an array.)
  for (const key of ["uniform", "zipfian_skew"] as const) {
    const arr = measured[key];
    if (!Array.isArray(arr) || arr.length === 0) return false;
    for (const cell of arr) {
      if (!isBenchCell(cell)) return false;
    }
  }

  // `wal_replay` is a distinct summary shape; validate its essential fields
  // when present (tolerating extra keys, so future measured additions do not
  // invalidate the whole file).
  const wal = measured.wal_replay;
  if (wal !== undefined) {
    if (!wal || typeof wal !== "object" || Array.isArray(wal)) return false;
    const w = wal as Record<string, unknown>;
    if (typeof w.sha256_match !== "boolean") return false;
    if (typeof w.runs !== "number") return false;
    if (typeof w.transfers_per_run !== "number") return false;
    if (!Array.isArray(w.hashes) || w.hashes.length === 0) return false;
    if (!Array.isArray(w.replay_tps) || w.replay_tps.length === 0) return false;
  }

  return true;
}

export interface BenchOk {
  ok: true;
  data: BenchData;
}

export interface BenchFail {
  ok: false;
  reason: string;
}

export type BenchResult = BenchOk | BenchFail;

export async function loadBenchmarks(): Promise<BenchResult> {
  let raw: string;
  try {
    raw = fs.readFileSync(RESULTS_PATH, "utf8");
  } catch (err) {
    return { ok: false, reason: `read failed: ${err instanceof Error ? err.message : String(err)}` };
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch (err) {
    return { ok: false, reason: `parse failed: ${err instanceof Error ? err.message : String(err)}` };
  }

  if (!isBenchData(parsed)) {
    return { ok: false, reason: "shape check failed: committed results.json does not match expected schema" };
  }

  return { ok: true, data: parsed };
}
