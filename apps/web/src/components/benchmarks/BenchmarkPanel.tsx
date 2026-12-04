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
        className="rounded-md border border-red-200 bg-red-50 p-4"
        role="alert"
        aria-live="polite"
      >
        <h3 className="text-sm font-semibold text-red-900 uppercase tracking-wider mb-1">
          Benchmark data unavailable
        </h3>
        <p className="text-sm text-red-800 whitespace-pre-wrap">{result.reason}</p>
        <p className="mt-2 text-xs text-slate-500">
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
      className="rounded-lg border border-slate-200 bg-white p-5 shadow-sm"
      aria-label="Benchmark visualization"
    >
      <p className="mt-1 text-sm text-slate-500">
        Measured ChronosLedger TPS ({workload}) vs published PostgreSQL / TigerBeetle reference
        bands. Toggle workload and series below.
      </p>

      {/* Interactive shell: workload toggle + mode checkboxes. */}
      <div className="mt-4 flex flex-wrap items-center gap-4 border-b border-slate-200 pb-3">
        <fieldset className="flex items-center gap-2">
          <legend className="text-xs font-semibold text-slate-700">Workload</legend>
          {(["uniform", "zipfian_skew"] as Workload[]).map((w) => (
            <label key={w} className="inline-flex items-center gap-1.5 cursor-pointer select-none">
              <input
                type="radio"
                name="bench-workload"
                checked={workload === w}
                onChange={() => toggleWorkload(w)}
                className="rounded-slate border-slate-300 text-blue-600 focus:ring-blue-500"
              />
              {w === "uniform" ? "Uniform" : "Zipfian skew"}
            </label>
          ))}
        </fieldset>

        <fieldset className="flex items-center gap-2 ml-4">
          <legend className="text-xs font-semibold text-slate-700">Series</legend>
          {MODE_OPTIONS.map((m) => (
            <label key={m.value} className="inline-flex items-center gap-1.5 cursor-pointer select-none">
              <input
                type="checkbox"
                checked={modes.has(m.value)}
                onChange={() => toggleMode(m.value)}
                className="rounded-slate border-slate-300 text-blue-600 focus:ring-blue-500"
              />
              {m.label}
            </label>
          ))}
        </fieldset>

        {!hasCells && (
          <span className="ml-auto text-xs text-amber-700">
            No measured cells for workload “{workload}”.
          </span>
        )}
      </div>

      {/* Honest empty state: a workload with no cells. */}
      {!hasCells ? (
        <div className="mt-4 rounded-md border border-slate-200 bg-slate-50 p-4 text-sm text-slate-600">
          <p>No measured cells for workload “{workload}”.</p>
          <p className="mt-1 text-xs text-slate-500">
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
