import { HealthBanner } from "@/components/HealthBanner";

const sections = [
  { id: "ledger", title: "Live Ledger & Chaos Trigger" },
  { id: "wal", title: "WAL Crash-Replay Verifier" },
  { id: "benchmarks", title: "Benchmark Visualization" },
  { id: "forensics", title: "Anomaly Forensics" },
];

export default function Home() {
  return (
    <main className="mx-auto max-w-6xl px-4 py-8">
      <HealthBanner />

      {sections.map((section) => (
        <section key={section.id} id={section.id} className="mt-10">
          <h2 className="text-lg font-semibold text-slate-900">
            {section.title}
          </h2>
          <p className="mt-1 text-sm text-slate-500">
            Panel content composed in Step 6, Task 6.
          </p>
        </section>
      ))}
    </main>
  );
}
