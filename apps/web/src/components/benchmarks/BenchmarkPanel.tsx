"use client";

import { useCallback, useMemo, useState } from "react";
import type { BenchResult } from "@/lib/benchmarks";
import { BenchmarkChart } from "./BenchmarkChart";
import { parseRefBand } from "./chart-geometry";

type Workload = "uniform" | "zipfian_skew";

interface BenchmarkPanelProps {
  result: BenchResult;
}

const MODE_OPTIONS: { value: string; label: string }[] = [
  { value: "mode_a", label: "Mode A (naive row-lock)" },
  { value: "mode_b", label: "Mode B (single-transfer WAL)" },
  { value: "mode_c", label: "Mode C (group-commit WAL)" },
];

export function BenchmarkPanel({ result }: BenchmarkPanelProps) {
  const [workload, setWorkload] = useState<Workload>("uniform");
  const [modes, setModes] = useState<Set<string>>(new Set(MODE_OPTIONS.map((m) => m.value)));

  // Hooks must run unconditionally, before any early return.
  const refBands = useMemo(() => {
    if (!result.ok) return [];
    return [
      {
        key: "postgres",
        band: parseRefBand(result.data.baselines_reference.postgres_oltp_tps_range),
      },
      {
        key: "tigerbeetle",
        band: parseRefBand(result.data.baselines_reference.tigerbeetle_local_tps_range),
      },
    ];
  }, [result]);

  const toggleMode = useCallback(
    (value: string) => {
      setModes((prev) => {
        const next = new Set(prev);
        if (next.has(value)) next.delete(value);
        else next.add(value);
        return next;
      });
    },
    [],
  );

  const toggleWorkload = useCallback((next: Workload) => {
    setWorkload(next);
  }, []);

  // Honest degenerate case: loader failure → render the reason, no chart.
  if (!result.ok) {
    return (
      <section
        className="rounded-ledger border border-danger bg-danger-quiet p-4"
        role="alert"
        aria-live="polite"
      >
        <h3 className="font-mono text-xs font-semibold uppercase tracking-wider text-danger mb-1">
          Benchmark data unavailable
        </h3>
        <p className="text-sm text-ink whitespace-pre-wrap">{result.reason}</p>
        <p className="mt-2 text-xs text-ink-muted">
          No chart is rendered because the committed benchmark data could not be loaded.
          No synthetic numbers are substituted.
        </p>
      </section>
    );
  }

  const data = result.data;
  const cells = data.measured[workload] ?? [];
  const hasCells = cells.length > 0;

  const dbBackendLabel =
    typeof data.environment?.db_backend === "string" ? data.environment.db_backend : "unknown";

  return (
    <section
      className="rounded-ledger border border-hairline bg-surface p-5"
      aria-label="Benchmark visualization"
    >
      <p className="mt-1 text-sm text-ink-muted">
        Measured ChronosLedger TPS ({workload}) vs published PostgreSQL / TigerBeetle reference
        bands. Toggle workload and series below.
      </p>

      {/* Interactive shell: workload toggle + mode checkboxes. */}
      <div className="mt-4 flex flex-wrap items-center gap-4 border-b border-hairline pb-3">
        <fieldset className="flex items-center gap-2">
          <legend className="section-label">Workload</legend>
          {(["uniform", "zipfian_skew"] as Workload[]).map((w) => (
            <label key={w} className="inline-flex min-h-11 items-center gap-1.5 cursor-pointer select-none px-1 text-sm text-ink">
              <input
                type="radio"
                name="bench-workload"
                checked={workload === w}
                onChange={() => toggleWorkload(w)}
                className="accent-accent"
              />
              {w === "uniform" ? "Uniform" : "Zipfian skew"}
            </label>
          ))}
        </fieldset>

        <fieldset className="flex items-center gap-2 ml-4">
          <legend className="section-label">Series</legend>
          {MODE_OPTIONS.map((m) => (
            <label key={m.value} className="inline-flex min-h-11 items-center gap-1.5 cursor-pointer select-none px-1 text-sm text-ink">
              <input
                type="checkbox"
                checked={modes.has(m.value)}
                onChange={() => toggleMode(m.value)}
                className="accent-accent"
              />
              {m.label}
            </label>
          ))}
        </fieldset>

        {!hasCells && (
          <span className="ml-auto font-mono text-xs text-warn">
            No measured cells for workload “{workload}”.
          </span>
        )}
      </div>

      {/* Honest empty state: a workload with no cells. */}
      {!hasCells ? (
        <div className="mt-4 rounded-ledger border border-hairline bg-surface-sunken p-4 text-sm text-ink">
          <p>No measured cells for workload “{workload}”.</p>
          <p className="mt-1 text-xs text-ink-muted">
            Switch workload or series to view available data.
          </p>
        </div>
      ) : (
        <BenchmarkChart
          cells={cells}
          modes={modes}
          refBands={refBands}
          referenceSource={data.baselines_reference.source}
          runId={data.run_id}
          dbBackendLabel={dbBackendLabel}
          workloadLabel={workload === "uniform" ? "Uniform" : "Zipfian skew"}
        />
      )}
    </section>
  );
}
