/**
 * Loading UI for the console page segment.
 *
 * Shown while the route (including async sections such as BenchmarkSection)
 * is being server-rendered. A skeleton so the shell feels responsive before
 * content arrives. Styled as the ledger terminal warming up: hairline
 * skeletons on sunken paper and a quiet mono status line — no spinners.
 */
export default function Loading() {
  return (
    <main className="mx-auto max-w-6xl px-4 py-8 space-y-8">
      <header className="border-b border-hairline pb-4">
        <h1 className="text-xl font-bold text-ink tracking-tight">
          ChronosLedger Console
        </h1>
        <p className="mt-1 font-mono text-xs uppercase tracking-widest text-ink-subtle animate-pulse">
          Loading ledger console…
        </p>
      </header>

      <section id="ledger" className="space-y-3">
        <h2 className="text-lg font-semibold text-ink">
          Live Ledger &amp; Chaos Trigger
        </h2>
        <div className="h-24 rounded-ledger border border-hairline bg-surface-sunken animate-pulse" />
        <div className="h-24 rounded-ledger border border-hairline bg-surface-sunken animate-pulse" />
        <div className="h-32 rounded-ledger border border-hairline bg-surface-sunken animate-pulse" />
        <div className="h-24 rounded-ledger border border-hairline bg-surface-sunken animate-pulse" />
      </section>

      <section id="wal" className="space-y-3">
        <h2 className="text-lg font-semibold text-ink">
          WAL Crash-Replay Verifier
        </h2>
        <div className="h-24 rounded-ledger border border-hairline bg-surface-sunken animate-pulse" />
        <div className="h-24 rounded-ledger border border-hairline bg-surface-sunken animate-pulse" />
      </section>

      <section id="benchmarks" className="space-y-3">
        <h2 className="text-lg font-semibold text-ink">
          Benchmark Visualization
        </h2>
        <div className="h-64 rounded-ledger border border-hairline bg-surface-sunken animate-pulse" />
      </section>

      <section id="forensics" className="space-y-3">
        <h2 className="text-lg font-semibold text-ink">
          Anomaly Forensics
        </h2>
        <div className="h-24 rounded-ledger border border-hairline bg-surface-sunken animate-pulse" />
        <div className="h-24 rounded-ledger border border-hairline bg-surface-sunken animate-pulse" />
      </section>
    </main>
  );
}
