import type { Metadata } from "next";
import "./globals.css";

export const metadata: Metadata = {
  title: "ChronosLedger Console",
  description: "ChronosLedger interactive web console — ledger, WAL replay verification, benchmarks, and anomaly forensics.",
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en">
      <body>{children}</body>
    </html>
  );
}
