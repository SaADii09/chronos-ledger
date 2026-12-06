/**
 * Section shell for the WAL Crash-Replay Verifier panel.
 *
 * Ownership: Step 6 Task 3 composes ReplayVerifierPanel and StateHashDisplay
 * under the existing heading. No other task edits this file.
 */
import { ReplayVerifierPanel } from "./ReplayVerifierPanel";
import { StateHashDisplay } from "./StateHashDisplay";

export function WalSection() {
  return (
    <div>
      <h2 className="font-display text-xl text-ink">
        WAL Crash-Replay Verifier
      </h2>
      <p className="mt-1 text-sm text-ink-muted">
        The ledger appends every committed transfer to a write-ahead log
        (WAL) as deterministic frames: a sequence number, a CRC-32, and a
        payload. On crash recovery the WAL is replayed into a fresh shadow
        engine, which rebuilds ledger state from those frames. The rebuilt
        shadow state SHA-256 is then compared against the live engine state
        hash — if they match, crash recovery is sound; if they diverge,
        the WAL or engine state is inconsistent.
      </p>
      <div className="mt-5 space-y-5">
        <ReplayVerifierPanel />
        <StateHashDisplay />
      </div>
    </div>
  );
}
