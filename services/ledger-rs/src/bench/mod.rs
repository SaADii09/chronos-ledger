//! Benchmark harness scaffold shared by the Step 4 benchmark modes.
//!
//! Composition:
//! * [`prng`] — deterministic integer-only SplitMix64 workload generator;
//! * [`stats`] — per-run percentiles/throughput and multi-run aggregation;
//! * [`schema`] — the `benchmarks/results.json` output schema
//!   (`BENCHMARKS.md` §4) plus best-effort environment capture.
//!
//! Rules enforced by this scaffold (from `BENCHMARKS.md` and the Step 4
//! plan):
//! * every reported number comes from a real measured run — nothing here
//!   fabricates, extrapolates, or copies reference numbers;
//! * statistics use `f64` but never touch ledger arithmetic (the ledger
//!   stays integer minor units; see the crate-level docs in `lib.rs`);
//! * the PRNG is seeded and reproducible so cells are comparable;
//! * the results schema mirrors `BENCHMARKS.md` §4 field-for-field.

pub mod mode_a;
pub mod mode_bc;
pub mod prng;
pub mod replay_bench;
pub mod report;
pub mod schema;
pub mod stats;
pub mod workloads;

pub use mode_a::{run_mode_a, ModeAResult};
pub use mode_bc::{run_mode_b, run_mode_c, ModeBCResult};
pub use prng::*;
pub use replay_bench::run_replay_benchmark;
pub use report::{render_report, write_report, write_results};
pub use schema::*;
pub use stats::*;
pub use workloads::{run_matrix, uniform_selector, zipfian_selector};

/// Selects the `(debit, credit)` account **index** pair for one transfer.
///
/// Workload generators (Task 4) are plain functions of this type:
/// `uniform_selector` draws both indexes from the full account range, while
/// `zipfian_selector` biases draws toward the hot accounts. Being a plain
/// `fn` pointer keeps the shared scaffold dependency-free — the type is
/// declared here so Task 2 compiles against it before Task 4 exists.
pub type AccountSelector = fn(&mut BenchRng) -> (usize, usize);
