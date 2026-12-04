"use client";

import { Alert } from "@/lib/types";

const SEVERITY_STYLE: Record<
  Alert["severity"],
  { bg: string; text: string; border: string }
> = {
  low: { bg: "bg-blue-50", text: "text-blue-800", border: "border-blue-200" },
  medium: { bg: "bg-amber-50", text: "text-amber-800", border: "border-amber-200" },
  high: { bg: "bg-red-50", text: "text-red-800", border: "border-red-200" },
};

interface AlertTableProps {
  alerts: Alert[];
}

export function AlertTable({ alerts }: AlertTableProps) {
  return (
    <table
      data-testid="forensics-alerts-table"
      className="w-full text-left border-collapse border border-slate-200 rounded-md"
      aria-label="Flagged anomaly alerts"
    >
      <thead>
        <tr className="text-xs text-slate-500 uppercase tracking-wider">
          <th scope="col" className="pb-2 pr-2 text-slate-900 font-medium">
            Transfer ID
          </th>
          <th scope="col" className="pb-2 text-slate-900 font-medium">
            Severity
          </th>
          <th scope="col" className="pb-2 text-slate-900 font-medium">
            Risk Score
          </th>
          <th scope="col" className="pb-2 text-slate-900 font-medium">
            Reasons
          </th>
        </tr>
      </thead>
      <tbody>
        {alerts.length === 0 ? (
          <tr>
            <td colSpan={4} className="py-4 text-xs text-slate-500 text-center">
              No alerts — no rule fired on this batch.
            </td>
          </tr>
        ) : (
          alerts.map((alert) => {
            const style = SEVERITY_STYLE[alert.severity];
            return (
              <tr
                key={alert.transfer_id}
                className="border-b border-slate-100 hover:bg-slate-50"
              >
                <td className="py-2 text-xs font-mono text-slate-900">
                  {alert.transfer_id}
                </td>
                <td className="py-2 text-xs">
                  <span
                    className={`inline-flex items-center rounded-md border px-2 py-0.5 text-xs font-medium ${style.border} ${style.bg} ${style.text}`}
                  >
                    {alert.severity}
                  </span>
                </td>
                <td className="py-2 text-xs font-mono text-slate-700">
                  {alert.risk_score}
                </td>
                <td className="py-2 text-xs text-slate-600 break-words">
                  {alert.reasons.join(", ")}
                </td>
              </tr>
            );
          })
        )}
      </tbody>
    </table>
  );
}
