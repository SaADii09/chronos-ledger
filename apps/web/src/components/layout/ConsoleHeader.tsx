/**
 * Console shell header — app title, section navigation, subtitle.
 *
 * Ownership: Step 6 Task 6. Presentational only: no business logic, no
 * backend calls, no fabricated status claims.
 */

const SECTIONS: { id: string; label: string; href: string }[] = [
  { id: "ledger", label: "Live Ledger & Chaos", href: "#ledger" },
  { id: "wal", label: "WAL Crash-Replay", href: "#wal" },
  { id: "benchmarks", label: "Benchmark Visualization", href: "#benchmarks" },
  { id: "forensics", label: "Anomaly Forensics", href: "#forensics" },
];

export function ConsoleHeader() {
  return (
    <header className="mx-auto max-w-6xl px-4 py-6 border-b border-slate-200 bg-white">
      <div className="flex flex-col md:flex-row md:items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold text-slate-900 tracking-tight">
            ChronosLedger Console
          </h1>
          <p className="mt-1 text-sm text-slate-500">
            Interactive dashboard for the ChronosLedger ledger, WAL
            crash-replay verifier, benchmark visualization, and anomaly
            forensics panels.
          </p>
        </div>

        <nav className="flex flex-wrap items-center justify-center gap-1">
          {SECTIONS.map((section) => (
            <a
              key={section.id}
              href={section.href}
              className="rounded-md border border-transparent px-3 py-1.5 text-xs font-medium text-slate-600 hover:bg-slate-50 hover:text-slate-900 focus:outline-none focus:ring-2 focus:ring-blue-500 focus:ring-offset-1"
            >
              {section.label}
            </a>
          ))}
        </nav>
      </div>
    </header>
  );
}
