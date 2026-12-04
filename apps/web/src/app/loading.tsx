/**
 * Loading UI for the console page segment.
 *
 * Shown while the route (including async sections such as BenchmarkSection)
 * is being server-rendered. A skeleton so the shell feels responsive before
 * content arrives.
 */
export default function Loading() {
  return (
    <main className="mx-auto max-w-6xl px-4 py-8 space-y-8">
      <header className="border-b border-slate-200 pb-4">
        <h1 className="text-xl font-bold text-slate-900 tracking-tight animate-pulse">
          ChronosLedger Console
        </h1>
        <p className="mt-1 text-sm text-slate-500 animate-pulse">
          Loading dashboard…
        </p>
      </header>

      <section id="ledger" className="space-y-3">
        <h2 className="text-lg font-semibold text-slate-900 animate-pulse">
          Live Ledger & Chaos Trigger
        </h2>
        <div className="h-24 rounded-lg border border-slate-200 bg-slate-100 animate-pulse" />
        <div className="h-24 rounded-lg border border-slate-200 bg-slate-100 animate-pulse" />
        <div className="h-32 rounded-lg border border-slate-200 bg-slate-100 animate-pulse" />
        <div className="h-24 rounded-lg border border-slate-200 bg-slate-100 animate-pulse" />
      </section>

      <section id="wal" className="space-y-3">
        <h2 className="text-lg font-semibold text-slate-900 animate-pulse">
          WAL Crash-Replay Verifier
        </h2>
        <div className="h-24 rounded-lg border border-slate-200 bg-slate-100 animate-pulse" />
        <div className="h-24 rounded-lg border border-slate-200 bg-slate-100 animate-pulse" />
      </section>

      <section id="benchmarks" className="space-y-3">
        <h2 className="text-lg font-semibold text-slate-900 animate-pulse">
          Benchmark Visualization
        </h2>
        <div className="h-64 rounded-lg border border-slate-200 bg-slate-100 animate-pulse" />
      </section>

      <section id="forensics" className="space-y-3">
        <h2 className="text-lg font-semibold text-slate-900 animate-pulse">
          Anomaly Forensics
        </h2>
        <div className="h-24 rounded-lg border border-slate-200 bg-slate-100 animate-pulse" />
        <div className="h-24 rounded-lg border border-slate-200 bg-slate-100 animate-pulse" />
      </section>
    </main>
  );
}
