/**
 * Console shell footer — the shared portfolio frame plus honest provenance.
 *
 * Ownership: Step 6 Task 6; Task #23 Stage 2 restyled onto the chronos-ledger
 * design tokens (globals.css). Presentational only: no business logic, no
 * fabricated status claims.
 *
 * The two provenance paragraphs are anti-fabrication statements: their wording
 * is preserved verbatim and must survive future restyles unchanged.
 */

export function ConsoleFooter() {
  return (
    <footer className="border-t border-hairline bg-surface">
      <div className="mx-auto max-w-6xl px-4 py-10 sm:px-6 sm:py-12">
        {/* Portfolio frame: repo name, what it proves, where it lives. */}
        <div className="flex flex-col justify-between gap-2 sm:flex-row sm:items-end sm:gap-8">
          <div>
            <p className="font-display text-[0.8125rem] font-semibold uppercase tracking-[0.24em] text-ink">
              Saad Ahmad
            </p>
            <p className="mt-3 max-w-xl text-sm leading-relaxed text-ink">
              ChronosLedger — a deterministic double-entry ledger whose WAL
              crash-replay reproduces identical SHA-256 shadow and live state.
            </p>
          </div>
          <a
            href="https://github.com/saadii09/antigravity"
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex min-h-11 items-center self-start font-mono text-xs text-ink-muted transition-colors hover:text-accent-strong sm:self-auto"
          >
            github.com/saadii09/antigravity
          </a>
        </div>

        {/* Provenance — verbatim. Annotation rule on the left, as in a ledger. */}
        <div className="ledger-rule mt-10 pt-6">
          <p className="section-label">Provenance</p>
          <div className="mt-4 space-y-4 text-sm leading-relaxed text-ink-muted">
            <p className="border-l-2 border-hairline-strong pl-4 italic">
              Benchmark numbers are measured data read at runtime from the
              committed <code>benchmarks/results.json</code> (repo root) —
              nothing is synthesized. Reference bands are the published
              PostgreSQL (3,300–15,000 TPS) and TigerBeetle (42,000–48,000+ TPS)
              ranges, attributed to their source and kept separate from measured
              series.
            </p>

            <p className="border-l-2 border-hairline-strong pl-4 italic">
              The forensics panel falls back to a captured snapshot when the
              forensics service is unreachable; the snapshot is labeled with its
              capture endpoint, n_transfers, and detector. No invented alerts.
            </p>
          </div>
        </div>
      </div>
    </footer>
  );
}
