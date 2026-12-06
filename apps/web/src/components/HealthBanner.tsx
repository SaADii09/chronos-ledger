'use client';

import { StatusPill } from "@/components/ui/StatusPill";
import { useBackendHealth } from "@/hooks/useBackendHealth";

const HEADLINE = "Warming up free-tier Rust/Python engine (~30s)…";

export function HealthBanner() {
  const { ledger, forensics, bothOnline, retry } = useBackendHealth();
  const exhausted =
    ledger.state === "offline" || forensics.state === "offline";

  if (bothOnline) {
    return (
      <div
        data-testid="health-banner"
        data-health-ledger="online"
        data-health-forensics="online"
        role="status"
        aria-live="polite"
        className="flex flex-wrap items-center gap-x-3 gap-y-1 rounded-ledger border border-hairline bg-ok-quiet px-3 py-2 text-sm text-ok"
      >
        <span data-testid="health-status-ledger" data-state="online" className="sr-only">
          ledger: online
        </span>
        <StatusPill status="online" label="Ledger" />
        <span data-testid="health-status-forensics" data-state="online" className="sr-only">
          forensics: online
        </span>
        <StatusPill status="online" label="Forensics" />
        <span className="font-mono text-xs uppercase tracking-wider text-ink-muted">
          Both backends online
        </span>
      </div>
    );
  }

  return (
    <section
      data-testid="health-banner"
      role="status"
      aria-live="polite"
      className="mx-auto max-w-2xl rounded-ledger-lg border border-warn bg-warn-quiet p-4"
    >
      <h2 className="font-display text-base text-ink">{HEADLINE}</h2>

      <dl className="mt-3 space-y-2 text-sm">
        <div className="ledger-row flex items-center justify-between pb-2">
          <dt className="text-ink-muted">Ledger</dt>
          <dd className="flex items-center gap-2">
            <span data-testid="health-status-ledger" data-state={ledger.state} className="sr-only">
              ledger: {ledger.state}
            </span>
            <StatusPill status={ledger.state} label={ledger.state} />
            <span className="font-mono text-xs text-warn">
              {ledger.state === "offline" ? "OFFLINE" : `attempt ${ledger.attempts}`}
            </span>
          </dd>
        </div>
        <div className="flex items-center justify-between">
          <dt className="text-ink-muted">Forensics</dt>
          <dd className="flex items-center gap-2">
            <span data-testid="health-status-forensics" data-state={forensics.state} className="sr-only">
              forensics: {forensics.state}
            </span>
            <StatusPill status={forensics.state} label={forensics.state} />
            <span className="font-mono text-xs text-warn">
              {forensics.state === "offline" ? "OFFLINE" : `attempt ${forensics.attempts}`}
            </span>
          </dd>
        </div>
      </dl>

      {exhausted ? (
        <button
          data-testid="health-retry"
          onClick={retry}
          className="mt-4 inline-flex min-h-11 items-center gap-1.5 rounded-ledger border border-accent bg-accent px-4 py-2.5 text-sm font-medium text-canvas hover:border-accent-strong hover:bg-accent-strong"
          aria-label="Retry health check"
        >
          Retry
        </button>
      ) : null}
    </section>
  );
}
