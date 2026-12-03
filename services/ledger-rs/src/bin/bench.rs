//! ChronosLedger benchmark CLI — **stub** (Task 1 of the Step 4 plan).
//!
//! Only the harness scaffold exists so far: this binary prints usage and
//! exits 0. Task 6 replaces this file with the real CLI
//! (`--mode all|a|b|c|replay`, `--accounts`, `--transfers`,
//! `--concurrency`, `--runs`, `--warmup-transfers`, `--out
//! benchmarks/results.json`) driving [`ledger_rs::bench`].

#![forbid(unsafe_code)]

/// Usage text for the (not yet implemented) benchmark CLI.
const USAGE: &str = "\
bench — ChronosLedger benchmark harness (scaffold stub; full CLI lands in Task 6)

Usage:
    bench [--mode <all|a|b|c|replay>]  benchmark mode to run (default: all)
          [--accounts <n>]            accounts per workload (default: 10000)
          [--transfers <n>]           measured transfers per cell (default: 100000)
          [--concurrency <a,b,c>]     concurrency levels (default: 16,64,128)
          [--runs <n>]                measured runs per cell (default: 3)
          [--warmup-transfers <n>]    discarded warm-up transfers (default: 10000)
          [--seed <n>]                 deterministic workload seed
          [--out <path>]              results output (default: benchmarks/results.json)
          [--help]                    print this message

This build contains only the scaffold (ledger_rs::bench: PRNG, statistics,
results schema, environment capture); running benchmark modes is not
implemented yet.
";

fn main() {
    print!("{USAGE}");
}
