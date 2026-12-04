'use client';

import { useState } from "react";
import { createAccount } from "@/lib/api";
import { NEXT_PUBLIC_LEDGER_URL } from "@/lib/config";
import { CreateAccountRequest } from "@/lib/types";

export interface AccountFormProps {
  onSuccess?: () => void;
}

const CURRENCIES = ["USD", "PKR"] as const;
const KINDS = ["USER", "MERCHANT", "TREASURY", "ISSUANCE"] as const;

export function AccountForm({ onSuccess }: AccountFormProps) {
  const [form, setForm] = useState<CreateAccountRequest>({
    account_id: "",
    currency: "USD",
    kind: "USER",
  });
  const [response, setResponse] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const handleChange = (
    key: "account_id" | "currency" | "kind",
    value: string,
  ): void => {
    setForm((prev) => ({ ...prev, [key]: value }));
  };

  const handleBalanceChange = (value: string): void => {
    const parsed = value.trim() === "" ? undefined : Number(value);
    setForm((prev) => ({ ...prev, balance_minor: parsed }));
  };

  const handleSubmit = async (event: React.FormEvent<HTMLFormElement>): Promise<void> => {
    event.preventDefault();
    setResponse(null);
    setError(null);
    setSubmitting(true);

    try {
      const body: CreateAccountRequest = {
        account_id: form.account_id.trim(),
        currency: form.currency,
        kind: form.kind,
      };
      if (form.balance_minor !== undefined) {
        body.balance_minor = form.balance_minor;
      }

      const result = await createAccount(NEXT_PUBLIC_LEDGER_URL, body);

      if (result.ok) {
        setResponse(JSON.stringify(result.data, null, 2));
        onSuccess?.();
      } else {
        setError(
          `POST /v1/accounts ${result.status ?? ""} ${result.statusText ? result.statusText + " " : ""}${result.body}`,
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
      data-testid="account-form"
      onSubmit={handleSubmit}
      className="rounded-lg border border-slate-200 bg-white p-4 shadow-sm space-y-3"
    >
      <h3 className="text-sm font-semibold text-slate-900">Create account</h3>

      <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
        <div>
          <label htmlFor="account-form-account-id" className="block text-xs font-medium text-slate-700 mb-1">
            Account ID
          </label>
          <input
            id="account-form-account-id"
            name="account_id"
            required
            value={form.account_id}
            onChange={(e) => handleChange("account_id", e.target.value)}
            className="w-full rounded-md border border-slate-300 bg-slate-50 px-3 py-2 text-sm text-slate-900 focus:ring-2 focus:ring-blue-500 focus:border-blue-500 outline-none"
            disabled={submitting}
          />
        </div>
        <div>
          <label htmlFor="account-form-currency" className="block text-xs font-medium text-slate-700 mb-1">
            Currency
          </label>
          <select
            id="account-form-currency"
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
        <div>
          <label htmlFor="account-form-kind" className="block text-xs font-medium text-slate-700 mb-1">
            Kind
          </label>
          <select
            id="account-form-kind"
            name="kind"
            value={form.kind}
            onChange={(e) => handleChange("kind", e.target.value)}
            className="w-full rounded-md border border-slate-300 bg-slate-50 px-3 py-2 text-sm text-slate-900 focus:ring-2 focus:ring-blue-500 focus:border-blue-500 outline-none"
            disabled={submitting}
          >
            {KINDS.map((kind) => (
              <option key={kind} value={kind}>
                {kind}
              </option>
            ))}
          </select>
        </div>
      </div>

      <div>
        <label htmlFor="account-form-balance-minor" className="block text-xs font-medium text-slate-700 mb-1">
          Initial balance (minor units, optional)
        </label>
        <input
          id="account-form-balance-minor"
          name="balance_minor"
          type="number"
          value={form.balance_minor === undefined ? "" : String(form.balance_minor)}
          onChange={(e) => handleBalanceChange(e.target.value)}
          className="w-full rounded-md border border-slate-300 bg-slate-50 px-3 py-2 text-sm text-slate-900 focus:ring-2 focus:ring-blue-500 focus:border-blue-500 outline-none"
          disabled={submitting}
        />
      </div>

      <button
        type="submit"
        disabled={submitting}
        className="inline-flex items-center justify-center gap-1.5 rounded-md border border-transparent bg-blue-600 px-4 py-2 text-sm font-medium text-white shadow-sm hover:bg-blue-700 focus:outline-none focus:ring-2 focus:ring-offset-2 focus:ring-blue-500 disabled:opacity-60 disabled:cursor-not-allowed"
      >
        {submitting ? "Creating…" : "Create account"}
      </button>

      {response ? (
        <div
          className="mt-3 rounded-md border border-blue-200 bg-blue-50 p-3"
          role="status"
          aria-live="polite"
        >
          <h4 className="text-xs font-semibold text-blue-900 uppercase tracking-wider mb-1">
            Response (POST /v1/accounts)
          </h4>
          <pre className="text-xs text-blue-800 break-all whitespace-pre-wrap">{response}</pre>
        </div>
      ) : null}

      {error ? (
        <div className="mt-3 rounded-md border border-red-200 bg-red-50 p-3" role="alert" aria-live="polite">
          <h4 className="text-xs font-semibold text-red-900 uppercase tracking-wider mb-1">
            Error (POST /v1/accounts)
          </h4>
          <pre className="text-xs text-red-800 break-all whitespace-pre-wrap">{error}</pre>
        </div>
      ) : null}
    </form>
  );
}
