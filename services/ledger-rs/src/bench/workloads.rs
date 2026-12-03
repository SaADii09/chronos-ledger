//! Workload generators and the benchmark matrix runner (Step 4, Task 4).
//!
//! ## What lives here
//!
//! * [`uniform_selector`] and [`zipfian_selector`] — the two
//!   [`AccountSelector`] workloads of `BENCHMARKS.md` §2, drawn over the
//!   canonical 10,000-account population;
//! * [`Workload`] — the descriptor of one workload cell (label + account
//!   population + hot set), used for entry shape and seed derivation;
//! * [`run_matrix`] — the matrix runner that drives every
//!   (mode × workload × concurrency) cell, `runs_per_cell` measured runs each,
//!   and folds them into [`RunsSummary`] plus the `measured` JSON entries of
//!   `BENCHMARKS.md` §4;
//! * [`cell_seed`] — the deterministic per-cell workload seed.
//!
//! ## Hand-offs from the mode implementers (respected, never re-implemented)
//!
//! * **Funding.** Accounts are seeded by the mode under test, not here: Mode A
//!   seeds zero-sum funded pairs into its own scratch SQLite database and
//!   Modes B/C register zero-balance accounts and fund them with durable WAL
//!   frames written by `commit_transfer_with_wal`. The matrix never seeds an
//!   account itself and never pre-balances the ledger, because a minor unit
//!   that did not travel through the mode's own commit path would not be a
//!   measurement.
//! * **Funding frames are setup, not workload.** Both modes fund before the
//!   measured window and report the measured phase only, so no funding frame
//!   can inflate or deflate a reported number.
//! * **Mode B has no batch knobs to report.** Its writer knobs come from the
//!   service `Settings` defaults (256 frames / 100 µs), so Mode B entries carry
//!   `"batch_config": null` and only Mode C reports an explicit config.
//! * **Skew ceiling.** `ZIPFIAN_HOT_SHARE_BASIS_POINTS` is exactly the 80%
//!   the mode funding is sized for (4/5 of the debit volume in 5 accounts with
//!   headroom). A hotter selector would show up as real
//!   [`StatsSummary::errors`], which is the designed signal — never silently
//!   compensated here.
//!
//! ## Honesty rules
//!
//! * Every published number comes from a real measured run of the real code
//!   path; the runner only aggregates and re-shapes what the modes reported.
//! * `f64` is used for statistics only (throughput and percentiles); no
//!   ledger arithmetic touches floating point (the ledger stays integer minor
//!   units).
//! * A non-finite statistic is a bug, not a number: it fails the cell instead
//!   of being written as `null` into the results file.
//! * The workload PRNG ([`BenchRng`]) is integer-only and seeded per cell, so
//!   a cell replays its exact account sequence run after run.

use serde_json::{Map, Value};

use crate::bench::mode_a::{run_mode_a, BenchError};
use crate::bench::mode_bc::{run_mode_b, run_mode_c, ModeError};
use crate::bench::{AccountSelector, BenchRng, MeasuredResults, RunsSummary, StatsSummary};

// ---------------------------------------------------------------------------
// canonical matrix parameters (the numbers BENCHMARKS.md §2 and §4 pin down)
// ---------------------------------------------------------------------------

/// Canonical mode label of a Mode A run. Modes B and C single-source theirs
/// from [`crate::bench::mode_bc`] (`MODE_B_LABEL` / `MODE_C_LABEL`).
pub const MODE_A_LABEL: &str = "mode_a";

/// Account population every matrix cell transfers across: `BENCHMARKS.md` §2
/// "10,000 accounts" is the **account** count (the transfer count per cell is
/// [`DEFAULT_TRANSFERS_PER_CELL`]).
pub const MATRIX_ACCOUNTS: usize = 10_000;

/// Number of hot treasury/merchant accounts in the Zipfian workload.
pub const ZIPFIAN_HOT_ACCOUNTS: usize = 5;

/// Share of draws the hot set receives, in integer basis points
/// (`8_000` bp == 80%): `BENCHMARKS.md` §2 "80% of transfers hit top 5 hot
/// accounts", and exactly the skew the modes' funding is sized against
/// (4/5 of the debit volume in 5 accounts, with headroom).
pub const ZIPFIAN_HOT_SHARE_BASIS_POINTS: usize = 8_000;

/// Denominator of the integer split: the hot/cold decision is made in basis
/// points, never with a float.
const BASIS_POINTS: usize = 10_000;

/// Transfers each cell drives per measured run.
pub const DEFAULT_TRANSFERS_PER_CELL: usize = 100_000;

/// Measured runs per cell, aggregated into [`RunsSummary`]
/// (mean/median/stdev/best).
pub const DEFAULT_RUNS_PER_CELL: usize = 3;

/// Concurrency levels every mode is measured at (`BENCHMARKS.md` §2).
pub const DEFAULT_CONCURRENCY: &[usize] = &[16, 64, 128];

/// Group-commit variants Mode C measures: `(batch_max, window_us)`. `(1, 0)`
/// is the per-frame-sync floor, `(1024, 1000)` the deep-batch end of the
/// tradeoff surface; each variant runs with its own engine, writer and log.
pub const MATRIX_BATCH_CONFIGS: &[(usize, u64)] = &[(1, 0), (64, 100), (256, 100), (1_024, 1_000)];

/// Root every per-cell seed is derived from. Fixed, so a whole matrix is
/// replayable; individual cells diverge through [`mix_seed`] below.
pub const MATRIX_SEED: u64 = 0x5EED_2026_1204;

/// Honest backend label of Modes B and C.
///
/// Those modes drive no SQL database at all — they commit through the
/// in-memory Rust engine and an append-only WAL file — so they must not borrow
/// Mode A's `sqlite_fallback` (which would claim a backend they never touched).
/// Mode A's entry label, by contrast, comes from the mode's own result.
pub const MODE_BC_DB_BACKEND_LABEL: &str = "engine_wal";

// ---------------------------------------------------------------------------
// workload generators
// ---------------------------------------------------------------------------

/// Draws the `(debit, credit)` index pair of one transfer uniformly over the
/// canonical [`MATRIX_ACCOUNTS`]-account population: both legs are drawn from
/// the full range, so no account is hot and no account is starved.
pub fn uniform_selector(rng: &mut BenchRng) -> (usize, usize) {
    uniform_pair(rng, MATRIX_ACCOUNTS)
}

/// Draws the `(debit, credit)` index pair of one transfer from the canonical
/// [`MATRIX_ACCOUNTS`]-account population with the documented Zipfian skew:
/// `ZIPFIAN_HOT_SHARE_BASIS_POINTS` of every draw lands on the first
/// `ZIPFIAN_HOT_ACCOUNTS` accounts, the rest spreads over the remaining ones.
///
/// The skew is applied to **both** legs (a hot account is debited *and*
/// credited ~80% of the time), which is what `BENCHMARKS.md` §2 describes and
/// what the mode funding survives. The hot set is `0..hot` so the skew is
/// reproducible and visible in the reported account ids.
pub fn zipfian_selector(rng: &mut BenchRng) -> (usize, usize) {
    zipfian_pair(rng, MATRIX_ACCOUNTS, ZIPFIAN_HOT_ACCOUNTS)
}

/// Uniform `(debit, credit)` pair over `accounts` accounts — the shared core
/// of [`uniform_selector`], parameterized so the same generator can drive a
/// scaled-down run.
fn uniform_pair(rng: &mut BenchRng, accounts: usize) -> (usize, usize) {
    let debit = rng.next_usize(accounts);
    (debit, distinct_credit(rng, debit, accounts))
}

/// Zipfian `(debit, credit)` pair over `accounts` accounts with `hot` hot
/// accounts taking `ZIPFIAN_HOT_SHARE_BASIS_POINTS` of the draws — the shared
/// core of [`zipfian_selector`].
///
/// Both legs are drawn from the same skewed population: a hot account is
/// debited *and* credited ~80% of the time, which is the workload
/// `BENCHMARKS.md` §2 describes ("80% of transfers hit top 5 hot accounts") and
/// the one the mode funding is sized for.
fn zipfian_pair(rng: &mut BenchRng, accounts: usize, hot: usize) -> (usize, usize) {
    let debit = skewed_index(rng, accounts, hot);
    let credit = skewed_distinct_credit(rng, debit, accounts, hot);
    (debit, credit)
}

/// One index drawn from the skewed population: an integer basis-point gate
/// decides hot vs. cold, then the hot set (or the cold remainder) is drawn
/// uniformly. Never uses floating point.
///
/// `hot` is clamped to `accounts` and a population of one account is all-hot
/// by definition, so any account count is a valid input.
fn skewed_index(rng: &mut BenchRng, accounts: usize, hot: usize) -> usize {
    if accounts == 0 {
        return 0;
    }
    let hot = hot.min(accounts);
    if hot == accounts {
        return rng.next_usize(accounts);
    }
    let draw = rng.next_usize(BASIS_POINTS);
    if draw < ZIPFIAN_HOT_SHARE_BASIS_POINTS {
        rng.next_usize(hot)
    } else {
        // The cold remainder only: drawing from the whole range would leak
        // extra hits onto the hot accounts and inflate the skew past 80%.
        hot + rng.next_usize(accounts - hot)
    }
}

/// The credit leg of a uniform pair, distinct from `debit`.
///
/// Every mode counts a self-transfer as an error, so the workload repairs the
/// rare collision (`1 / accounts` per selection) by advancing the credit index
/// instead of emitting an invalid selection as the norm. A population of fewer
/// than two accounts has no distinct account at all and returns `0` — the
/// documented degenerate, which the modes reject before a transfer is drawn.
fn distinct_credit(rng: &mut BenchRng, debit: usize, accounts: usize) -> usize {
    if accounts < 2 {
        return 0;
    }
    let credit = rng.next_usize(accounts);
    if credit == debit {
        (credit + 1) % accounts
    } else {
        credit
    }
}

/// The credit leg of a skewed pair: a fresh skewed draw, distinct from
/// `debit`.
///
/// Re-drawing (rather than nudging the colliding index) keeps the credit leg
/// skewed: nudging a hot index up by one would move it out of the hot set and
/// quietly erode the documented 80%. The collision probability is `1/accounts`
/// per selection, so a handful of attempts is decisive; the uniform fallback
/// after them only exists so the loop can never spin.
fn skewed_distinct_credit(rng: &mut BenchRng, debit: usize, accounts: usize, hot: usize) -> usize {
    if accounts < 2 {
        return 0;
    }
    for _ in 0..8 {
        let credit = skewed_index(rng, accounts, hot);
        if credit != debit {
            return credit;
        }
    }
    distinct_credit(rng, debit, accounts)
}

// ---------------------------------------------------------------------------
// workload + mode descriptors
// ---------------------------------------------------------------------------

/// The mode under test in one matrix cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BenchmarkMode {
    /// Naive per-transfer row-locking baseline (SQLite fallback).
    A,
    /// The real engine, one WAL commit per transfer.
    B,
    /// The real engine, group-commit variants under test.
    C,
}

impl BenchmarkMode {
    /// The canonical mode label published in each measured entry.
    pub fn label(self) -> &'static str {
        match self {
            BenchmarkMode::A => MODE_A_LABEL,
            BenchmarkMode::B => crate::bench::mode_bc::MODE_B_LABEL,
            BenchmarkMode::C => crate::bench::mode_bc::MODE_C_LABEL,
        }
    }
}

/// One workload of the matrix: its `BENCHMARKS.md` §4 key name plus the
/// population it is drawn over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Workload {
    /// Uniform random selection over `accounts` accounts.
    Uniform {
        /// Size of the account population.
        accounts: usize,
    },
    /// Skewed selection over `accounts` accounts, `hot` of them receiving
    /// `ZIPFIAN_HOT_SHARE_BASIS_POINTS` of the draws.
    Zipfian {
        /// Size of the account population.
        accounts: usize,
        /// Number of hot accounts (the first `hot` indexes).
        hot: usize,
    },
}

impl Workload {
    /// The uniform workload over `accounts`.
    pub const fn uniform(accounts: usize) -> Self {
        Workload::Uniform { accounts }
    }

    /// The Zipfian workload over `accounts` with `hot` hot accounts.
    pub const fn zipfian(accounts: usize, hot: usize) -> Self {
        Workload::Zipfian { accounts, hot }
    }

    /// The `measured` key this workload's entries are published under.
    pub const fn label(&self) -> &'static str {
        match self {
            Workload::Uniform { .. } => "uniform",
            Workload::Zipfian { .. } => "zipfian_skew",
        }
    }

    /// Account population of the workload.
    pub const fn accounts(&self) -> usize {
        match self {
            Workload::Uniform { accounts } | Workload::Zipfian { accounts, .. } => *accounts,
        }
    }
}

// ---------------------------------------------------------------------------
// per-cell seed derivation
// ---------------------------------------------------------------------------

/// FNV-1a style integer mixing of `value` into `state`: no floating point, no
/// hashing dependency, and stable across runs and platforms.
fn mix_seed(state: &mut u64, value: u64) {
    /// FNV-1a 64-bit prime.
    const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;
    *state ^= value;
    *state = state.wrapping_mul(FNV_PRIME);
}

/// Deterministic workload seed of one matrix cell.
///
/// Every distinct (mode, workload, concurrency, batch config) cell gets its
/// own seed, so cells never replay each other's account sequence, while the
/// `runs_per_cell` measured runs of one cell share it: a cell's workload is
/// held fixed across its runs so the spread that is reported is execution
/// spread, not workload spread.
///
/// Seed derivation is integer-only and is finalized through the same SplitMix64
/// mix the workload generator uses ([`BenchRng::next_u64`]).
pub fn cell_seed(
    mode: BenchmarkMode,
    workload: &Workload,
    concurrency: usize,
    batch_config: Option<(usize, u64)>,
) -> u64 {
    // FNV-1a offset basis.
    let mut state = 0xCBF2_9CE4_8422_2325;
    mix_seed(
        &mut state,
        match mode {
            BenchmarkMode::A => 1,
            BenchmarkMode::B => 2,
            BenchmarkMode::C => 3,
        },
    );
    match *workload {
        Workload::Uniform { accounts } => {
            mix_seed(&mut state, 10);
            mix_seed(&mut state, accounts as u64);
        }
        Workload::Zipfian { accounts, hot } => {
            mix_seed(&mut state, 11);
            mix_seed(&mut state, accounts as u64);
            mix_seed(&mut state, hot as u64);
        }
    }
    mix_seed(&mut state, concurrency as u64);
    match batch_config {
        Some((batch_max, window_us)) => {
            mix_seed(&mut state, 100);
            mix_seed(&mut state, batch_max as u64);
            mix_seed(&mut state, window_us);
        }
        None => mix_seed(&mut state, 0),
    }
    BenchRng::from_seed(state ^ MATRIX_SEED).next_u64()
}

// ---------------------------------------------------------------------------
// matrix runner
// ---------------------------------------------------------------------------

/// Failures of a matrix run.
///
/// Per-transfer ledger rejections are **not** failures: the modes count them
/// in [`StatsSummary::errors`] and the entry publishes them. These variants
/// cover a mode that could not measure at all, and a run that broke a contract
/// the matrix refuses to publish through.
#[derive(Debug, thiserror::Error)]
pub enum MatrixError {
    /// A Mode A cell could not produce a measurement.
    #[error("mode A cell [{cell}] failed: {source}")]
    ModeA {
        /// The cell that failed (mode / workload / concurrency / variant).
        cell: String,
        /// The underlying Mode A failure.
        source: BenchError,
    },
    /// A Mode B or Mode C cell could not produce a measurement.
    #[error("mode B/C cell [{cell}] failed: {source}")]
    ModeBC {
        /// The cell that failed (mode / workload / concurrency / variant).
        cell: String,
        /// The underlying Modes B/C failure.
        source: ModeError,
    },
    /// The run finished but violated a contract this runner will not publish
    /// through: a broken conservation invariant, a wrong observation count, a
    /// replayed receipt, or a non-finite statistic.
    #[error("run contract violated in cell [{cell}]: {detail}")]
    Contract {
        /// The cell that violated the contract.
        cell: String,
        /// What was wrong, in words a results-file reader can act on.
        detail: String,
    },
}

/// Everything that identifies one matrix cell: the mode under test, its
/// workload, the concurrency level and the group-commit variant (absent for
/// Modes A and B).
#[derive(Debug, Clone, PartialEq, Eq)]
struct CellSpec {
    /// The mode driven by this cell.
    mode: BenchmarkMode,
    /// The workload the cell draws transfers from.
    workload: Workload,
    /// Worker tasks pulling from one shared claim counter.
    concurrency: usize,
    /// `(batch_max, window_us)` for Mode C; `None` for Modes A and B.
    batch_config: Option<(usize, u64)>,
}

impl CellSpec {
    /// Human-readable cell name, used in every error message.
    fn label(&self) -> String {
        let variant = match self.batch_config {
            Some((batch_max, window_us)) => format!(" batch {batch_max}/{window_us}us"),
            None => String::new(),
        };
        format!(
            "{} / {} / concurrency {}{variant}",
            self.mode.label(),
            self.workload.label(),
            self.concurrency
        )
    }

    /// The cell's deterministic workload seed (see [`cell_seed`]).
    fn seed(&self) -> u64 {
        cell_seed(
            self.mode,
            &self.workload,
            self.concurrency,
            self.batch_config,
        )
    }

    /// The cells of one workload at one concurrency level, in the order they
    /// are reported: Mode A, Mode B, then every Mode C variant in
    /// `batch_configs`.
    fn for_workload(
        workload: Workload,
        concurrency: usize,
        batch_configs: &[(usize, u64)],
    ) -> Vec<Self> {
        let mut cells = vec![
            CellSpec {
                mode: BenchmarkMode::A,
                workload,
                concurrency,
                batch_config: None,
            },
            CellSpec {
                mode: BenchmarkMode::B,
                workload,
                concurrency,
                batch_config: None,
            },
        ];
        for &(batch_max, window_us) in batch_configs {
            cells.push(CellSpec {
                mode: BenchmarkMode::C,
                workload,
                concurrency,
                batch_config: Some((batch_max, window_us)),
            });
        }
        cells
    }
}

/// What one measured run returned: the mode's own backend label, its measured
/// statistics, the account population it actually seeded, and the invariant
/// state it finished with.
#[derive(Debug, Clone)]
struct RunMeasurement {
    /// Canonical backend label of the path this run actually drove.
    db_backend_label: &'static str,
    /// Measured statistics of the concurrent transfer phase.
    summary: StatsSummary,
    /// Accounts the mode seeded (reported by the mode, not by the caller).
    accounts: usize,
    /// `true` when the final balance sum is exactly zero.
    invariant_ok: bool,
    /// The final checked balance sum.
    net_sum_minor: i64,
}

/// Drives every (mode × workload × concurrency) cell of the canonical matrix:
/// [`MATRIX_ACCOUNTS`] accounts, `transfers_per_cell` transfers per run,
/// `runs_per_cell` measured runs per cell, each concurrency level in
/// `concurrency_list`, and every Mode C variant of [`MATRIX_BATCH_CONFIGS`].
///
/// Returns the `measured` section of `benchmarks/results.json`
/// ([`MeasuredResults`]): one entry per cell per workload array. The
/// crash-replay section is deliberately left empty — it belongs to Task 5 and
/// is filled by the caller.
pub async fn run_matrix(
    transfers_per_cell: usize,
    runs_per_cell: usize,
    concurrency_list: &[usize],
) -> Result<MeasuredResults, MatrixError> {
    run_matrix_over(
        MATRIX_ACCOUNTS,
        transfers_per_cell,
        runs_per_cell,
        concurrency_list,
        MATRIX_BATCH_CONFIGS,
        uniform_selector,
        zipfian_selector,
    )
    .await
}

/// The matrix runner over an explicit account population, group-commit
/// variants and selectors.
///
/// [`run_matrix`] is the canonical entry point (10,000 accounts, the four
/// `BENCHMARKS.md` §2 batch variants, the two canonical selectors); this form
/// exists so the runner can be exercised at a fraction of the scale without
/// weakening any assertion. The selectors are passed in rather than derived
/// from `accounts` because an [`AccountSelector`] is a plain function pointer —
/// the population it draws over is part of the function, not an argument it
/// receives.
async fn run_matrix_over(
    accounts: usize,
    transfers_per_cell: usize,
    runs_per_cell: usize,
    concurrency_list: &[usize],
    batch_configs: &[(usize, u64)],
    uniform: AccountSelector,
    zipfian: AccountSelector,
) -> Result<MeasuredResults, MatrixError> {
    if runs_per_cell == 0 {
        return Err(MatrixError::Contract {
            cell: "matrix".to_string(),
            detail: "runs_per_cell is 0: a cell with no measured run has nothing to report"
                .to_string(),
        });
    }

    let mut uniform_entries: Vec<Value> = Vec::new();
    let mut zipfian_entries: Vec<Value> = Vec::new();
    for (workload, selector) in [
        (Workload::uniform(accounts), uniform),
        (Workload::zipfian(accounts, ZIPFIAN_HOT_ACCOUNTS), zipfian),
    ] {
        let workload_label = workload.label();
        for &concurrency in concurrency_list {
            for cell in CellSpec::for_workload(workload, concurrency, batch_configs) {
                let entry =
                    run_cell(&cell, accounts, transfers_per_cell, runs_per_cell, selector).await?;
                match workload_label {
                    "uniform" => uniform_entries.push(entry),
                    _ => zipfian_entries.push(entry),
                }
            }
        }
    }

    Ok(MeasuredResults {
        uniform: uniform_entries,
        zipfian_skew: zipfian_entries,
        // Crash replay is Task 5's section; the matrix leaves it untouched.
        wal_replay: Value::Object(Map::new()),
    })
}

/// Runs one cell: `runs_per_cell` measured runs through the mode under test,
/// aggregated into a single `measured` entry.
async fn run_cell(
    cell: &CellSpec,
    accounts: usize,
    transfers: usize,
    runs_per_cell: usize,
    selector: AccountSelector,
) -> Result<Value, MatrixError> {
    let mut samples: Vec<StatsSummary> = Vec::with_capacity(runs_per_cell);
    let mut errors = 0u64;
    let mut db_backend_label = MODE_BC_DB_BACKEND_LABEL;
    for _run in 0..runs_per_cell {
        let measured = measure_run(cell, accounts, transfers, selector).await?;
        check_run_contract(cell, accounts, transfers, &measured)?;
        errors += measured.summary.errors;
        db_backend_label = measured.db_backend_label;
        samples.push(measured.summary);
    }

    cell_entry(
        cell,
        RunsSummary::from_samples(samples),
        accounts,
        transfers,
        errors,
        db_backend_label,
    )
}

/// Drives one measured run of `cell` through the real mode implementation.
///
/// Setup (account registration and funding) happens inside the mode before
/// the measured window, so no funding frame can inflate or deflate anything
/// reported here.
async fn measure_run(
    cell: &CellSpec,
    accounts: usize,
    transfers: usize,
    selector: AccountSelector,
) -> Result<RunMeasurement, MatrixError> {
    let seed = cell.seed();
    let concurrency = cell.concurrency;
    match cell.mode {
        BenchmarkMode::A => {
            let result = run_mode_a(accounts, transfers, concurrency, seed, selector)
                .await
                .map_err(|source| MatrixError::ModeA {
                    cell: cell.label(),
                    source,
                })?;
            Ok(RunMeasurement {
                // The label comes from the mode: the canonical string of the
                // fallback it really drove, never a borrowed one.
                db_backend_label: result.label,
                summary: result.summary,
                accounts: result.accounts,
                invariant_ok: result.invariant_ok,
                net_sum_minor: result.net_sum_minor,
            })
        }
        BenchmarkMode::B => run_mode_b(accounts, transfers, concurrency, seed, selector)
            .await
            .map(|result| RunMeasurement {
                db_backend_label: MODE_BC_DB_BACKEND_LABEL,
                summary: result.summary,
                accounts: result.accounts,
                invariant_ok: result.invariant_ok,
                net_sum_minor: result.net_sum_minor,
            })
            .map_err(|source| MatrixError::ModeBC {
                cell: cell.label(),
                source,
            }),
        BenchmarkMode::C => {
            let Some((batch_max, window_us)) = cell.batch_config else {
                return Err(MatrixError::Contract {
                    cell: cell.label(),
                    detail: "Mode C cell carries no batch config to measure".to_string(),
                });
            };
            let results = run_mode_c(
                accounts,
                transfers,
                concurrency,
                seed,
                selector,
                &[(batch_max, window_us)],
            )
            .await
            .map_err(|source| MatrixError::ModeBC {
                cell: cell.label(),
                source,
            })?;
            let result = results
                .into_iter()
                .next()
                .ok_or_else(|| MatrixError::Contract {
                    cell: cell.label(),
                    detail: "Mode C returned no measured run".to_string(),
                })?;
            Ok(RunMeasurement {
                db_backend_label: MODE_BC_DB_BACKEND_LABEL,
                summary: result.summary,
                accounts: result.accounts,
                invariant_ok: result.invariant_ok,
                net_sum_minor: result.net_sum_minor,
            })
        }
    }
}

/// Asserts the run-level contract the mode implementations report and the
/// matrix refuses to look past.
///
/// A violated contract fails the cell instead of being published as a
/// statistic: the same discipline the modes themselves apply to a broken
/// conservation invariant.
fn check_run_contract(
    cell: &CellSpec,
    accounts: usize,
    transfers: usize,
    measured: &RunMeasurement,
) -> Result<(), MatrixError> {
    if measured.accounts != accounts {
        return Err(MatrixError::Contract {
            cell: cell.label(),
            detail: format!(
                "the mode seeded {} accounts for a cell that asked for {accounts}; a published count must describe the population that was measured",
                measured.accounts
            ),
        });
    }
    if !measured.invariant_ok || measured.net_sum_minor != 0 {
        return Err(MatrixError::Contract {
            cell: cell.label(),
            detail: format!(
                "conservation invariant violated: checked net sum is {} minor units, expected exactly 0",
                measured.net_sum_minor
            ),
        });
    }
    if measured.summary.count != transfers as u64 {
        return Err(MatrixError::Contract {
            cell: cell.label(),
            detail: format!(
                "the run recorded {} observations for {transfers} transfers; every attempted transfer must be observed",
                measured.summary.count
            ),
        });
    }
    if measured.summary.retries != 0 {
        return Err(MatrixError::Contract {
            cell: cell.label(),
            detail: format!(
                "the workload replayed {} receipts; idempotency keys are unique per (seed, index), so a replay means the workload repeats keys",
                measured.summary.retries
            ),
        });
    }
    Ok(())
}

/// The measured run whose throughput is closest to the cell's median.
///
/// The percentiles a cell publishes come from one real run — the same run the
/// median throughput came from — rather than from averaging percentiles, which
/// would describe no execution that ever happened.
fn representative_sample(runs: &RunsSummary) -> Option<&StatsSummary> {
    runs.samples.iter().min_by(|left, right| {
        (left.tps - runs.median_tps)
            .abs()
            .total_cmp(&(right.tps - runs.median_tps).abs())
    })
}

/// Builds one `measured` entry (`BENCHMARKS.md` §4 shape).
///
/// Field semantics, fixed here because the measured `Value` shapes are owned
/// by this module:
/// * `tps_mean` / `tps_median` / `tps_stdev` — the [`RunsSummary`]
///   aggregation of the cell's per-run TPS (mean, median, population stdev);
/// * `p50_ms` / `p95_ms` / `p99_ms` — the percentiles of the representative
///   (median-throughput) run, so the tail and the headline number describe
///   the same execution;
/// * `errors` — rejected transfers summed over the cell's measured runs
///   (`transfers` is per run), which is the number a results-file reader
///   compares against the funding model;
/// * `runs` — how many measured runs the aggregation covers;
/// * `batch_config` — the Mode C variant, or `null` for Modes A and B.
fn cell_entry(
    cell: &CellSpec,
    runs: RunsSummary,
    accounts: usize,
    transfers: usize,
    errors: u64,
    db_backend_label: &'static str,
) -> Result<Value, MatrixError> {
    let Some(representative) = representative_sample(&runs) else {
        return Err(MatrixError::Contract {
            cell: cell.label(),
            detail: "no representative run: a cell must measure at least once".to_string(),
        });
    };

    let statistics = [
        ("tps_mean", runs.mean_tps),
        ("tps_median", runs.median_tps),
        ("tps_stdev", runs.stdev_tps),
        ("p50_ms", representative.p50_ms),
        ("p95_ms", representative.p95_ms),
        ("p99_ms", representative.p99_ms),
    ];
    for (name, value) in statistics {
        if !value.is_finite() {
            // A NaN or an infinity is a bug, not a number: writing it would
            // also serialize it as JSON `null`, which reads as "unmeasured".
            return Err(MatrixError::Contract {
                cell: cell.label(),
                detail: format!("statistic {name} is {value}, not a finite number"),
            });
        }
    }

    let batch_config = match cell.batch_config {
        Some((batch_max, window_us)) => serde_json::json!({
            "batch_max": batch_max,
            "window_us": window_us,
        }),
        None => Value::Null,
    };

    Ok(serde_json::json!({
        "mode": cell.mode.label(),
        "workload": cell.workload.label(),
        "concurrency": cell.concurrency,
        "batch_config": batch_config,
        "accounts": accounts,
        "transfers": transfers,
        "tps_mean": runs.mean_tps,
        "tps_median": runs.median_tps,
        "tps_stdev": runs.stdev_tps,
        "p50_ms": representative.p50_ms,
        "p95_ms": representative.p95_ms,
        "p99_ms": representative.p99_ms,
        "errors": errors,
        "db_backend_label": db_backend_label,
        "runs": runs.runs,
    }))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// Sample size for the distribution assertions.
    ///
    /// A ±5pp band around an 80% share cannot be established with a small
    /// sample: 100,000 selections (200,000 index draws) puts the standard error
    /// of the share far below one percentage point, so a passing assertion is
    /// evidence about the generator rather than about the sample size.
    const DISTRIBUTION_SELECTIONS: usize = 100_000;

    /// Deterministic seed of the distribution samples.
    const DISTRIBUTION_SEED: u64 = 0x5EED_2104_0117;

    /// Smoke-matrix parameters: an order of magnitude below the real matrix,
    /// while still exercising every mode, both workloads, the run aggregation
    /// and the published entry shape.
    const SMOKE_ACCOUNTS: usize = 200;
    const SMOKE_TRANSFERS: usize = 2_000;
    const SMOKE_CONCURRENCY: &[usize] = &[2];
    /// One group-commit variant: the smoke run proves the Mode C path, it does
    /// not sweep the tradeoff surface (that is the real matrix's job).
    const SMOKE_BATCH_CONFIGS: &[(usize, u64)] = &[(64, 100)];

    /// Wall-clock guard around the whole smoke matrix: generous because every
    /// cell commits with real durability in a debug build, still bounded so a
    /// deadlock fails loudly instead of hanging the suite.
    const SLOW_TEST_TIMEOUT: Duration = Duration::from_secs(300);

    /// The keys `BENCHMARKS.md` §4 entries carry (the measured `Value` shapes
    /// are owned by this module, so the contract is asserted here).
    const REQUIRED_ENTRY_KEYS: &[&str] = &[
        "mode",
        "workload",
        "concurrency",
        "batch_config",
        "accounts",
        "transfers",
        "tps_mean",
        "tps_median",
        "tps_stdev",
        "p50_ms",
        "p95_ms",
        "p99_ms",
        "errors",
        "db_backend_label",
        "runs",
    ];

    /// Counts account selections over `selections` selector calls.
    ///
    /// Returns `(all_legs, debit_legs_only)`: the first vector counts both the
    /// debit and the credit index of every selection, the second counts only
    /// debit legs — the skew the mode funding is sized against is a *debit*
    /// share, so both views are measured.
    fn selection_counts(
        selector: AccountSelector,
        accounts: usize,
        selections: usize,
        seed: u64,
    ) -> (Vec<u64>, Vec<u64>) {
        let mut rng = BenchRng::from_seed(seed);
        let mut all_legs = vec![0u64; accounts];
        let mut debit_legs = vec![0u64; accounts];
        for _ in 0..selections {
            let (debit, credit) = selector(&mut rng);
            all_legs[debit] += 1;
            all_legs[credit] += 1;
            debit_legs[debit] += 1;
        }
        assert_eq!(
            all_legs.iter().sum::<u64>(),
            2 * selections as u64,
            "both legs of every selection must be counted"
        );
        assert_eq!(
            debit_legs.iter().sum::<u64>(),
            selections as u64,
            "every selection contributes exactly one debit leg"
        );
        (all_legs, debit_legs)
    }

    /// Share of `counts` accounted for by the first `hot` accounts, in integer
    /// basis points (10,000 bp == 100%).
    fn share_basis_points(counts: &[u64], hot: usize, total: u64) -> u64 {
        let hot_hits: u64 = counts.iter().take(hot).sum();
        hot_hits * 10_000 / total
    }

    /// A selector bound to the smoke workload's account population: the public
    /// selectors are fixed to the canonical 10,000-account matrix, so the
    /// smaller smoke run goes through the same shared pair-building core.
    fn smoke_uniform_selector(rng: &mut BenchRng) -> (usize, usize) {
        uniform_pair(rng, SMOKE_ACCOUNTS)
    }

    /// Zipfian pair over the smoke population (same core, same 5 hot accounts).
    fn smoke_zipfian_selector(rng: &mut BenchRng) -> (usize, usize) {
        zipfian_pair(rng, SMOKE_ACCOUNTS, ZIPFIAN_HOT_ACCOUNTS)
    }

    /// Asserts one measured entry carries exactly the §4 keys with plausible
    /// values (types, counts and the aggregation contract).
    fn assert_measured_entry(entry: &Value, accounts: usize, transfers: usize, concurrency: usize) {
        let object = entry.as_object().expect("a measured entry is an object");
        // serde_json maps objects in sorted key order, so both sides are sorted
        // before the set comparison.
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        let mut expected: Vec<&str> = REQUIRED_ENTRY_KEYS.to_vec();
        expected.sort_unstable();
        assert_eq!(keys, expected, "entry key set drifted: {entry}");

        assert_eq!(entry["accounts"].as_u64(), Some(accounts as u64));
        assert_eq!(entry["transfers"].as_u64(), Some(transfers as u64));
        assert_eq!(entry["concurrency"].as_u64(), Some(concurrency as u64));
        let runs = entry["runs"].as_u64().expect("runs count");
        assert!(
            runs >= 1,
            "a published cell must have measured at least once"
        );
        assert_eq!(
            entry["errors"].as_u64(),
            Some(0),
            "a distinct-pair selection over a generously funded population must not reject"
        );
        for key in [
            "tps_mean",
            "tps_median",
            "tps_stdev",
            "p50_ms",
            "p95_ms",
            "p99_ms",
        ] {
            let value = entry[key]
                .as_f64()
                .unwrap_or_else(|| panic!("{key} must be a number"));
            assert!(
                value.is_finite(),
                "{key} must be finite, got {value} (no NaN may enter the results file)"
            );
        }
        assert!(
            entry["tps_median"].as_f64().expect("tps_median") > 0.0,
            "measured throughput must be positive: {entry}"
        );
        assert_eq!(
            entry["tps_mean"].as_f64().expect("tps_mean"),
            entry["tps_median"].as_f64().expect("tps_median"),
            "a single measured run aggregates to itself"
        );
        assert_eq!(
            entry["tps_stdev"].as_f64().expect("tps_stdev"),
            0.0,
            "one run has no spread"
        );
        assert!(
            entry["p99_ms"].as_f64().expect("p99") >= entry["p50_ms"].as_f64().expect("p50"),
            "the tail must sit at or above the median: {entry}"
        );
    }

    /// Asserts the entry belongs to the expected workload slice.
    fn assert_workload_slice(
        entries: &[Value],
        workload_label: &str,
        accounts: usize,
        transfers: usize,
        concurrency: usize,
    ) {
        for entry in entries {
            assert_eq!(entry["workload"].as_str(), Some(workload_label));
            assert_measured_entry(entry, accounts, transfers, concurrency);
            match entry["mode"].as_str().expect("mode label") {
                "mode_a" | "mode_b" => assert_eq!(
                    entry["batch_config"],
                    Value::Null,
                    "Mode A has no batch knobs and Mode B runs the service defaults"
                ),
                "mode_c" => assert!(
                    entry["batch_config"].is_object(),
                    "a Mode C entry must name the group-commit variant it measured"
                ),
                other => panic!("unexpected mode label {other}"),
            }
        }
    }

    #[test]
    fn zipfian_top5_share_is_about_80_percent() {
        let (all_legs, debit_legs) = selection_counts(
            zipfian_selector,
            MATRIX_ACCOUNTS,
            DISTRIBUTION_SELECTIONS,
            DISTRIBUTION_SEED,
        );
        let all_total = all_legs.iter().sum::<u64>();
        let debit_total = debit_legs.iter().sum::<u64>();

        // 80% +/- 5pp on every view of the skew: both legs, and the debit legs
        // the mode funding is sized against.
        for (label, share) in [
            (
                "all legs",
                share_basis_points(&all_legs, ZIPFIAN_HOT_ACCOUNTS, all_total),
            ),
            (
                "debit legs",
                share_basis_points(&debit_legs, ZIPFIAN_HOT_ACCOUNTS, debit_total),
            ),
        ] {
            assert!(
                (7_500..=8_500).contains(&share),
                "top-{ZIPFIAN_HOT_ACCOUNTS} share of {label} is {share} basis points, expected about 8000 (80%)"
            );
        }

        // The hot set is spread over its accounts, not collapsed onto one.
        for (index, hits) in all_legs.iter().enumerate().take(ZIPFIAN_HOT_ACCOUNTS) {
            let share = hits * 10_000 / all_total;
            assert!(
                (1_300..=1_900).contains(&share),
                "hot account {index} holds {share} bp of the draws, expected about 1600 (16%)"
            );
        }

        // The cold tail really is used, and it is spread: the remaining ~20%
        // lives across the other 9,995 accounts.
        let cold_hits: u64 = all_legs[ZIPFIAN_HOT_ACCOUNTS..].iter().sum();
        let cold_share = cold_hits * 10_000 / all_total;
        assert!(
            (1_500..=2_500).contains(&cold_share),
            "cold share is {cold_share} bp, expected about 2000 (20%)"
        );
        let cold_accounts = MATRIX_ACCOUNTS - ZIPFIAN_HOT_ACCOUNTS;
        let cold_mean = cold_hits / cold_accounts as u64;
        assert!(cold_mean > 0, "the cold tail must be exercised");
    }

    #[test]
    fn uniform_selector_is_roughly_uniform() {
        let (all_legs, _debit_legs) = selection_counts(
            uniform_selector,
            MATRIX_ACCOUNTS,
            DISTRIBUTION_SELECTIONS,
            DISTRIBUTION_SEED,
        );
        // Both legs of every selection are counted, so the mean per account is
        // 2 x selections / accounts; no account may take more than twice that.
        let total = all_legs.iter().sum::<u64>();
        let mean = total as f64 / MATRIX_ACCOUNTS as f64;
        for (index, hits) in all_legs.iter().enumerate() {
            assert!(
                *hits > 0,
                "account {index} was never selected over {total} draws"
            );
            assert!(
                *hits as f64 <= 2.0 * mean,
                "account {index} drew {hits} selections against a mean of {mean:.1} — not uniform"
            );
        }
    }

    #[test]
    fn selectors_are_deterministic() {
        for (label, selector) in [
            ("uniform", uniform_selector as AccountSelector),
            ("zipfian", zipfian_selector as AccountSelector),
        ] {
            let draw = |seed: u64| -> Vec<(usize, usize)> {
                let mut rng = BenchRng::from_seed(seed);
                (0..100).map(|_| selector(&mut rng)).collect()
            };
            let first = draw(DISTRIBUTION_SEED);
            assert_eq!(first, draw(DISTRIBUTION_SEED), "{label} seed must replay");
            assert_ne!(
                first,
                draw(DISTRIBUTION_SEED ^ 1),
                "{label} generator must not be a constant"
            );
        }
    }

    #[test]
    fn selector_never_returns_self_transfer() {
        // Every mode counts a self-transfer as an error, so the workload must
        // not generate one as the norm — for the canonical population and for
        // populations as small as two accounts.
        let mut rng = BenchRng::from_seed(DISTRIBUTION_SEED);
        for accounts in [2usize, 3, 5, 6, 200, 10_000] {
            for _ in 0..10_000 {
                let (debit, credit) = uniform_pair(&mut rng, accounts);
                assert_ne!(
                    debit, credit,
                    "uniform self-transfer at {accounts} accounts"
                );
                assert!(debit < accounts && credit < accounts);

                let (debit, credit) = zipfian_pair(&mut rng, accounts, ZIPFIAN_HOT_ACCOUNTS);
                assert_ne!(
                    debit, credit,
                    "zipfian self-transfer at {accounts} accounts"
                );
                assert!(debit < accounts && credit < accounts);
            }
        }

        // Degenerate populations cannot form a distinct pair: documented as
        // (0, 0) (which every mode rejects) rather than a panic.
        assert_eq!(uniform_pair(&mut rng, 1), (0, 0));
        assert_eq!(zipfian_pair(&mut rng, 1, ZIPFIAN_HOT_ACCOUNTS), (0, 0));
        assert_eq!(uniform_pair(&mut rng, 0), (0, 0));
        assert_eq!(zipfian_pair(&mut rng, 0, ZIPFIAN_HOT_ACCOUNTS), (0, 0));
    }

    #[test]
    fn canonical_matrix_defaults_match_the_plan() {
        assert_eq!(MATRIX_ACCOUNTS, 10_000);
        assert_eq!(ZIPFIAN_HOT_ACCOUNTS, 5);
        assert_eq!(ZIPFIAN_HOT_SHARE_BASIS_POINTS, 8_000, "80% in basis points");
        assert_eq!(DEFAULT_TRANSFERS_PER_CELL, 100_000);
        assert_eq!(DEFAULT_RUNS_PER_CELL, 3);
        assert_eq!(DEFAULT_CONCURRENCY, &[16, 64, 128]);
        assert_eq!(
            MATRIX_BATCH_CONFIGS,
            &[(1, 0), (64, 100), (256, 100), (1_024, 1_000)]
        );
        assert_eq!(Workload::uniform(MATRIX_ACCOUNTS).label(), "uniform");
        assert_eq!(
            Workload::zipfian(MATRIX_ACCOUNTS, ZIPFIAN_HOT_ACCOUNTS).label(),
            "zipfian_skew",
            "the skew workload is published under the §4 key name"
        );
    }

    #[test]
    fn cell_seeds_are_deterministic_and_distinct_per_cell() {
        let uniform = Workload::uniform(MATRIX_ACCOUNTS);
        let zipfian = Workload::zipfian(MATRIX_ACCOUNTS, ZIPFIAN_HOT_ACCOUNTS);
        let mode_a = BenchmarkMode::A;
        let mode_c = BenchmarkMode::C;

        let first = cell_seed(mode_a, &uniform, 16, None);
        assert_eq!(
            first,
            cell_seed(mode_a, &uniform, 16, None),
            "same cell, same seed"
        );
        // Different cells must not replay each other's account sequence.
        for other in [
            cell_seed(mode_c, &uniform, 16, None),
            cell_seed(mode_a, &zipfian, 16, None),
            cell_seed(mode_a, &uniform, 64, None),
            cell_seed(mode_a, &uniform, 16, Some((64, 100))),
        ] {
            assert_ne!(
                first, other,
                "distinct cells must not share a workload stream"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn run_matrix_smoke_small_scale() {
        // Mode A + Mode B for both workloads (4 cells) plus one Mode C variant
        // for both workloads (2 cells): 6 measured runs, aggregated into 6
        // entries split across the two §4 arrays.
        let measured = tokio::time::timeout(
            SLOW_TEST_TIMEOUT,
            run_matrix_over(
                SMOKE_ACCOUNTS,
                SMOKE_TRANSFERS,
                1,
                SMOKE_CONCURRENCY,
                SMOKE_BATCH_CONFIGS,
                smoke_uniform_selector,
                smoke_zipfian_selector,
            ),
        )
        .await
        .expect("the smoke matrix must finish inside the generous test timeout")
        .expect("every smoke cell must measure");

        assert_eq!(
            measured.uniform.len(),
            3,
            "mode A, mode B and one mode C variant"
        );
        assert_eq!(measured.zipfian_skew.len(), 3);
        assert!(
            measured
                .wal_replay
                .as_object()
                .expect("wal_replay object")
                .is_empty(),
            "the crash-replay section belongs to Task 5 and stays empty here"
        );

        assert_workload_slice(
            &measured.uniform,
            "uniform",
            SMOKE_ACCOUNTS,
            SMOKE_TRANSFERS,
            2,
        );
        assert_workload_slice(
            &measured.zipfian_skew,
            "zipfian_skew",
            SMOKE_ACCOUNTS,
            SMOKE_TRANSFERS,
            2,
        );

        let modes: Vec<&str> = measured
            .uniform
            .iter()
            .map(|entry| entry["mode"].as_str().expect("mode label"))
            .collect();
        assert_eq!(
            modes,
            ["mode_a", "mode_b", "mode_c"],
            "cells are reported in mode order for a stable results table"
        );
        let batch = &measured.uniform[2]["batch_config"];
        assert_eq!(batch["batch_max"].as_u64(), Some(64));
        assert_eq!(batch["window_us"].as_u64(), Some(100));

        // Mode A reports the canonical label of the fallback it really drove;
        // the engine modes report the path they really drove.
        assert_eq!(
            measured.uniform[0]["db_backend_label"].as_str(),
            Some("sqlite_fallback")
        );
        assert_eq!(
            measured.uniform[1]["db_backend_label"].as_str(),
            Some(MODE_BC_DB_BACKEND_LABEL)
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn run_matrix_aggregates_repeated_runs_of_a_cell() {
        // The same cell measured twice reports two runs instead of one, and the
        // aggregated throughput is the aggregation of both. A quarter of the
        // smoke workload keeps the suite quick: the aggregation is what is
        // under test here, not the transfer volume.
        let transfers = SMOKE_TRANSFERS / 4;
        let measured = tokio::time::timeout(
            SLOW_TEST_TIMEOUT,
            run_matrix_over(
                SMOKE_ACCOUNTS,
                transfers,
                2,
                SMOKE_CONCURRENCY,
                SMOKE_BATCH_CONFIGS,
                smoke_uniform_selector,
                smoke_zipfian_selector,
            ),
        )
        .await
        .expect("the repeated-run smoke matrix must finish inside the timeout")
        .expect("every smoke cell must measure");

        assert_eq!(measured.uniform.len(), 3);
        assert_eq!(measured.zipfian_skew.len(), 3);
        for entry in measured.uniform.iter().chain(&measured.zipfian_skew) {
            assert_eq!(
                entry["runs"].as_u64(),
                Some(2),
                "two measured runs: {entry}"
            );
            assert_eq!(entry["transfers"].as_u64(), Some(transfers as u64));
            assert_eq!(
                entry["errors"].as_u64().expect("errors"),
                0,
                "a distinct-pair selection over a generously funded population must not reject"
            );
            for key in ["tps_mean", "tps_median", "p50_ms", "p95_ms", "p99_ms"] {
                assert!(
                    entry[key].as_f64().expect(key) > 0.0,
                    "{key} must be a measured positive number: {entry}"
                );
            }
            assert!(
                entry["tps_mean"].as_f64().expect("mean")
                    >= entry["tps_median"].as_f64().expect("median"),
                "the mean of two runs sits at or above their median: {entry}"
            );
        }
    }
}
