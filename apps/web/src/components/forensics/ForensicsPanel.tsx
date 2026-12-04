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
      className="rounded-lg border border-slate-200 bg-white p-5 shadow-sm space-y-5"
    >
      <h3 className="text-sm font-semibold text-slate-900">
        Analyze transfers
      </h3>
      <p className="text-xs text-slate-500">
        Sends a sample stream or a custom batch to the forensics service
        ({NEXT_PUBLIC_FORENSICS_URL}) and inspects the real risk scores and
        reasons.
      </p>

      {/* --- Sample analyzer --- */}
      <div className="space-y-3">
        <h4 className="text-xs font-semibold text-slate-700">Sample stream</h4>
        <div className="flex items-center gap-3">
          <label className="text-xs text-slate-600">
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
            className="w-24 rounded-md border border-slate-300 bg-white px-2 py-1.5 text-xs text-slate-900 focus:ring-1 focus:ring-blue-500"
          />
          <button
            data-testid="forensics-sample-button"
            onClick={handleAnalyzeSample}
            disabled={running}
            className="inline-flex items-center justify-center gap-1.5 rounded-md border border-transparent bg-blue-600 px-4 py-2 text-sm font-medium text-white shadow-sm hover:bg-blue-700 focus:outline-none focus:ring-2 focus:ring-offset-2 focus:ring-blue-500 disabled:opacity-60 disabled:cursor-not-allowed"
          >
            {running ? "Analyzing…" : "Analyze sample"}
          </button>
        </div>
      </div>

      {/* --- Custom batch analyzer --- */}
      <div className="space-y-3 pt-3 border-t border-slate-100">
        <h4 className="text-xs font-semibold text-slate-700">Custom batch</h4>
        <textarea
          data-testid="forensics-json-input"
          value={jsonInput}
          onChange={(e) => setJsonInput(e.target.value)}
          placeholder='{ "transfers": [ { "transfer_id": "t-1", "debit_account_id": "acc-a", "credit_account_id": "acc-b", "amount_minor": 51000, "currency": "USD", "timestamp": "2026-12-04T01:00:00Z" } ] }'
          className="w-full rounded-md border border-slate-300 bg-white px-3 py-2 text-xs font-mono text-slate-900 focus:ring-1 focus:ring-blue-500"
          rows={6}
        />
        <button
          onClick={handleAnalyzeBatch}
          disabled={running}
          className="inline-flex items-center justify-center gap-1.5 rounded-md border border-transparent bg-slate-900 px-4 py-2 text-sm font-medium text-white shadow-sm hover:bg-slate-800 focus:outline-none focus:ring-2 focus:ring-offset-2 focus:ring-slate-500 disabled:opacity-60 disabled:cursor-not-allowed"
        >
          {running ? "Analyzing…" : "Analyze batch"}
        </button>
        <p className="text-xs text-slate-500">
          Parsed client-side and POSTed as {`{ transfers: [...] }`}. Invalid
          JSON or a schema-invalid transfer shows the real error.
        </p>
      </div>

      {/* --- Error --- */}
      {error && (
        <div className="rounded-md border border-red-200 bg-red-50 p-3" role="alert" aria-live="polite">
          <h4 className="text-xs font-semibold text-red-900 uppercase tracking-wider mb-1">
            Analysis failed
          </h4>
          <p className="text-xs text-red-800 mb-1">
            {error.status !== null ? `HTTP ${error.status}` : "Request error"}
          </p>
          <pre className="text-xs text-red-700 break-all whitespace-pre-wrap">
            {error.message}
          </pre>
        </div>
      )}

      {/* --- Result --- */}
      {result && (
        <section className="mt-2 space-y-4">
          {result.offline && result.captured && (
            <div className="inline-flex items-center gap-2 rounded-md border border-amber-200 bg-amber-50 px-3 py-1.5 text-xs font-semibold text-amber-800">
              OFFLINE &mdash; captured snapshot
              <span className="text-amber-600">
                ({result.captured.endpoint}, n_transfers={result.captured.n_transfers}, detector={result.captured.detector})
              </span>
            </div>
          )}
          <div className="text-xs font-semibold text-slate-700">
            Detector: {result.data.detector} &middot; Seed: {result.data.seed}
          </div>
          <AlertTable alerts={result.data.alerts} />
        </section>
      )}
      <div data-testid="forensics-summary" className="mt-2 grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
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
    <div className="rounded-md border border-slate-200 bg-slate-50 p-3">
      <p className="text-[10px] text-slate-500 uppercase tracking-wider mb-1">
        {label}
      </p>
      <p className="text-xs font-mono font-semibold text-slate-900">{value}</p>
    </div>
  );
}
