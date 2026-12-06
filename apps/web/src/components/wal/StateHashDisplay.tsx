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
      className="rounded-ledger-lg border border-hairline bg-surface p-5 space-y-4"
    >
      <h3 className="font-display text-base text-ink">
        Ledger state hash
      </h3>

      <button
        data-testid="state-hash-refresh-button"
        onClick={fetchStateHash}
        disabled={fetching}
        className="inline-flex min-h-11 items-center justify-center gap-1.5 rounded-ledger border border-accent bg-accent px-4 py-2.5 text-sm font-medium text-canvas hover:border-accent-strong hover:bg-accent-strong disabled:cursor-not-allowed disabled:opacity-60"
      >
        {fetching ? "Refreshing…" : "Refresh state hash"}
      </button>

      {state.status === "fetching" ? (
        <p className="text-xs text-ink-subtle" aria-live="polite">
          Fetching state hash from the ledger…
        </p>
      ) : null}

      {state.status === "done" && data ? (
        /* Hash and WAL sequence as ledger lines, not chips. */
        <div className="ledger-rule">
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
          className="rounded-ledger border border-danger bg-danger-quiet p-3"
          role="alert"
          aria-live="polite"
        >
          <h4 className="mb-1 font-mono text-xs font-semibold uppercase tracking-wider text-danger">
            State hash fetch failed
          </h4>
          <p className="mb-1 text-xs text-danger">
            {state.error.status !== null
              ? `HTTP ${state.error.status}`
              : "Network error"}
          </p>
          <p className="break-all whitespace-pre-wrap text-xs text-danger">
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
    <div className="ledger-row flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1 py-2.5">
      <p className="section-label">{label}</p>
      <span
        data-testid={testid}
        title={value}
        className="min-w-0 break-all font-mono text-xs text-ink sm:text-right"
      >
        {value}
      </span>
    </div>
  );
}
