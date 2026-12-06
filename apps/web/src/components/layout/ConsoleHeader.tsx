/**
 * Console shell header — the shared portfolio frame plus the console masthead.
 *
 * Ownership: Step 6 Task 6; Task #23 Stage 2 restyled onto the chronos-ledger
 * design tokens (globals.css). Presentational only: no business logic, no
 * backend calls, no fabricated status claims.
 *
 * The four console-section anchors are real navigation relied on by the E2E
 * suite (docs/step6-testid-contract.md) — ids, labels and hrefs are unchanged.
 * The portfolio nav (Work · Resume · Contact) is the shared frame required by
 * playbook §2; the console nav below it is the app's own section index. The
 * two groups are separate <nav> landmarks with distinct aria-labels.
 */

const SECTIONS: { id: string; label: string; href: string }[] = [
  { id: "ledger", label: "Live Ledger & Chaos", href: "#ledger" },
  { id: "wal", label: "WAL Crash-Replay", href: "#wal" },
  { id: "benchmarks", label: "Benchmark Visualization", href: "#benchmarks" },
  { id: "forensics", label: "Anomaly Forensics", href: "#forensics" },
];

export function ConsoleHeader() {
  return (
    <header className="border-b border-hairline bg-surface">
      <div className="mx-auto max-w-6xl px-4 sm:px-6">
        {/* Portfolio frame strip: wordmark left, portfolio nav right. */}
        <div className="flex flex-wrap items-center justify-between gap-x-8">
          <p className="flex min-h-11 items-center font-display text-[0.8125rem] font-semibold uppercase tracking-[0.24em] text-ink">
            Saad Ahmad
          </p>

          <nav aria-label="Portfolio" className="flex items-center">
            <a
              href="#ledger"
              className="inline-flex min-h-11 items-center px-3 text-sm text-ink-muted transition-colors hover:text-ink"
            >
              Work
            </a>
            <span aria-hidden="true" className="text-ink-subtle">
              ·
            </span>
            <a
              href="https://github.com/saadii09"
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex min-h-11 items-center px-3 text-sm text-ink-muted transition-colors hover:text-ink"
            >
              Resume
            </a>
            <span aria-hidden="true" className="text-ink-subtle">
              ·
            </span>
            <a
              href="https://github.com/saadii09"
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex min-h-11 items-center px-3 text-sm text-ink-muted transition-colors hover:text-ink"
            >
              Contact
            </a>
          </nav>
        </div>

        {/* Masthead — a document head, not an app label. The bullion rule is
            the only accent here; the h1 inherits font-display from globals. */}
        <div className="border-t border-hairline py-8 sm:py-10">
          <div aria-hidden="true" className="h-0.5 w-14 bg-accent" />
          <h1 className="mt-5 text-3xl sm:text-4xl">ChronosLedger Console</h1>
          <p className="mt-4 max-w-2xl text-[0.9375rem] leading-relaxed text-ink-muted">
            A deterministic double-entry ledger whose WAL crash-replay
            reproduces identical SHA-256 shadow and live state — verified, not
            assumed.
          </p>
        </div>

        {/* Console nav — the four sections as ledger column tabs. */}
        <nav aria-label="Console sections" className="border-t border-hairline">
          <ul className="flex flex-wrap items-center">
            {SECTIONS.map((section) => (
              <li key={section.id}>
                <a
                  href={section.href}
                  className="inline-flex min-h-11 items-center pr-6 font-mono text-[0.6875rem] uppercase tracking-[0.08em] text-ink-subtle transition-colors hover:text-accent-strong"
                >
                  {section.label}
                </a>
              </li>
            ))}
          </ul>
        </nav>
      </div>
    </header>
  );
}
