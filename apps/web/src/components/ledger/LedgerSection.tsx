/**
 * Section shell for the Live Ledger & Chaos Trigger panel.
 *
 * Ownership: Step 6 Task 2 owns this file. Composes LiveLedgerPanel under
 * the existing heading.
 */
import { LiveLedgerPanel } from "./LiveLedgerPanel";

export function LedgerSection() {
  return (
    <div>
      <h2 className="text-lg font-semibold text-slate-900">
        Live Ledger & Chaos Trigger
      </h2>
      <LiveLedgerPanel />
    </div>
  );
}
