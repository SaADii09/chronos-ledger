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
      className="rounded-ledger-lg border border-hairline bg-surface p-5 space-y-4"
    >
      <h3 className="font-display text-base text-ink">
        Crash-replay verification
      </h3>

      <button
        data-testid="replay-verify-button"
        onClick={run}
        disabled={running}
        className="inline-flex min-h-11 items-center justify-center gap-1.5 rounded-ledger border border-accent bg-accent px-4 py-2.5 text-sm font-medium text-canvas hover:border-accent-strong hover:bg-accent-strong disabled:cursor-not-allowed disabled:opacity-60"
      >
        {running ? "Verifying…" : "Verify replay"}
      </button>

      {state.status === "running" ? (
        <p className="text-xs text-ink-subtle" aria-live="polite">
          Replaying the WAL into a shadow engine and comparing state hashes…
        </p>
      ) : null}

      {state.status === "done" && data ? (
        <div className="space-y-3">
          {/* The verdict is a stamp, not a badge: square, heavy-ruled, mono. */}
          <div
            data-testid="replay-match"
            role="region"
            aria-live="polite"
            className={`rounded-ledger border-2 p-4 ${
              matched
                ? "border-ok bg-ok-quiet"
                : "border-danger bg-danger-quiet"
            }`}
          >
            <h4
              className={`mb-1 font-mono text-sm font-semibold uppercase tracking-wider ${
                matched ? "text-ok" : "text-danger"
              }`}
            >
              {matched
                ? "SHADOW == LIVE — state hash matches"
                : "MISMATCH — state hash diverges"}
            </h4>
            <p className={`text-xs font-medium ${matched ? "text-ok" : "text-danger"}`}>
              {matched
                ? "The WAL replay rebuilt ledger state identical to the live engine."
                : "The rebuilt shadow state differs from the live engine state."}
            </p>
            {!matched && (
              <div className="mt-2 font-mono text-xs break-all whitespace-pre-wrap text-danger">
                <p>shadow_hash_sha256: {data.shadow_hash_sha256}</p>
                <p>live_hash_sha256: {data.live_hash_sha256}</p>
              </div>
            )}
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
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

          <div className="ledger-rule flex flex-wrap items-center gap-x-3 gap-y-1 pt-3 text-xs text-ink-muted">
            <span>WAL sequence:</span>
            <span data-testid="replay-wal-seq" className="font-mono text-ink">
              {data.wal_seq.toLocaleString()}
            </span>
          </div>
        </div>
      ) : null}

      {state.status === "error" && state.error ? (
        <div
          className="rounded-ledger border border-danger bg-danger-quiet p-3"
          role="alert"
          aria-live="polite"
        >
          <h4 className="mb-1 font-mono text-xs font-semibold uppercase tracking-wider text-danger">
            Replay verify failed
          </h4>
          <p className="mb-1 text-xs text-danger">
            {state.error.status !== null ? `HTTP ${state.error.status}` : "Network error"}
          </p>
          <pre className="break-all whitespace-pre-wrap text-xs text-danger">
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
    <div className="rounded-ledger border border-hairline bg-surface-sunken p-3">
      <p className="section-label mb-1.5">{label}</p>
      <div className="flex items-center gap-2">
        <span
          data-testid={testid}
          title={hash}
          className="min-w-0 flex-1 font-mono text-xs text-ink"
        >
          {truncateMiddle(hash)}
        </span>
        <button
          onClick={copy}
          disabled={copied}
          className="inline-flex min-h-11 min-w-11 shrink-0 items-center justify-center rounded-ledger border border-hairline-strong bg-surface px-3 py-2 text-xs font-medium text-ink-muted hover:bg-surface-sunken hover:text-ink disabled:cursor-not-allowed disabled:opacity-60"
        >
          {copied ? "Copied" : "Copy"}
        </button>
      </div>
    </div>
  );
}
