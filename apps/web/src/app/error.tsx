/**
 * Route error boundary for the console page segment.
 *
 * Client component required by Next.js error boundaries. Catches uncaught
 * exceptions thrown while rendering this route's children and shows an
 * honest fallback — never claims a backend is healthy after a crash.
 *
 * Task #23 Stage 2: styled as a first-class ledger-terminal fault state.
 * Plain language first, next steps listed, and the raw error kept behind a
 * <details> disclosure instead of dumped as a <pre> wall. The retry control
 * is ≥44px tall.
 *
 * @see https://nextjs.org/docs/app/building-your-application/routing/error-handling
 */
'use client';

interface ErrorPageProps {
  error: Error & { digest?: string };
  retry: () => void;
}

export default function ErrorPage({ error, retry }: ErrorPageProps) {
  const message =
    error instanceof Error ? error.message : String(error ?? "Unknown error");

  return (
    <main className="mx-auto max-w-2xl px-4 py-12">
      <section className="rounded-ledger border border-hairline bg-surface p-6">
        <p className="section-label text-danger">Ledger terminal — render fault</p>
        <h2 className="mt-2 text-lg font-semibold text-ink">
          Something went wrong rendering this page
        </h2>
        <p className="mt-2 text-sm text-ink-muted">
          The console hit an unexpected error and could not finish rendering
          this section. This is a display fault in the interface — it did not
          submit or alter any ledger data.
        </p>
        <ol className="mt-3 list-decimal space-y-1 pl-5 text-sm text-ink-muted">
          <li>Use “Try again” below — it re-renders this segment.</li>
          <li>
            If the error persists, the backend or a panel may be unavailable —
            check the HealthBanner status once the page recovers.
          </li>
          <li>When reporting the fault, include the digest from “Raw error” below.</li>
        </ol>
        <button
          onClick={retry}
          className="mt-5 inline-flex min-h-11 items-center justify-center gap-1.5 rounded-ledger border border-accent bg-accent px-4 py-2 text-sm font-medium text-canvas hover:border-accent-strong hover:bg-accent-strong"
        >
          Try again
        </button>
        <details className="ledger-rule mt-5 pt-3">
          <summary className="cursor-pointer font-mono text-xs uppercase tracking-wider text-ink-subtle">
            Raw error
          </summary>
          <pre className="mt-2 overflow-x-auto whitespace-pre-wrap break-words font-mono text-xs leading-relaxed text-ink-subtle">
            {message}
            {error.digest ? `\n\ndigest: ${error.digest}` : ""}
          </pre>
        </details>
      </section>
    </main>
  );
}
