"use client";

import { useCallback, useState } from "react";
import { getStateHash } from "@/lib/api";
import { NEXT_PUBLIC_LEDGER_URL } from "@/lib/config";
import { StateHashResponse } from "@/lib/types";

interface StateHashState {
  status: "idle" | "fetching" | "done" | "error";
  data: StateHashResponse | null;
  error: { status: number | null; statusText: string; message: string } | null;
}

export function StateHashDisplay() {
  const [state, setState] = useState<StateHashState>({
    status: "idle",
    data: null,
    error: null,
  });

  const fetching = state.status === "fetching";

  const fetchStateHash = useCallback(async (): Promise<void> => {
    setState({ status: "fetching", data: null, error: null });
    const result = await getStateHash(NEXT_PUBLIC_LEDGER_URL);
    if (result.ok) {
      setState({ status: "done", data: result.data, error: null });
    } else {
      setState({
        status: "error",
        data: null,
        error: {
          status: result.status,
          statusText: result.statusText,
          message: result.message,
        },
      });
    }
  }, []);

  const data = state.data;

  return (
    <section
      data-testid="state-hash-display"
      aria-label="Ledger state hash"
      className="rounded-lg border border-slate-200 bg-white p-5 shadow-sm space-y-4"
    >
      <h3 className="text-sm font-semibold text-slate-900">
        Ledger state hash
      </h3>

      <button
        data-testid="state-hash-refresh-button"
        onClick={fetchStateHash}
        disabled={fetching}
        className="inline-flex items-center justify-center gap-1.5 rounded-md border border-transparent bg-blue-600 px-4 py-2 text-sm font-medium text-white shadow-sm hover:bg-blue-700 focus:outline-none focus:ring-2 focus:ring-offset-2 focus:ring-blue-500 disabled:opacity-60 disabled:cursor-not-allowed"
      >
        {fetching ? "Refreshing…" : "Refresh state hash"}
      </button>

      {state.status === "fetching" ? (
        <p className="text-xs text-slate-500" aria-live="polite">
          Fetching state hash from the ledger…
        </p>
      ) : null}

      {state.status === "done" && data ? (
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <HashField
            label="State hash (SHA-256)"
            testid="state-hash-sha256"
            value={data.state_hash_sha256}
          />
          <HashField
            label="WAL sequence"
            testid="state-hash-wal-seq"
            value={data.wal_seq.toLocaleString()}
          />
        </div>
      ) : null}

      {state.status === "error" && state.error ? (
        <div
          className="rounded-md border border-red-200 bg-red-50 p-3"
          role="alert"
          aria-live="polite"
        >
          <h4 className="text-xs font-semibold text-red-900 uppercase tracking-wider mb-1">
            State hash fetch failed
          </h4>
          <p className="text-xs text-red-800 mb-1">
            {state.error.status !== null
              ? `HTTP ${state.error.status}`
              : "Network error"}
          </p>
          <p className="text-xs text-red-700 break-all whitespace-pre-wrap">
            {state.error.message}
          </p>
        </div>
      ) : null}
    </section>
  );
}

function HashField({
  label,
  testid,
  value,
}: {
  label: string;
  testid: string;
  value: string;
}) {
  return (
    <div className="rounded-md border border-slate-200 bg-slate-50 p-3">
      <p className="text-xs font-semibold text-slate-700 mb-1">{label}</p>
      <span
        data-testid={testid}
        title={value}
        className="text-xs font-mono text-slate-900 break-all"
      >
        {value}
      </span>
    </div>
  );
}
