'use client';

import { useEffect, useState } from "react";
import { listAccounts } from "@/lib/api";
import { NEXT_PUBLIC_LEDGER_URL } from "@/lib/config";
import { Account, ListAccountsResponse } from "@/lib/types";

export interface AccountTableProps {
  refreshKey?: number;
}

const KIND_LABEL: Record<string, string> = {
  USER: "User",
  MERCHANT: "Merchant",
  TREASURY: "Treasury",
  ISSUANCE: "Issuance",
};

function kindLabel(kind: string): string {
  return KIND_LABEL[kind] ?? kind;
}

export function AccountTable({ refreshKey }: AccountTableProps) {
  const [accounts, setAccounts] = useState<Account[]>([]);
  const [invariantOk, setInvariantOk] = useState<boolean | null>(null);
  const [netSum, setNetSum] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  const fetchAccounts = async (): Promise<void> => {
    setLoading(true);
    setError(null);
    try {
      const result = await listAccounts(NEXT_PUBLIC_LEDGER_URL);
      if (result.ok) {
        const data: ListAccountsResponse = result.data;
        setAccounts(data.accounts);
        setInvariantOk(data.invariant_ok);
        setNetSum(data.net_sum_minor);
      } else {
        setError(
          `GET /v1/accounts ${result.status ?? ""} ${result.statusText ? result.statusText + " " : ""}${result.body}`,
        );
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    const timer = setTimeout(fetchAccounts, 0);
    return () => clearTimeout(timer);
  }, [refreshKey]);

  if (error) {
    return (
      <div
        data-testid="account-table"
        role="region"
        aria-label="Ledger accounts"
        className="rounded-lg border border-red-200 bg-red-50 p-4"
      >
        <h3 className="text-sm font-semibold text-red-900">Ledger accounts</h3>
        <p className="mt-1 text-sm text-red-700" aria-live="polite">
          {error}
        </p>
      </div>
    );
  }

  const invariantTitle = invariantOk === null ? "checking…" : invariantOk ? "OK" : "VIOLATED";
  const invariantVariant = invariantOk === null ? "checking" : invariantOk ? "online" : "offline";

  return (
    <div
      data-testid="account-table"
      role="region"
      aria-label="Ledger accounts"
      className="rounded-lg border border-slate-200 bg-white p-4 shadow-sm"
    >
      <div className="flex items-center justify-between mb-3">
        <h3 className="text-sm font-semibold text-slate-900">Ledger accounts</h3>
        {loading ? (
          <span className="text-xs text-slate-500">refreshing…</span>
        ) : null}
      </div>

      <div className="mb-3 rounded-lg border border-slate-200 bg-slate-50 p-3">
        <div className="flex items-center gap-3">
          <span className="text-xs font-semibold text-slate-700 uppercase tracking-wider">
            Double-entry invariant
          </span>
          <span
            data-testid="invariant-badge"
            className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-xs font-medium ${
              invariantVariant === "online"
                ? "bg-green-100 text-green-800 border-green-200"
                : invariantVariant === "offline"
                ? "bg-red-100 text-red-800 border-red-200"
                : "bg-amber-100 text-amber-800 border-amber-200"
            }`}
            aria-live="polite"
          >
            {invariantTitle}
          </span>
          <span className="text-xs text-slate-500">
            net_sum_minor={netSum === null ? "—" : netSum.toLocaleString()}
          </span>
        </div>
      </div>

      <div className="overflow-x-auto">
        <table className="w-full text-sm text-left border-collapse">
          <thead>
            <tr className="border-b border-slate-200">
              <th scope="col" className="pb-2 text-xs font-semibold text-slate-500 uppercase tracking-wider">
                Account ID
              </th>
              <th scope="col" className="pb-2 text-xs font-semibold text-slate-500 uppercase tracking-wider">
                Currency
              </th>
              <th scope="col" className="pb-2 text-xs font-semibold text-slate-500 uppercase tracking-wider">
                Kind
              </th>
              <th scope="col" className="pb-2 text-xs font-semibold text-slate-500 uppercase tracking-wider text-right">
                Balance (minor)
              </th>
              <th scope="col" className="pb-2 text-xs font-semibold text-slate-500 uppercase tracking-wider text-right">
                Version
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-100">
            {accounts.length === 0 ? (
              <tr>
                <td colSpan={5} className="p-4 text-center text-sm text-slate-500">
                  No accounts yet. Create one with the form above.
                </td>
              </tr>
            ) : (
              accounts.map((account) => (
                <tr key={account.account_id} className="hover:bg-slate-50 transition-colors">
                  <td className="p-3 text-sm text-slate-900 font-medium">
                    {account.account_id}
                  </td>
                  <td className="p-3 text-sm text-slate-700">{account.currency}</td>
                  <td className="p-3 text-sm text-slate-700">{kindLabel(account.kind)}</td>
                  <td className="p-3 text-sm text-slate-900 font-mono text-right">
                    {account.balance_minor.toLocaleString()}
                  </td>
                  <td className="p-3 text-sm text-slate-500 text-right">
                    {account.version.toLocaleString()}
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>
    </div>
  );
}
