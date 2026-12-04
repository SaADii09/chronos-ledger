'use client';

export interface StatusPillProps {
  status: "checking" | "online" | "offline";
  label?: string;
  className?: string;
}

export function StatusPill({ status, label, className }: StatusPillProps) {
  const variants: Record<string, string> = {
    checking: "bg-amber-100 text-amber-800 border-amber-200",
    online: "bg-green-100 text-green-800 border-green-200",
    offline: "bg-red-100 text-red-800 border-red-200",
  };

  return (
    <span
      className={[
        "inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-xs font-medium",
        variants[status],
        className,
      ].filter(Boolean).join(" ")}
    >
      <span
        className="flex h-1.5 w-1.5 rounded-full"
        style={{
          backgroundColor:
            status === "online"
              ? "#16a34a"
              : status === "offline"
                ? "#dc2626"
                : "#d97706",
        }}
        aria-hidden="true"
      />
      {label ?? status.toUpperCase()}
    </span>
  );
}
