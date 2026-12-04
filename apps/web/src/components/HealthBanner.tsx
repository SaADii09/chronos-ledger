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
        className="flex items-center gap-2 px-3 py-1.5 bg-green-50 border border-green-200 rounded-md text-sm text-green-800"
      >
        <span data-testid="health-status-ledger" data-state="online" className="sr-only">
          ledger: online
        </span>
        <StatusPill status="online" label="Ledger" />
        <span data-testid="health-status-forensics" data-state="online" className="sr-only">
          forensics: online
        </span>
        <StatusPill status="online" label="Forensics" />
        <span>Both backends online</span>
      </div>
    );
  }

  return (
    <section
      data-testid="health-banner"
      role="status"
      aria-live="polite"
      className="mx-auto max-w-2xl rounded-lg border border-amber-200 bg-amber-50 p-4"
    >
      <h2 className="text-sm font-semibold text-amber-900">{HEADLINE}</h2>

      <dl className="mt-2 space-y-1.5 text-sm">
        <div className="flex items-center justify-between">
          <dt className="text-amber-700">Ledger</dt>
          <dd className="flex items-center gap-2">
            <span data-testid="health-status-ledger" data-state={ledger.state} className="sr-only">
              ledger: {ledger.state}
            </span>
            <StatusPill status={ledger.state} label={ledger.state} />
            <span className="text-amber-600">
              {ledger.state === "offline" ? "OFFLINE" : `attempt ${ledger.attempts}`}
            </span>
          </dd>
        </div>
        <div className="flex items-center justify-between">
          <dt className="text-amber-700">Forensics</dt>
          <dd className="flex items-center gap-2">
            <span data-testid="health-status-forensics" data-state={forensics.state} className="sr-only">
              forensics: {forensics.state}
            </span>
            <StatusPill status={forensics.state} label={forensics.state} />
            <span className="text-amber-600">
              {forensics.state === "offline" ? "OFFLINE" : `attempt ${forensics.attempts}`}
            </span>
          </dd>
        </div>
      </dl>

      {exhausted ? (
        <button
          data-testid="health-retry"
          onClick={retry}
          className="mt-3 inline-flex items-center gap-1.5 rounded-md border border-amber-300 bg-white px-3 py-1.5 text-sm font-medium text-amber-800 shadow-sm hover:bg-amber-50"
          aria-label="Retry health check"
        >
          Retry
        </button>
      ) : null}
    </section>
  );
}
