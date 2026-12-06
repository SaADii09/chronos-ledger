'use client';

export interface StatusPillProps {
  status: "checking" | "online" | "offline";
  label?: string;
  className?: string;
}

/**
 * Ledger status stamp (Task #23 Stage 2). Square-cornered, hairline-bordered,
 * mono uppercase — a stamp pressed into the ledger, not a rounded pill. The
 * square marker keeps a non-text channel for state (colour-vision-safe
 * pairing: marker + word share the same severity ink), and the whole stamp
 * stays ≤ ~28px tall so it reads as a stamp in a status strip.
 */
export function StatusPill({ status, label, className }: StatusPillProps) {
  const variants: Record<string, string> = {
    checking: "border-warn bg-warn-quiet text-warn",
    online: "border-ok bg-ok-quiet text-ok",
    offline: "border-danger bg-danger-quiet text-danger",
  };
  const variant = variants[status] ?? "border-hairline-strong bg-surface-sunken text-ink-muted";

  return (
    <span
      className={[
        "inline-flex items-center gap-1.5 rounded-ledger border px-1.5 py-0.5 font-mono text-[0.6875rem] font-semibold uppercase leading-none tracking-wider",
        variant,
        className,
      ].filter(Boolean).join(" ")}
    >
      <span className="h-1.5 w-1.5 bg-current" aria-hidden="true" />
      {label ?? status.toUpperCase()}
    </span>
  );
}
