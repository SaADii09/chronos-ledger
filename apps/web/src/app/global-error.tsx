/**
 * Global error boundary for the root layout segment.
 *
 * Client component required by Next.js error boundaries. Because this replaces
 * the root layout/template when active, it must define its own <html> and
 * <body> tags (Next.js requirement for global-error).
 *
 * Shows an honest fallback — never claims a backend is healthy after a crash.
 *
 * @see https://nextjs.org/docs/app/building-your-application/routing/error-handling#global-errors
 */
'use client';

interface GlobalErrorProps {
  error: Error & { digest?: string };
  retry: () => void;
}

export default function GlobalError({ error, retry }: GlobalErrorProps) {
  const message =
    error instanceof Error ? error.message : String(error ?? "Unknown error");

  return (
    <html lang="en">
      <body className="px-4 py-12 text-center">
        <h2 className="text-lg font-semibold text-slate-900">
          Something went wrong in the console
        </h2>
        <p className="mt-2 text-sm text-slate-500">
          {message}
          {error.digest ? ` (${error.digest})` : ""}
        </p>
        <button
          onClick={retry}
          className="mt-4 inline-flex items-center justify-center gap-1.5 rounded-md border border-transparent bg-blue-600 px-4 py-2 text-sm font-medium text-white shadow-sm hover:bg-blue-700 focus:outline-none focus:ring-2 focus:ring-offset-2 focus:ring-blue-500"
        >
          Try again
        </button>
        <p className="mt-4 text-xs text-slate-400">
          Clicking Try again attempts to re-render the app. If the error
          persists, a backend or panel may be unavailable — check the
          HealthBanner status once the page recovers.
        </p>
      </body>
    </html>
  );
}
