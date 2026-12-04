export const NEXT_PUBLIC_LEDGER_URL = (
  process.env.NEXT_PUBLIC_LEDGER_URL || "http://127.0.0.1:8080"
).replace(/\/+$/, "");

export const NEXT_PUBLIC_FORENSICS_URL = (
  process.env.NEXT_PUBLIC_FORENSICS_URL || "http://127.0.0.1:8000"
).replace(/\/+$/, "");
