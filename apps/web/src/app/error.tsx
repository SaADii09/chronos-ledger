/**
 * Route error boundary for the console page segment.
 *
 * Client component required by Next.js error boundaries. Catches uncaught
 * exceptions thrown while rendering this route's children and shows an
 * honest fallback — never claims a backend is healthy after a crash.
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
    <main className="mx-auto max-w-2xl px-4 py-12 text-center">
      <h2 className="text-lg font-semibold text-slate-900">
        Something went wrong rendering this page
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
        Clicking Try again re-renders this segment. If the error persists, the
        backend or a panel may be unavailable — check the HealthBanner status.
      </p>
    </main>
  );
}
