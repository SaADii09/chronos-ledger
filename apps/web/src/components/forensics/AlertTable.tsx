"use client";

import { Alert } from "@/lib/types";

const SEVERITY_STYLE: Record<
  Alert["severity"],
  { bg: string; text: string; border: string }
> = {
  low: { bg: "bg-info-quiet", text: "text-info", border: "border-info" },
  medium: { bg: "bg-warn-quiet", text: "text-warn", border: "border-warn" },
  high: { bg: "bg-danger-quiet", text: "text-danger", border: "border-danger" },
};

interface AlertTableProps {
  alerts: Alert[];
}

export function AlertTable({ alerts }: AlertTableProps) {
  return (
    /* Overflow wrapper: the table keeps its ledger column widths (min-w) and
       scrolls inside this div instead of overflowing the document at 375px. */
    <div className="w-full max-w-full overflow-x-auto">
      <table
        data-testid="forensics-alerts-table"
        className="w-full min-w-[540px] border-collapse border border-hairline text-left"
        aria-label="Flagged anomaly alerts"
      >
        <thead>
          <tr>
            <th
              scope="col"
              className="section-label border-b border-hairline-strong bg-surface-sunken px-3 pb-2 pt-2 font-medium"
            >
              Transfer ID
            </th>
            <th
              scope="col"
              className="section-label border-b border-hairline-strong bg-surface-sunken px-3 pb-2 pt-2 font-medium"
            >
              Severity
            </th>
            <th
              scope="col"
              className="section-label border-b border-hairline-strong bg-surface-sunken px-3 pb-2 pt-2 font-medium"
            >
              Risk Score
            </th>
            <th
              scope="col"
              className="section-label border-b border-hairline-strong bg-surface-sunken px-3 pb-2 pt-2 font-medium"
            >
              Reasons
            </th>
          </tr>
        </thead>
        <tbody>
          {alerts.length === 0 ? (
            <tr>
              <td colSpan={4} className="px-3 py-4 text-center text-xs text-ink-subtle">
                No alerts — no rule fired on this batch.
              </td>
            </tr>
          ) : (
            alerts.map((alert) => {
              const style = SEVERITY_STYLE[alert.severity];
              return (
                <tr key={alert.transfer_id} className="ledger-row hover:bg-surface-sunken">
                  <td className="px-3 py-2 font-mono text-xs text-ink">
                    {alert.transfer_id}
                  </td>
                  <td className="px-3 py-2 text-xs">
                    <span
                      className={`inline-flex items-center rounded-ledger border px-2 py-0.5 text-xs font-medium ${style.border} ${style.bg} ${style.text}`}
                    >
                      {alert.severity}
                    </span>
                  </td>
                  <td className="px-3 py-2 font-mono text-xs text-ink-muted">
                    {alert.risk_score}
                  </td>
                  <td className="break-words px-3 py-2 text-xs text-ink-subtle">
                    {alert.reasons.join(", ")}
                  </td>
                </tr>
              );
            })
          )}
        </tbody>
      </table>
    </div>
  );
}
