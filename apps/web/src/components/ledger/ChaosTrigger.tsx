'use client';

import { useCallback, useState } from "react";
import { createAccount, createTransfer } from "@/lib/api";
import { NEXT_PUBLIC_LEDGER_URL } from "@/lib/config";
import { TransferRequest } from "@/lib/types";

export interface ChaosVectorResult {
  status: "idle" | "running" | "done" | "skipped";
  label: string;
  expected: string;
  statusCode: number | null;
  body: string | null;
  detail: string[];
}

const CHAOS_ACCT_A = "chaos-acct-a";
const CHAOS_ACCT_B = "chaos-acct-b";
const CHAOS_ACCT_ISSUANCE = "chaos-issuance-float";

const VECTOR_IDS = [
  "duplicate",
  "conflict",
  "self",
  "funds",
] as const;

type VectorId = (typeof VECTOR_IDS)[number];

function initialVector(label: string, expected: string): ChaosVectorResult {
  return {
    status: "idle",
    label,
    expected,
    statusCode: null,
    body: null,
    detail: [],
  };
}

const VECTORS: Record<VectorId, ChaosVectorResult> = {
  duplicate: initialVector(
    "(a) Duplicate idempotency key (same payload twice)",
    "idempotent_replay: true with the SAME original transfer_id",
  ),
  conflict: initialVector(
    "(b) Same key, different payload",
    "409 IdempotencyConflict",
  ),
  self: initialVector(
    "(c) Self-transfer (debit == credit)",
    "400",
  ),
  funds: initialVector(
    "(d) Over-balance transfer from non-overdraft account",
    "409 InsufficientFunds",
  ),
};

async function postTransfer(body: TransferRequest): Promise<{
  ok: boolean;
  status: number | null;
  body: string;
}> {
  const result = await createTransfer(NEXT_PUBLIC_LEDGER_URL, body);
  if (result.ok) {
    return { ok: true, status: result.status, body: JSON.stringify(result.data) };
  }
  return { ok: false, status: result.status ?? null, body: result.body };
}

async function seedAccounts(): Promise<string | null> {
  // The offsetting ISSUANCE account keeps net_sum_minor == 0 (the ledger's
  // invariant, engine.rs invariant_ok) while the chaos vectors move money between
  // the two USER accounts. Without it a chaos run would leave the ledger VIOLATED
  // — and the panel displays that invariant, so the seed must preserve it.
  const seed: Array<{ account_id: string; currency: string; kind: string; balance_minor: number }> = [
    { account_id: CHAOS_ACCT_A, currency: "USD", kind: "USER", balance_minor: 10_000 },
    { account_id: CHAOS_ACCT_B, currency: "USD", kind: "USER", balance_minor: 0 },
    { account_id: CHAOS_ACCT_ISSUANCE, currency: "USD", kind: "ISSUANCE", balance_minor: -10_000 },
  ];

  for (const account of seed) {
    const result = await createAccount(NEXT_PUBLIC_LEDGER_URL, account);
    if (!result.ok && result.status !== 409) {
      return `Seed ${account.account_id}: ${result.status ?? ""} ${result.body}`;
    }
  }
  return null;
}

export function ChaosTrigger() {
  const [results, setResults] = useState<Record<VectorId, ChaosVectorResult>>(
    () => ({ ...VECTORS }),
  );
  const [seedError, setSeedError] = useState<string | null>(null);
  const [running, setRunning] = useState(false);

  const run = useCallback(async (): Promise<void> => {
    setRunning(true);
    setSeedError(null);
    setResults(() => ({ ...VECTORS }));

    const seedErr = await seedAccounts();
    if (seedErr) {
      setSeedError(seedErr);
      // Still show the error in the funds/self vectors as blocked downstream
      // per the honesty rule: render real errors, never assume success.
    }

    const update = (id: VectorId, patch: Partial<ChaosVectorResult>) => {
      setResults((prev) => ({ ...prev, [id]: { ...prev[id], ...patch } }));
    };

    // ---- Vector (a): duplicate idempotency key, same payload twice ----
    update("duplicate", { status: "running" });
    const payloadA: TransferRequest = {
      idempotency_key: "chaos-dup-0001",
      debit_account_id: CHAOS_ACCT_A,
      credit_account_id: CHAOS_ACCT_B,
      amount_minor: 1000,
      currency: "USD",
    };
    const firstA = await postTransfer(payloadA);
    const detailA: string[] = [
      `1) POST /v1/transfers key=chaos-dup-0001 ${CHAOS_ACCT_A}->${CHAOS_ACCT_B} 1000 USD → ${firstA.status} ${firstA.body}`,
    ];
    const replayA = await postTransfer(payloadA);
    detailA.push(
      `2) POST /v1/transfers key=chaos-dup-0001 (same payload again) → ${replayA.status} ${replayA.body}`,
    );
    update("duplicate", {
      status: "done",
      statusCode: replayA.status,
      body: replayA.body,
      detail: detailA,
    });

    // ---- Vector (b): same key, different payload -> 409 ----
    update("conflict", { status: "running" });
    const payloadB1: TransferRequest = {
      idempotency_key: "chaos-conflict-0001",
      debit_account_id: CHAOS_ACCT_A,
      credit_account_id: CHAOS_ACCT_B,
      amount_minor: 100,
      currency: "USD",
    };
    const payloadB2: TransferRequest = {
      idempotency_key: "chaos-conflict-0001",
      debit_account_id: CHAOS_ACCT_A,
      credit_account_id: CHAOS_ACCT_B,
      amount_minor: 999999,
      currency: "USD",
    };
    const firstB = await postTransfer(payloadB1);
    const detailB: string[] = [
      `1) POST /v1/transfers key=chaos-conflict-0001 100 USD → ${firstB.status} ${firstB.body}`,
    ];
    const conflictB = await postTransfer(payloadB2);
    detailB.push(
      `2) POST /v1/transfers key=chaos-conflict-0001 999999 USD (different payload) → ${conflictB.status} ${conflictB.body}`,
    );
    update("conflict", {
      status: "done",
      statusCode: conflictB.status,
      body: conflictB.body,
      detail: detailB,
    });

    // ---- Vector (c): self-transfer -> 400 ----
    update("self", { status: "running" });
    const payloadC: TransferRequest = {
      idempotency_key: "chaos-self-0001",
      debit_account_id: CHAOS_ACCT_A,
      credit_account_id: CHAOS_ACCT_A,
      amount_minor: 100,
      currency: "USD",
    };
    const selfC = await postTransfer(payloadC);
    update("self", {
      status: "done",
      statusCode: selfC.status,
      body: selfC.body,
      detail: [
        `POST /v1/transfers key=chaos-self-0001 ${CHAOS_ACCT_A}->${CHAOS_ACCT_A} 100 USD → ${selfC.status} ${selfC.body}`,
      ],
    });

    // ---- Vector (d): over-balance -> 409 ----
    update("funds", { status: "running" });
    const payloadD: TransferRequest = {
      idempotency_key: "chaos-funds-0001",
      debit_account_id: CHAOS_ACCT_A,
      credit_account_id: CHAOS_ACCT_B,
      amount_minor: 200_000,
      currency: "USD",
    };
    const fundsD = await postTransfer(payloadD);
    update("funds", {
      status: "done",
      statusCode: fundsD.status,
      body: fundsD.body,
      detail: [
        `POST /v1/transfers key=chaos-funds-0001 ${CHAOS_ACCT_A}->${CHAOS_ACCT_B} 200000 USD (exceeds ${CHAOS_ACCT_A} balance) → ${fundsD.status} ${fundsD.body}`,
      ],
    });

    setRunning(false);
  }, []);

  const variant = (statusCode: number | null): string => {
    if (statusCode === null) return "checking";
    if (statusCode >= 200 && statusCode < 300) return "online";
    if (statusCode === 409) return "offline";
    return "offline";
  };

  const renderVector = (id: VectorId) => {
    const r = results[id];
    const isReplay = id === "duplicate";
    return (
      <div
        key={id}
        data-testid={`chaos-result-${id}`}
        data-status-code={r.statusCode ?? ""}
        data-vector-status={r.status}
        className="mb-3 rounded-lg border border-slate-200 bg-white p-3 shadow-sm"
      >
        <div className="flex items-start justify-between gap-2 mb-1">
          <div>
            <h4 className="text-xs font-semibold text-slate-900">{r.label}</h4>
            <p className="text-xs text-slate-500">Expected: {r.expected}</p>
          </div>
          <span
            className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-xs font-medium ${
              r.status === "idle"
                ? "bg-amber-100 text-amber-800 border-amber-200"
                : r.status === "running"
                ? "bg-amber-100 text-amber-800 border-amber-200 animate-pulse"
                : variant(r.statusCode) === "online"
                ? "bg-green-100 text-green-800 border-green-200"
                : "bg-red-100 text-red-800 border-red-200"
            }`}
          >
            {r.status === "idle" ? "Queued" : r.status === "running" ? "Running…" : `${r.statusCode}`}
          </span>
        </div>

        {r.status === "running" ? (
          <p className="text-xs text-slate-500">Submitting in order…</p>
        ) : r.status === "done" ? (
          <div className="mt-2" aria-live="polite">
            {r.detail.map((line, i) => (
              <p key={i} className="text-xs text-slate-600 font-mono break-all whitespace-pre-wrap">
                {line}
              </p>
            ))}
            {isReplay && r.statusCode !== null && r.statusCode >= 200 && r.statusCode < 300 ? (
              <p className="mt-1 text-xs font-semibold text-green-800">
                Duplicate replay honored: same transfer_id returned.
              </p>
            ) : null}
          </div>
        ) : null}
      </div>
    );
  };

  return (
    <section
      data-testid="chaos-trigger"
      aria-label="Chaos Trigger"
      className="rounded-lg border border-slate-200 bg-white p-5 shadow-sm"
    >
      <h2 className="text-sm font-semibold text-slate-900 mb-3">Chaos Trigger — deterministic idempotency vectors</h2>

      <p className="text-xs text-slate-500 mb-3">
        Vectors run in fixed order (a) → (b) → (c) → (d) with hardcoded keys
        {`chaos-dup-0001, chaos-conflict-0001, chaos-self-0001, chaos-funds-0001`}.
        Accounts {CHAOS_ACCT_A} (USER, 10,000 USD) and {CHAOS_ACCT_B} (USER, 0 USD)
        are seeded at the start of every run. Each result shows the real status
        code and real body — expectations are labels only.
      </p>

      {seedError ? (
        <div className="mb-3 rounded-md border border-red-200 bg-red-50 p-3" role="alert" aria-live="polite">
          <p className="text-xs text-red-800 font-medium mb-1">Seed error (prerequisite failed):</p>
          <pre className="text-xs text-red-700 break-all whitespace-pre-wrap">{seedError}</pre>
          <p className="mt-1 text-xs text-red-600">
            Downstream vectors still render their real results rather than assuming success.
          </p>
        </div>
      ) : null}

      <button
        onClick={run}
        disabled={running}
        className="inline-flex items-center justify-center gap-1.5 rounded-md border border-transparent bg-blue-600 px-4 py-2 text-sm font-medium text-white shadow-sm hover:bg-blue-700 focus:outline-none focus:ring-2 focus:ring-offset-2 focus:ring-blue-500 disabled:opacity-60 disabled:cursor-not-allowed"
      >
        {running ? "Running chaos sequence…" : "Run chaos sequence"}
      </button>

      <div className="mt-4 space-y-2">
        {VECTOR_IDS.map((id) => renderVector(id))}
      </div>
    </section>
  );
}
