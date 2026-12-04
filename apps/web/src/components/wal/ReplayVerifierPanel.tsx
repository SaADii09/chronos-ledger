'use client';

import { useCallback, useState } from "react";
import { replayVerify } from "@/lib/api";
import { NEXT_PUBLIC_LEDGER_URL } from "@/lib/config";
import { ReplayVerifyResponse } from "@/lib/types";

function truncateMiddle(value: string, head = 8, tail = 8): string {
  if (value.length <= head + tail + 2) return value;
  return `${value.slice(0, head)}…${value.slice(-tail)}`;
}

interface ReplayState {
  status: "idle" | "running" | "done" | "error";
  data: ReplayVerifyResponse | null;
  error: { status: number | null; statusText: string; body: string; message: string } | null;
}

export function ReplayVerifierPanel() {
  const [state, setState] = useState<ReplayState>({
    status: "idle",
    data: null,
    error: null,
  });

  const running = state.status === "running";

  const run = useCallback(async (): Promise<void> => {
    setState({ status: "running", data: null, error: null });
    const result = await replayVerify(NEXT_PUBLIC_LEDGER_URL);
    if (result.ok) {
      setState({ status: "done", data: result.data, error: null });
    } else {
      setState({ status: "error", data: null, error: result });
    }
  }, []);

  const data = state.data;
  const matched = data?.match;

  return (
    <section
      data-testid="replay-verifier"
      aria-label="WAL crash-replay verifier"
      className="rounded-lg border border-slate-200 bg-white p-5 shadow-sm space-y-4"
    >
      <h3 className="text-sm font-semibold text-slate-900">
        Crash-replay verification
      </h3>

      <button
        data-testid="replay-verify-button"
        onClick={run}
        disabled={running}
        className="inline-flex items-center justify-center gap-1.5 rounded-md border border-transparent bg-blue-600 px-4 py-2 text-sm font-medium text-white shadow-sm hover:bg-blue-700 focus:outline-none focus:ring-2 focus:ring-offset-2 focus:ring-blue-500 disabled:opacity-60 disabled:cursor-not-allowed"
      >
        {running ? "Verifying…" : "Verify replay"}
      </button>

      {state.status === "running" ? (
        <p className="text-xs text-slate-500" aria-live="polite">
          Replaying the WAL into a shadow engine and comparing state hashes…
        </p>
      ) : null}

      {state.status === "done" && data ? (
        <div className="space-y-2">
          <div
            data-testid="replay-match"
            role="region"
            aria-live="polite"
            className={`rounded-md p-3 ${
              matched
                ? "border border-green-200 bg-green-50"
                : "border border-red-200 bg-red-50"
            }`}
          >
            <h4 className="text-xs font-semibold uppercase tracking-wider mb-1">
              {matched
                ? "SHADOW == LIVE — state hash matches"
                : "MISMATCH — state hash diverges"}
            </h4>
            <p className={`text-xs font-medium ${matched ? "text-green-800" : "text-red-800"}`}>
              {matched
                ? "The WAL replay rebuilt ledger state identical to the live engine."
                : "The rebuilt shadow state differs from the live engine state."}
            </p>
            {!matched && (
              <div className="mt-2 text-xs text-slate-600 font-mono break-all whitespace-pre-wrap">
                <p>shadow_hash_sha256: {data.shadow_hash_sha256}</p>
                <p>live_hash_sha256: {data.live_hash_sha256}</p>
              </div>
            )}
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
            <HashChip
              label="Shadow hash (rebuilt from WAL)"
              testid="replay-shadow-hash"
              hash={data.shadow_hash_sha256}
            />
            <HashChip
              label="Live hash (engine state)"
              testid="replay-live-hash"
              hash={data.live_hash_sha256}
            />
          </div>

          <div className="flex items-center gap-3 text-xs text-slate-600">
            <span>WAL sequence:</span>
            <span data-testid="replay-wal-seq" className="font-mono text-slate-900">
              {data.wal_seq.toLocaleString()}
            </span>
          </div>
        </div>
      ) : null}

      {state.status === "error" && state.error ? (
        <div className="rounded-md border border-red-200 bg-red-50 p-3" role="alert" aria-live="polite">
          <h4 className="text-xs font-semibold text-red-900 uppercase tracking-wider mb-1">
            Replay verify failed
          </h4>
          <p className="text-xs text-red-800 mb-1">
            {state.error.status !== null ? `HTTP ${state.error.status}` : "Network error"}
          </p>
          <pre className="text-xs text-red-700 break-all whitespace-pre-wrap">
            {state.error.message}
          </pre>
        </div>
      ) : null}
    </section>
  );
}

function HashChip({
  label,
  testid,
  hash,
}: {
  label: string;
  testid: string;
  hash: string;
}) {
  const [copied, setCopied] = useState(false);

  const copy = async (): Promise<void> => {
    if (typeof navigator === "undefined" || !navigator.clipboard) return;
    await navigator.clipboard.writeText(hash);
    setCopied(true);
    setTimeout(() => setCopied(false), 1500);
  };

  return (
    <div className="rounded-md border border-slate-200 bg-slate-50 p-3">
      <p className="text-xs font-semibold text-slate-700 mb-1">{label}</p>
      <div className="flex items-center gap-2">
        <span
          data-testid={testid}
          title={hash}
          className="flex-1 text-xs font-mono text-slate-900"
        >
          {truncateMiddle(hash)}
        </span>
        <button
          onClick={copy}
          disabled={copied}
          className="rounded-md border border-slate-300 bg-white px-2 py-1.5 text-xs text-slate-600 hover:bg-slate-100 disabled:opacity-60 focus:outline-none"
        >
          {copied ? "Copied" : "Copy"}
        </button>
      </div>
    </div>
  );
}
