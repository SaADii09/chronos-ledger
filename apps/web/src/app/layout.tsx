import type { Metadata } from "next";
import "./globals.css";
import { ConsoleHeader } from "@/components/layout/ConsoleHeader";
import { ConsoleFooter } from "@/components/layout/ConsoleFooter";

export const metadata: Metadata = {
  title: "ChronosLedger Console",
  description: "ChronosLedger interactive web console — ledger, WAL replay verification, benchmarks, and anomaly forensics.",
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en">
      <body>
        <ConsoleHeader />
        {children}
        <ConsoleFooter />
      </body>
    </html>
  );
}
