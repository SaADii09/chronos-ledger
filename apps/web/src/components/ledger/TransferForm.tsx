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
      className="rounded-lg border border-slate-200 bg-white p-4 shadow-sm space-y-3"
    >
      <h3 className="text-sm font-semibold text-slate-900">Submit transfer</h3>

      <div className="grid grid-cols-1 sm:grid-cols-4 gap-3">
        <div>
          <label htmlFor="transfer-form-debit" className="block text-xs font-medium text-slate-700 mb-1">
            Debit account ID
          </label>
          <input
            id="transfer-form-debit"
            name="debit_account_id"
            required
            value={form.debit_account_id}
            onChange={(e) => handleChange("debit_account_id", e.target.value)}
            className="w-full rounded-md border border-slate-300 bg-slate-50 px-3 py-2 text-sm text-slate-900 focus:ring-2 focus:ring-blue-500 focus:border-blue-500 outline-none"
            disabled={submitting}
          />
        </div>
        <div>
          <label htmlFor="transfer-form-credit" className="block text-xs font-medium text-slate-700 mb-1">
            Credit account ID
          </label>
          <input
            id="transfer-form-credit"
            name="credit_account_id"
            required
            value={form.credit_account_id}
            onChange={(e) => handleChange("credit_account_id", e.target.value)}
            className="w-full rounded-md border border-slate-300 bg-slate-50 px-3 py-2 text-sm text-slate-900 focus:ring-2 focus:ring-blue-500 focus:border-blue-500 outline-none"
            disabled={submitting}
          />
        </div>
        <div>
          <label htmlFor="transfer-form-amount" className="block text-xs font-medium text-slate-700 mb-1">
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
            className="w-full rounded-md border border-slate-300 bg-slate-50 px-3 py-2 text-sm text-slate-900 focus:ring-2 focus:ring-blue-500 focus:border-blue-500 outline-none"
            disabled={submitting}
          />
        </div>
        <div>
          <label htmlFor="transfer-form-currency" className="block text-xs font-medium text-slate-700 mb-1">
            Currency
          </label>
          <select
            id="transfer-form-currency"
            name="currency"
            value={form.currency}
            onChange={(e) => handleChange("currency", e.target.value)}
            className="w-full rounded-md border border-slate-300 bg-slate-50 px-3 py-2 text-sm text-slate-900 focus:ring-2 focus:ring-blue-500 focus:border-blue-500 outline-none"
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
        <label htmlFor="transfer-form-idempotency-key" className="block text-xs font-medium text-slate-700 mb-1">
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
            className="flex-1 rounded-md border border-slate-300 bg-slate-50 px-3 py-2 text-sm text-slate-900 focus:ring-2 focus:ring-blue-500 focus:border-blue-500 outline-none"
            disabled={submitting}
          />
          <button
            type="button"
            onClick={resetKey}
            disabled={submitting}
            className="rounded-md border border-slate-300 bg-slate-100 px-3 py-2 text-sm text-slate-700 hover:bg-slate-200 disabled:opacity-60 focus:outline-none"
          >
            New default
          </button>
        </div>
        <p className="mt-1 text-xs text-slate-500">
          Deterministic default: {form.idempotency_key}
        </p>
      </div>

      <button
        type="submit"
        disabled={submitting}
        className="inline-flex items-center justify-center gap-1.5 rounded-md border border-transparent bg-blue-600 px-4 py-2 text-sm font-medium text-white shadow-sm hover:bg-blue-700 focus:outline-none focus:ring-2 focus:ring-offset-2 focus:ring-blue-500 disabled:opacity-60 disabled:cursor-not-allowed"
      >
        {submitting ? "Transferring…" : "Submit transfer"}
      </button>

      {response ? (
        <div
          className="mt-3 rounded-md border border-blue-200 bg-blue-50 p-3"
          role="status"
          aria-live="polite"
        >
          <h4 className="text-xs font-semibold text-blue-900 uppercase tracking-wider mb-1">
            Response (POST /v1/transfers)
          </h4>
          <pre className="text-xs text-blue-800 break-all whitespace-pre-wrap">{response}</pre>
        </div>
      ) : null}

      {error ? (
        <div className="mt-3 rounded-md border border-red-200 bg-red-50 p-3" role="alert" aria-live="polite">
          <h4 className="text-xs font-semibold text-red-900 uppercase tracking-wider mb-1">
            Error (POST /v1/transfers)
          </h4>
          <pre className="text-xs text-red-800 break-all whitespace-pre-wrap">{error}</pre>
        </div>
      ) : null}
    </form>
  );
}
