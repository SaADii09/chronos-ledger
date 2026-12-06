/**
 * Home — the console page as a ledger document.
 *
 * Task #23 Stage 2: the four sections keep their ids, their order and their
 * components (the E2E suite anchors on #ledger/#wal/#benchmarks/#forensics),
 * but the uniform `mt-10` stack is replaced by a ledger rhythm: hairline
 * rules, folio eyebrows (section-label), and a hero band on #wal — the WAL
 * crash-replay proof is this project's signature artefact and now reads as
 * one. Presentation only; no logic, state or data-fetching changes.
 */
import { HealthBanner } from "@/components/HealthBanner";
import { LedgerSection } from "@/components/ledger/LedgerSection";
import { WalSection } from "@/components/wal/WalSection";
import { BenchmarkSection } from "@/components/benchmarks/BenchmarkSection";
import { ForensicsSection } from "@/components/forensics/ForensicsSection";

export default function Home() {
  return (
    <main className="mx-auto max-w-6xl px-4 pb-16 sm:px-6 sm:pb-20">
      <HealthBanner />

      {/* 01 — the live double-entry core. Deliberately compact so the WAL
          proof below carries the page. */}
      <section id="ledger" className="ledger-rule mt-10 pt-8">
        <p className="section-label">
          <span className="text-accent-strong">01</span>
          <span aria-hidden="true" className="px-2 text-hairline-strong">
            ·
          </span>
          Double-Entry Core
        </p>
        <div className="mt-5">
          <LedgerSection />
        </div>
      </section>

      {/* 02 — the hero: a surface plate framed by hairlines, bullion rule on
          the left rail, ledger-spine margin rule along the replay column. */}
      <section id="wal" className="mt-12 border-y border-hairline bg-surface">
        <div className="grid gap-8 py-10 sm:py-12 lg:grid-cols-[18rem_minmax(0,1fr)] lg:gap-0">
          <div className="lg:pr-12">
            <div aria-hidden="true" className="h-0.5 w-14 bg-accent" />
            <p className="section-label mt-4">
              <span className="text-accent-strong">02</span>
              <span aria-hidden="true" className="px-2 text-hairline-strong">
                ·
              </span>
              Crash-Replay Proof
            </p>
            <p className="mt-4 max-w-[18rem] text-sm leading-relaxed text-ink">
              Prove crash recovery: replay the WAL, rebuild the shadow engine,
              compare the hashes.
            </p>
          </div>
          <div className="ledger-spine pl-5 sm:pl-6 lg:pl-12">
            <WalSection />
          </div>
        </div>
      </section>

      {/* 03 — measured throughput, kept apart from the reference bands. */}
      <section id="benchmarks" className="ledger-rule mt-12 pt-10">
        <p className="section-label">
          <span className="text-accent-strong">03</span>
          <span aria-hidden="true" className="px-2 text-hairline-strong">
            ·
          </span>
          Measured Throughput
        </p>
        <div className="mt-5">
          <BenchmarkSection />
        </div>
      </section>

      {/* 04 — detector output over the transfer stream. */}
      <section id="forensics" className="ledger-rule mt-12 pt-10">
        <p className="section-label">
          <span className="text-accent-strong">04</span>
          <span aria-hidden="true" className="px-2 text-hairline-strong">
            ·
          </span>
          Detector Output
        </p>
        <div className="mt-5">
          <ForensicsSection />
        </div>
      </section>
    </main>
  );
}
