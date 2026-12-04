/**
 * Section shell for the Benchmark Visualization panel.
 *
 * Ownership: Step 6 Task 4. Async Server Component: awaits the committed
 * benchmark loader and passes the result to the client panel/chart.
 * Handles {ok: false, reason} by rendering the honest reason (no fake chart).
 * Keeps the existing "Benchmark Visualization" heading.
 */
import { loadBenchmarks } from "@/lib/benchmarks";
import type { BenchResult } from "@/lib/benchmarks";
import { BenchmarkPanel } from "./BenchmarkPanel";

export async function BenchmarkSection() {
  const result: BenchResult = await loadBenchmarks();

  return (
    <div>
      <h2 className="text-lg font-semibold text-slate-900">
        Benchmark Visualization
      </h2>
      {!result.ok ? (
        <div
          className="mt-2 rounded-md border border-red-200 bg-red-50 p-4"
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
        </div>
      ) : (
        <BenchmarkPanel result={result} />
      )}
    </div>
  );
}
