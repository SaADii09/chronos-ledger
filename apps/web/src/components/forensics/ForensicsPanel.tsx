"use client";

import { useCallback, useState } from "react";
import { analyzeSample, analyzeBatch } from "@/lib/api";
import { NEXT_PUBLIC_FORENSICS_URL } from "@/lib/config";
import { AnalysisResponse } from "@/lib/types";
import { AlertTable } from "./AlertTable";

const SAMPLE_MIN = 0;
const SAMPLE_MAX = 5000;
const SAMPLE_DEFAULT = 200;
const FALLBACK_URL = "/forensics-sample-fallback.json";

interface CaptureInfo {
  endpoint: string;
  n_transfers: number;
  detector: string;
  note: string;
}

interface ForensicsResult {
  data: AnalysisResponse;
  offline: boolean;
  captured?: CaptureInfo;
}

interface PanelError {
  message: string;
  status?: number | null;
}

export function ForensicsPanel() {
  const [nTransfers, setNTransfers] = useState(SAMPLE_DEFAULT);
  const [jsonInput, setJsonInput] = useState("");
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState<ForensicsResult | null>(null);
  const [error, setError] = useState<PanelError | null>(null);

  async function loadFallback(): Promise<{ captured: CaptureInfo; response: AnalysisResponse } | null> {
    if (typeof window === "undefined") return null;
    try {
      const res = await fetch(FALLBACK_URL);
      if (!res.ok) return null;
      return (await res.json()) as { captured: CaptureInfo; response: AnalysisResponse };
    } catch {
      return null;
    }
  }

  const handleAnalyzeSample = useCallback(async (): Promise<void> => {
    setRunning(true);
    setResult(null);
    setError(null);
    try {
      if (
        Number.isNaN(nTransfers) ||
        nTransfers < SAMPLE_MIN ||
        nTransfers > SAMPLE_MAX
      ) {
        setError({
          message: `n_transfers must be between ${SAMPLE_MIN} and ${SAMPLE_MAX} (got ${nTransfers}). Rejected client-side before reaching the service.`,
        });
        setRunning(false);
        return;
      }

      const res = await analyzeSample(NEXT_PUBLIC_FORENSICS_URL, nTransfers);
      if (res.ok) {
        setResult({ data: res.data, offline: false });
      } else {
        const fallback = await loadFallback();
        if (fallback) {
          setResult({ data: fallback.response, offline: true, captured: fallback.captured });
        } else {
          setError({ message: res.message, status: res.status });
        }
      }
    } catch (err) {
      setError({ message: err instanceof Error ? err.message : String(err) });
    } finally {
      setRunning(false);
    }
  }, [nTransfers]);

  function isBatchBody(value: unknown): value is { transfers: unknown[] } {
    return (
      typeof value === "object" &&
      value !== null &&
      Array.isArray((value as { transfers: unknown }).transfers)
    );
  }

  const handleAnalyzeBatch = useCallback(async (): Promise<void> => {
    setRunning(true);
    setResult(null);
    setError(null);
    try {
      let parsed: unknown;
      try {
        parsed = JSON.parse(jsonInput || "{}");
      } catch (err) {
        setError({
          message: `Invalid JSON: ${err instanceof Error ? err.message : String(err)}`,
        });
        setRunning(false);
        return;
      }

      if (!isBatchBody(parsed)) {
        setError({
          message: "Request body must be a JSON object with a `transfers` array.",
        });
        setRunning(false);
        return;
      }

      const res = await analyzeBatch(NEXT_PUBLIC_FORENSICS_URL, parsed.transfers);
      if (res.ok) {
        setResult({ data: res.data, offline: false });
      } else {
        setError({ message: res.message, status: res.status });
      }
    } catch (err) {
      setError({ message: err instanceof Error ? err.message : String(err) });
    } finally {
      setRunning(false);
    }
  }, [jsonInput]);

  return (
    <section
      data-testid="forensics-panel"
      aria-label="Anomaly forensics"
      className="rounded-ledger-lg border border-hairline bg-surface p-5 space-y-5"
    >
      <h3 className="font-display text-base text-ink">
        Analyze transfers
      </h3>
      <p className="text-xs text-ink-muted">
        Sends a sample stream or a custom batch to the forensics service
        ({NEXT_PUBLIC_FORENSICS_URL}) and inspects the real risk scores and
        reasons.
      </p>

      {/* --- Sample analyzer --- */}
      <div className="space-y-3">
        <h4 className="section-label">Sample stream</h4>
        <div className="flex flex-wrap items-center gap-3">
          <label className="font-mono text-xs text-ink-muted">
            n_transfers (0&hellip;5000)
          </label>
          <input
            type="number"
            min={SAMPLE_MIN}
            max={SAMPLE_MAX}
            value={nTransfers}
            onChange={(e) => {
              const v = Number(e.target.value);
              setNTransfers(Number.isNaN(v) ? nTransfers : v);
            }}
            className="w-24 min-h-11 rounded-ledger border border-hairline-strong bg-surface px-2 py-2 font-mono text-xs text-ink focus:border-accent"
          />
          <button
            data-testid="forensics-sample-button"
            onClick={handleAnalyzeSample}
            disabled={running}
            className="inline-flex min-h-11 items-center justify-center gap-1.5 rounded-ledger border border-accent bg-accent px-4 py-2.5 text-sm font-medium text-canvas hover:border-accent-strong hover:bg-accent-strong disabled:cursor-not-allowed disabled:opacity-60"
          >
            {running ? "Analyzing…" : "Analyze sample"}
          </button>
        </div>
      </div>

      {/* --- Custom batch analyzer --- */}
      <div className="space-y-3 border-t border-hairline pt-3">
        <h4 className="section-label">Custom batch</h4>
        <textarea
          data-testid="forensics-json-input"
          value={jsonInput}
          onChange={(e) => setJsonInput(e.target.value)}
          placeholder='{ "transfers": [ { "transfer_id": "t-1", "debit_account_id": "acc-a", "credit_account_id": "acc-b", "amount_minor": 51000, "currency": "USD", "timestamp": "2026-12-04T01:00:00Z" } ] }'
          className="w-full rounded-ledger border border-hairline-strong bg-surface px-3 py-2 font-mono text-xs text-ink focus:border-accent"
          rows={6}
        />
        <button
          onClick={handleAnalyzeBatch}
          disabled={running}
          className="inline-flex min-h-11 items-center justify-center gap-1.5 rounded-ledger border border-ink bg-ink px-4 py-2.5 text-sm font-medium text-canvas hover:border-ink-muted hover:bg-ink-muted disabled:cursor-not-allowed disabled:opacity-60"
        >
          {running ? "Analyzing…" : "Analyze batch"}
        </button>
        <p className="text-xs text-ink-muted">
          Parsed client-side and POSTed as {`{ transfers: [...] }`}. Invalid
          JSON or a schema-invalid transfer shows the real error.
        </p>
      </div>

      {/* --- Error --- */}
      {error && (
        <div
          className="rounded-ledger border border-danger bg-danger-quiet p-3"
          role="alert"
          aria-live="polite"
        >
          <h4 className="mb-1 font-mono text-xs font-semibold uppercase tracking-wider text-danger">
            Analysis failed
          </h4>
          <p className="mb-1 text-xs text-danger">
            {error.status !== null ? `HTTP ${error.status}` : "Request error"}
          </p>
          <pre className="break-all whitespace-pre-wrap text-xs text-danger">
            {error.message}
          </pre>
        </div>
      )}

      {/* --- Result --- */}
      {result && (
        <section className="mt-2 space-y-4">
          {result.offline && result.captured && (
            /* OFFLINE is a first-class provenance screen, not an error:
               quiet sunken surface, labelled capture metadata. */
            <div className="rounded-ledger border border-hairline bg-surface-sunken p-4">
              <p className="font-mono text-xs font-semibold tracking-wider text-warn">
                OFFLINE &mdash; captured snapshot
              </p>
              <p className="mt-2 break-words font-mono text-xs text-ink">
                endpoint: {result.captured.endpoint} &middot; n_transfers={result.captured.n_transfers} &middot; detector={result.captured.detector}
              </p>
              <p className="mt-2 text-xs leading-relaxed text-ink-muted">
                {result.captured.note}
              </p>
            </div>
          )}
          <div className="font-mono text-xs text-ink-muted">
            Detector: {result.data.detector} &middot; Seed: {result.data.seed}
          </div>
          <AlertTable alerts={result.data.alerts} />
        </section>
      )}
      <div data-testid="forensics-summary" className="mt-2 grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
        {result ? (
          <>
            <StatCard label="Total transfers" value={String(result.data.summary.total)} />
            <StatCard label="Flagged" value={String(result.data.summary.flagged)} />
            <StatCard label="Severity &middot; low" value={String(result.data.summary.by_severity.low)} />
            <StatCard label="Severity &middot; medium" value={String(result.data.summary.by_severity.medium)} />
            <StatCard label="Severity &middot; high" value={String(result.data.summary.by_severity.high)} />
            <StatCard label="Rule &middot; velocity_burst" value={String(result.data.summary.by_rule.velocity_burst)} />
            <StatCard label="Rule &middot; structuring" value={String(result.data.summary.by_rule.structuring)} />
            <StatCard label="Rule &middot; round_amount" value={String(result.data.summary.by_rule.round_amount)} />
            <StatCard label="Rule &middot; ping_pong" value={String(result.data.summary.by_rule.ping_pong)} />
          </>
        ) : (
          <>
            <StatCard label="Total transfers" value="—" />
            <StatCard label="Flagged" value="—" />
            <StatCard label="Severity &middot; low" value="—" />
            <StatCard label="Severity &middot; medium" value="—" />
            <StatCard label="Severity &middot; high" value="—" />
            <StatCard label="Rule &middot; velocity_burst" value="—" />
            <StatCard label="Rule &middot; structuring" value="—" />
            <StatCard label="Rule &middot; round_amount" value="—" />
            <StatCard label="Rule &middot; ping_pong" value="—" />
          </>
        )}
      </div>
    </section>
  );
}

function StatCard({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded-ledger border border-hairline bg-surface-sunken p-3">
      <p className="section-label mb-1.5">
        {label}
      </p>
      <p className="font-mono text-sm font-semibold text-ink">{value}</p>
    </div>
  );
}
