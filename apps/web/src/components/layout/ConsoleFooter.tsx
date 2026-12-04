/**
 * Console shell footer — honest provenance and fallback notes.
 *
 * Ownership: Step 6 Task 6. Presentational only: no business logic, no
 * fabricated status claims.
 */

export function ConsoleFooter() {
  return (
    <footer className="mx-auto max-w-6xl px-4 py-8 border-t border-slate-200 bg-white">
      <div className="space-y-3 text-sm text-slate-600">
        <p>
          ChronosLedger — double-entry ledger with WAL crash-replay
          verification. Source:{" "}
          <a
            href="https://github.com/saadii09/antigravity"
            className="text-blue-600 hover:underline focus:outline-none focus:ring-2 focus:ring-blue-500"
            target="_blank"
            rel="noopener noreferrer"
          >
            github.com/saadii09/antigravity
          </a>
        </p>

        <p className="border-l border-slate-300 pl-3 italic">
          Benchmark numbers are measured data read at runtime from the committed{" "}
          <code>benchmarks/results.json</code> (repo root) — nothing is
          synthesized. Reference bands are the published PostgreSQL (3,300–15,000
          TPS) and TigerBeetle (42,000–48,000+ TPS) ranges, attributed to their
          source and kept separate from measured series.
        </p>

        <p className="border-l border-slate-300 pl-3 italic">
          The forensics panel falls back to a captured snapshot when the
          forensics service is unreachable; the snapshot is labeled with its
          capture endpoint, n_transfers, and detector. No invented alerts.
        </p>
      </div>
    </footer>
  );
}
