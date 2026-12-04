import { HealthBanner } from "@/components/HealthBanner";
import { LedgerSection } from "@/components/ledger/LedgerSection";
import { WalSection } from "@/components/wal/WalSection";
import { BenchmarkSection } from "@/components/benchmarks/BenchmarkSection";
import { ForensicsSection } from "@/components/forensics/ForensicsSection";

export default function Home() {
  return (
    <main className="mx-auto max-w-6xl px-4 py-8">
      <HealthBanner />

      <section id="ledger" className="mt-10">
        <LedgerSection />
      </section>

      <section id="wal" className="mt-10">
        <WalSection />
      </section>

      <section id="benchmarks" className="mt-10">
        <BenchmarkSection />
      </section>

      <section id="forensics" className="mt-10">
        <ForensicsSection />
      </section>
    </main>
  );
}