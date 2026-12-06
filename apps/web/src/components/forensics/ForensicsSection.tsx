/**
 * Section shell for the Anomaly Forensics panel.
 *
 * Ownership: Step 6 Task 5 owns this file. Composes ForensicsPanel and
 * AlertTable under the existing heading, plus an honest one-line description
 * of the four detectors (read from services/forensics-py/app/detector.py).
 * No other task edits this file.
 */
import { ForensicsPanel } from "./ForensicsPanel";

export function ForensicsSection() {
  return (
    <div>
      <h2 className="font-display text-xl text-ink">
        Anomaly Forensics
      </h2>
      <p className="mt-1 text-sm text-ink-muted">
        Runs the forensics service&rsquo;s four pure rule detectors over a
        sample stream or a custom batch: velocity bursts (too many debits from
        one account in a 60s window), structuring (3+ debits just below the
        $10,000 reporting threshold in one UTC day), round-amount spikes
        (5+ exact $1,000-multiple debits in one UTC day), and ping-pong loops
        (3+ circular A&rarr;B / B&rarr;A cycles between an account pair). One
        merged alert per flagged transfer shows the union of rule reasons and
        the highest risk score.
      </p>
      <div className="mt-5">
        <ForensicsPanel />
      </div>
    </div>
  );
}
