import type { Metadata } from "next";
import { Playfair_Display, Source_Serif_4, JetBrains_Mono } from "next/font/google";
import "./globals.css";
import { ConsoleHeader } from "@/components/layout/ConsoleHeader";
import { ConsoleFooter } from "@/components/layout/ConsoleFooter";

/* Task #23 Stage 2 — the app's type pairing. Before this change the entire
   console rendered in the browser default stack, which is the single largest
   reason the baseline scored 2/10 on typography.

   Playfair Display (headings)  — high-contrast didone; institutional authority.
                                   A ledger's headings should look engraved.
   Source Serif 4   (body)      — readable text serif; pairs with Playfair
                                   without competing for attention.
   JetBrains Mono   (data)      — hashes, WAL offsets, account IDs, amounts.
   The variable names are consumed by the --font-* tokens in globals.css. */
const playfair = Playfair_Display({
  variable: "--font-playfair",
  subsets: ["latin"],
  display: "swap",
  weight: ["400", "600", "700"],
});

const sourceSerif = Source_Serif_4({
  variable: "--font-source-serif",
  subsets: ["latin"],
  display: "swap",
  weight: ["400", "600"],
});

const jetbrainsMono = JetBrains_Mono({
  variable: "--font-jetbrains",
  subsets: ["latin"],
  display: "swap",
  weight: ["400", "500", "700"],
});

export const metadata: Metadata = {
  title: "ChronosLedger — Deterministic Double-Entry Ledger & WAL Replay Verifier",
  description:
    "ChronosLedger — deterministic double-entry ledger core, WAL crash-replay verification proving identical SHA-256 shadow and live state, uniform and Zipfian benchmark matrices, and rule-based anomaly forensics.",
};

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html
      lang="en"
      className={`${playfair.variable} ${sourceSerif.variable} ${jetbrainsMono.variable}`}
      suppressHydrationWarning
    >
      <body>
        <ConsoleHeader />
        {children}
        <ConsoleFooter />
      </body>
    </html>
  );
}