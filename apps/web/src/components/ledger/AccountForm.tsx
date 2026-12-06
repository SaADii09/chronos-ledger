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
      className="rounded-ledger border border-hairline bg-surface p-4 space-y-3"
    >
      <h3 className="text-sm font-semibold text-ink">Create account</h3>

      <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
        <div>
          <label htmlFor="account-form-account-id" className="mb-1 block section-label">
            Account ID
          </label>
          <input
            id="account-form-account-id"
            name="account_id"
            required
            value={form.account_id}
            onChange={(e) => handleChange("account_id", e.target.value)}
            className="w-full min-h-11 rounded-ledger border border-hairline-strong bg-surface px-3 py-2.5 font-mono text-sm text-ink focus-visible:border-accent-strong disabled:cursor-not-allowed disabled:opacity-60"
            disabled={submitting}
          />
        </div>
        <div>
          <label htmlFor="account-form-currency" className="mb-1 block section-label">
            Currency
          </label>
          <select
            id="account-form-currency"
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
        <div>
          <label htmlFor="account-form-kind" className="mb-1 block section-label">
            Kind
          </label>
          <select
            id="account-form-kind"
            name="kind"
            value={form.kind}
            onChange={(e) => handleChange("kind", e.target.value)}
            className="w-full min-h-11 rounded-ledger border border-hairline-strong bg-surface px-3 py-2.5 font-mono text-sm text-ink focus-visible:border-accent-strong disabled:cursor-not-allowed disabled:opacity-60"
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
        <label htmlFor="account-form-balance-minor" className="mb-1 block section-label">
          Initial balance (minor units, optional)
        </label>
        <input
          id="account-form-balance-minor"
          name="balance_minor"
          type="number"
          value={form.balance_minor === undefined ? "" : String(form.balance_minor)}
          onChange={(e) => handleBalanceChange(e.target.value)}
          className="w-full min-h-11 rounded-ledger border border-hairline-strong bg-surface px-3 py-2.5 font-mono text-sm text-ink focus-visible:border-accent-strong disabled:cursor-not-allowed disabled:opacity-60"
          disabled={submitting}
        />
      </div>

      <button
        type="submit"
        disabled={submitting}
        className="inline-flex min-h-11 items-center justify-center gap-1.5 rounded-ledger border border-accent bg-accent px-4 py-2.5 text-sm font-medium text-canvas transition-colors hover:border-accent-strong hover:bg-accent-strong disabled:cursor-not-allowed disabled:opacity-60"
      >
        {submitting ? "Creating…" : "Create account"}
      </button>

      {response ? (
        <div
          className="mt-3 rounded-ledger border border-info bg-info-quiet p-3"
          role="status"
          aria-live="polite"
        >
          <h4 className="section-label text-info mb-1">
            Response (POST /v1/accounts)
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
            Error (POST /v1/accounts)
          </h4>
          <p className="text-sm text-danger">
            The ledger rejected this request. Expand technical detail for the raw response.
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
