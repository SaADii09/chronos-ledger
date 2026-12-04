'use client';

import { useCallback, useEffect, useRef, useState } from "react";
import { getHealth, forensicsHealth } from "@/lib/api";
import { NEXT_PUBLIC_FORENSICS_URL, NEXT_PUBLIC_LEDGER_URL } from "@/lib/config";

export type BackendName = "ledger" | "forensics";

export interface BackendStatus {
  name: BackendName;
  state: "checking" | "online" | "offline";
  attempts: number;
  lastError: string | null;
}

export interface UseBackendHealthReturn {
  ledger: BackendStatus;
  forensics: BackendStatus;
  bothOnline: boolean;
  retry: () => void;
}

// Pinned polling parameters (see FALLBACKS.md line 14 + plan Task 1 step 6).
const INITIAL_DELAY_MS = 1_000;
const MAX_DELAY_MS = 16_000;
const MAX_ATTEMPTS = 6;
const JITTER_MS = 200;

const HEALTH_FNS: Record<BackendName, (base: string) => Promise<unknown>> = {
  ledger: getHealth,
  forensics: forensicsHealth,
};

const BACKEND_URL: Record<BackendName, string> = {
  ledger: NEXT_PUBLIC_LEDGER_URL,
  forensics: NEXT_PUBLIC_FORENSICS_URL,
};

function jitterMs(): number {
  return Math.random() * 2 * JITTER_MS - JITTER_MS;
}

function delayForAttempt(attempt: number): number {
  // attempts are 1-indexed: 1,2,4,8,16,16 seconds
  let delay = INITIAL_DELAY_MS * 2 ** (attempt - 1);
  if (delay > MAX_DELAY_MS) delay = MAX_DELAY_MS;
  return delay;
}

function initialStatus(name: BackendName): BackendStatus {
  return { name, state: "checking", attempts: 0, lastError: null };
}

export function useBackendHealth(): UseBackendHealthReturn {
  const [ledger, setLedger] = useState(() => initialStatus("ledger"));
  const [forensics, setForensics] = useState(() => initialStatus("forensics"));

  // Sync latest status into a ref so poll callbacks never read stale closures.
  const statusRef = useRef({ ledger, forensics });
  useEffect(() => {
    statusRef.current = { ledger, forensics };
  }, [ledger, forensics]);

  // `stopped` doubles as the natural-stop flag (online / max attempts) and the
  // unmount cancellation flag, so pending timeouts become no-ops without needing
  // to read `ref.current` in an effect cleanup (which triggers exhaustive-deps).
  const stopped = useRef<Record<BackendName, boolean>>({ ledger: false, forensics: false });

  // Stable ref so the recursive setTimeout reaches the latest poll without
  // capturing `poll` itself (avoids exhaustive-deps / TDZ on `poll`).
  const pollRef = useRef<((name: BackendName) => Promise<void>) | null>(null);

  const poll = useCallback(async (name: BackendName): Promise<void> => {
    if (typeof window === "undefined") return;
    if (stopped.current[name]) return;

    const prev = name === "ledger" ? statusRef.current.ledger : statusRef.current.forensics;
    const attempt = prev.attempts + 1;

    let state: "checking" | "online" | "offline" = "checking";
    let lastError = prev.lastError;

    const base = BACKEND_URL[name];

    try {
      const result = await HEALTH_FNS[name](base);
      if ((result as { ok: boolean }).ok) {
        state = "online";
        lastError = null;
      } else {
        state = "offline";
        lastError = String((result as { message?: string }).message ?? "");
      }
    } catch (err) {
      state = "offline";
      lastError = err instanceof Error ? err.message : String(err);
    }

    if (name === "ledger") {
      setLedger({ name: "ledger", state, attempts: attempt, lastError });
    } else {
      setForensics({ name: "forensics", state, attempts: attempt, lastError });
    }

    if (state === "online" || attempt >= MAX_ATTEMPTS) {
      stopped.current[name] = true;
      return;
    }

    const nextDelay = delayForAttempt(attempt) + jitterMs();
    setTimeout(() => {
      if (stopped.current[name]) return;
      pollRef.current?.(name);
    }, Math.max(0, nextDelay));
  }, []);

  useEffect(() => {
    pollRef.current = poll;
  }, [poll]);

  useEffect(() => {
    if (typeof window === "undefined") return;
    stopped.current = { ledger: false, forensics: false };
    // Initial state is already "checking" / attempts 0; only kick off polling.
    pollRef.current?.("ledger");
    pollRef.current?.("forensics");
    return () => {
      stopped.current = { ledger: true, forensics: true };
    };
  }, [pollRef, stopped]);

  const retry = useCallback((): void => {
    stopped.current = { ledger: false, forensics: false };
    setLedger(initialStatus("ledger"));
    setForensics(initialStatus("forensics"));
    pollRef.current?.("ledger");
    pollRef.current?.("forensics");
  }, [pollRef]);

  const bothOnline = ledger.state === "online" && forensics.state === "online";

  return { ledger, forensics, bothOnline, retry };
}
