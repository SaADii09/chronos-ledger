'use client';

import { useCallback, useRef, useState } from "react";
import { createTransfer } from "@/lib/api";
import { NEXT_PUBLIC_LEDGER_URL } from "@/lib/config";
import { TransferRequest } from "@/lib/types";

export interface TransferFormProps {
  onSuccess?: () => void;
}

const CURRENCIES = ["USD", "PKR"] as const;

function defaultIdempotencyKey(counter: number): string {
  return `web-transfer-${counter}`;
}

export function TransferForm({ onSuccess }: TransferFormProps) {
  const keyCounter = useRef(0);
  const [form, setForm] = useState<TransferRequest>(() => ({
    idempotency_key: defaultIdempotencyKey(0),
    debit_account_id: "",
    credit_account_id: "",
    amount_minor: 0,
    currency: "USD",
  }));
  const [response, setResponse] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const handleChange = (
    key: "debit_account_id" | "credit_account_id" | "currency",
    value: string,
  ): void => {
    setForm((prev) => ({ ...prev, [key]: value }));
  };

  const handleAmountChange = (value: string): void => {
    setForm((prev) => ({ ...prev, amount_minor: value.trim() === "" ? 0 : Number(value) }));
  };

  const handleKeyChange = (value: string): void => {
    setForm((prev) => ({ ...prev, idempotency_key: value }));
  };

  const resetKey = useCallback((): void => {
    keyCounter.current += 1;
    setForm((prev) => ({ ...prev, idempotency_key: defaultIdempotencyKey(keyCounter.current) }));
  }, []);

  const handleSubmit = async (event: React.FormEvent<HTMLFormElement>): Promise<void> => {
    event.preventDefault();
    setResponse(null);
    setError(null);
    setSubmitting(true);

    try {
      const body: TransferRequest = {
        idempotency_key: form.idempotency_key.trim(),
        debit_account_id: form.debit_account_id.trim(),
        credit_account_id: form.credit_account_id.trim(),
        amount_minor: form.amount_minor,
        currency: form.currency,
      };

      const result = await createTransfer(NEXT_PUBLIC_LEDGER_URL, body);

      if (result.ok) {
        setResponse(JSON.stringify(result.data, null, 2));
        onSuccess?.();
      } else {
        setError(
          `POST /v1/transfers ${result.status ?? ""} ${result.statusText ? result.statusText + " " : ""}${result.body}`,
        );
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <form
      data-testid="transfer-form"
      onSubmit={handleSubmit}
      className="rounded-ledger border border-hairline bg-surface p-4 space-y-3"
    >
      <h3 className="text-sm font-semibold text-ink">Submit transfer</h3>

      <div className="grid grid-cols-1 sm:grid-cols-4 gap-3">
        <div>
          <label htmlFor="transfer-form-debit" className="mb-1 block section-label">
            Debit account ID
          </label>
          <input
            id="transfer-form-debit"
            name="debit_account_id"
            required
            value={form.debit_account_id}
            onChange={(e) => handleChange("debit_account_id", e.target.value)}
            className="w-full min-h-11 rounded-ledger border border-hairline-strong bg-surface px-3 py-2.5 font-mono text-sm text-ink focus-visible:border-accent-strong disabled:cursor-not-allowed disabled:opacity-60"
            disabled={submitting}
          />
        </div>
        <div>
          <label htmlFor="transfer-form-credit" className="mb-1 block section-label">
            Credit account ID
          </label>
          <input
            id="transfer-form-credit"
            name="credit_account_id"
            required
            value={form.credit_account_id}
            onChange={(e) => handleChange("credit_account_id", e.target.value)}
            className="w-full min-h-11 rounded-ledger border border-hairline-strong bg-surface px-3 py-2.5 font-mono text-sm text-ink focus-visible:border-accent-strong disabled:cursor-not-allowed disabled:opacity-60"
            disabled={submitting}
          />
        </div>
        <div>
          <label htmlFor="transfer-form-amount" className="mb-1 block section-label">
            Amount (minor units)
          </label>
          <input
            id="transfer-form-amount"
            name="amount_minor"
            type="number"
            min="1"
            required
            value={form.amount_minor === 0 ? "" : String(form.amount_minor)}
            onChange={(e) => handleAmountChange(e.target.value)}
            className="w-full min-h-11 rounded-ledger border border-hairline-strong bg-surface px-3 py-2.5 font-mono text-sm text-ink focus-visible:border-accent-strong disabled:cursor-not-allowed disabled:opacity-60"
            disabled={submitting}
          />
        </div>
        <div>
          <label htmlFor="transfer-form-currency" className="mb-1 block section-label">
            Currency
          </label>
          <select
            id="transfer-form-currency"
            name="currency"
            value={form.currency}
            onChange={(e) => handleChange("currency", e.target.value)}
            className="w-full min-h-11 rounded-ledger border border-hairline-strong bg-surface px-3 py-2.5 font-mono text-sm text-ink focus-visible:border-accent-strong disabled:cursor-not-allowed disabled:opacity-60"
            disabled={submitting}
          >
            {CURRENCIES.map((currency) => (
              <option key={currency} value={currency}>
                {currency}
              </option>
            ))}
          </select>
        </div>
      </div>

      <div>
        <label htmlFor="transfer-form-idempotency-key" className="mb-1 block section-label">
          Idempotency key (8–128 chars, in body)
        </label>
        <div className="flex gap-2">
          <input
            id="transfer-form-idempotency-key"
            name="idempotency_key"
            required
            minLength={8}
            maxLength={128}
            value={form.idempotency_key}
            onChange={(e) => handleKeyChange(e.target.value)}
            className="flex-1 min-h-11 rounded-ledger border border-hairline-strong bg-surface px-3 py-2.5 font-mono text-sm text-ink focus-visible:border-accent-strong disabled:cursor-not-allowed disabled:opacity-60"
            disabled={submitting}
          />
          <button
            type="button"
            onClick={resetKey}
            disabled={submitting}
            className="inline-flex min-h-11 items-center justify-center rounded-ledger border border-hairline bg-surface px-3 py-2.5 text-sm font-medium text-ink transition-colors hover:border-hairline-strong hover:bg-surface-sunken disabled:cursor-not-allowed disabled:opacity-60"
          >
            New default
          </button>
        </div>
        <p className="mt-1 text-xs text-ink-subtle">
          Deterministic default: <span className="font-mono">{form.idempotency_key}</span>
        </p>
      </div>

      <button
        type="submit"
        disabled={submitting}
        className="inline-flex min-h-11 items-center justify-center gap-1.5 rounded-ledger border border-accent bg-accent px-4 py-2.5 text-sm font-medium text-canvas transition-colors hover:border-accent-strong hover:bg-accent-strong disabled:cursor-not-allowed disabled:opacity-60"
      >
        {submitting ? "Transferring…" : "Submit transfer"}
      </button>

      {response ? (
        <div
          className="mt-3 rounded-ledger border border-info bg-info-quiet p-3"
          role="status"
          aria-live="polite"
        >
          <h4 className="section-label text-info mb-1">
            Response (POST /v1/transfers)
          </h4>
          <pre className="text-xs text-info break-all whitespace-pre-wrap">{response}</pre>
        </div>
      ) : null}

      {error ? (
        <div
          className="mt-3 rounded-ledger border border-danger bg-danger-quiet p-3"
          role="alert"
          aria-live="polite"
        >
          <h4 className="section-label text-danger mb-1">
            Error (POST /v1/transfers)
          </h4>
          <p className="text-sm text-danger">
            The ledger rejected this transfer. Expand technical detail for the raw response.
          </p>
          <details className="mt-2">
            <summary className="cursor-pointer text-xs font-medium text-danger">
              Technical detail
            </summary>
            <pre className="mt-2 text-xs text-danger break-all whitespace-pre-wrap">{error}</pre>
          </details>
        </div>
      ) : null}
    </form>
  );
}
