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
        className="rounded-ledger border border-danger bg-danger-quiet p-4"
      >
        <h3 className="text-sm font-semibold text-danger">Ledger accounts</h3>
        <p className="mt-1 text-sm text-danger" aria-live="polite">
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
      className="rounded-ledger border border-hairline bg-surface p-4"
    >
      <div className="flex items-center justify-between mb-3">
        <h3 className="text-sm font-semibold text-ink">Ledger accounts</h3>
        {loading ? (
          <span className="text-xs text-ink-subtle">refreshing…</span>
        ) : null}
      </div>

      <div className="mb-3 rounded-ledger border border-hairline bg-surface-sunken p-3">
        <div className="flex items-center gap-3">
          <span className="section-label">
            Double-entry invariant
          </span>
          <span
            data-testid="invariant-badge"
            className={`inline-flex items-center gap-1.5 rounded-ledger border px-2.5 py-0.5 text-xs font-medium ${
              invariantVariant === "online"
                ? "border-ok bg-ok-quiet text-ok"
                : invariantVariant === "offline"
                ? "border-danger bg-danger-quiet text-danger"
                : "border-warn bg-warn-quiet text-warn"
            }`}
            aria-live="polite"
          >
            {invariantTitle}
          </span>
          <span className="text-xs font-mono text-ink-subtle">
            net_sum_minor={netSum === null ? "—" : netSum.toLocaleString()}
          </span>
        </div>
      </div>

      <div className="overflow-x-auto">
        <table className="w-full min-w-[560px] text-sm text-left border-collapse">
          <thead>
            <tr className="border-b border-hairline">
              <th scope="col" className="pb-2 pl-3 pr-3 section-label">
                Account ID
              </th>
              <th scope="col" className="pb-2 pl-3 pr-3 section-label">
                Currency
              </th>
              <th scope="col" className="pb-2 pl-3 pr-3 section-label">
                Kind
              </th>
              <th scope="col" className="ledger-spine pb-2 pl-4 pr-3 section-label text-right">
                Balance (minor)
              </th>
              <th scope="col" className="ledger-spine pb-2 pl-4 pr-3 section-label text-right">
                Version
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-hairline">
            {accounts.length === 0 ? (
              <tr>
                <td colSpan={5} className="p-4 text-center text-sm text-ink-subtle">
                  No accounts yet. Create one with the form above.
                </td>
              </tr>
            ) : (
              accounts.map((account) => (
                <tr key={account.account_id} className="transition-colors hover:bg-surface-sunken">
                  <td className="p-3 text-sm font-medium text-ink">
                    <span
                      className="block max-w-[15rem] truncate font-mono"
                      title={account.account_id}
                    >
                      {account.account_id}
                    </span>
                  </td>
                  <td className="whitespace-nowrap p-3 font-mono text-sm text-ink-muted">
                    {account.currency}
                  </td>
                  <td className="whitespace-nowrap p-3 text-sm text-ink-muted">
                    {kindLabel(account.kind)}
                  </td>
                  <td className="ledger-spine whitespace-nowrap p-3 pl-4 text-right font-mono text-sm text-ink">
                    {account.balance_minor.toLocaleString()}
                  </td>
                  <td className="ledger-spine whitespace-nowrap p-3 pl-4 text-right font-mono text-sm text-ink-subtle">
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
