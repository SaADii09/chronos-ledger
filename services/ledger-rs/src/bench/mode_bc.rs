//! Benchmark modes B and C — the real engine plus its write-ahead log.
//!
//! * **Mode B** ([`run_mode_b`]) — one
//!   [`LedgerEngine::commit_transfer_with_wal`](crate::engine::LedgerEngine::commit_transfer_with_wal)
//!   per transfer, the WAL opened with the service's own default settings
//!   ([`WalWriter::open_from_settings`](crate::wal::WalWriter::open_from_settings)
//!   over [`Settings::load`](crate::config::Settings::load)). This is the
//!   single-transfer baseline of `BENCHMARKS.md` §2.
//! * **Mode C** ([`run_mode_c`]) — the same engine, the same commit call, but
//!   the writer's group-commit knobs `(batch_max, window_us)` are the
//!   parameter under test. Every config runs with its own engine, writer and
//!   temporary log, so the tradeoff surface (batch size **and** staleness
//!   window) is measured rather than asserted.
//!
//! # Anti-cheat rules these modes are built against
//!
//! * No minor unit ever enters an account outside the real commit path.
//!   Accounts are registered with a zero balance and every funding leg is a
//!   durable, replayable WAL frame written by `commit_transfer_with_wal`.
//! * Nothing is reported that did not happen: latencies are [`Instant`]
//!   readings around real commits and the summary comes from
//!   [`StatsSummary::from_latencies`]. Floating point is used for statistics
//!   only — never for ledger arithmetic.
//! * [`WalWriter`](crate::wal::WalWriter) publishes no flush counter, so
//!   group-commit behavior is proven from **observable batch boundaries**: the
//!   durable file length only moves when a whole batch is written and synced.
//!   See [`mode_c_batches_and_syncs_per_batch`] — `batch_max = 64` over 1,000
//!   frames produces 16 batch syncs, not 1,000.
//! * A violated conservation invariant fails the whole run
//!   ([`ModeError::InvariantViolation`]) instead of being published as a
//!   statistic.
//!
//! # Honest concurrency limitation
//!
//! Every WAL-backed commit serializes through the engine's dedicated commit
//! lock, so raising concurrency adds contention rather than parallel commits.
//! Modes B and C measure that as it is; this harness never pretends two
//! commits execute simultaneously.

use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use tokio::task::JoinSet;

use crate::bench::stats::{StatsError, StatsSummary};
use crate::bench::{AccountSelector, BenchRng};
use crate::config::{ConfigError, Settings};
use crate::domain::{Account, AccountKind, Currency, LedgerError};
use crate::engine::LedgerEngine;
use crate::wal::{WalError, WalWriter};

/// Canonical mode label of a Mode B run ([`ModeBCResult::mode`]).
pub const MODE_B_LABEL: &str = "mode_b";
/// Canonical mode label of a Mode C run ([`ModeBCResult::mode`]).
pub const MODE_C_LABEL: &str = "mode_c";

/// File name of the per-run WAL inside the run's temporary directory.
const WAL_FILE_NAME: &str = "chronos-bench.wal";

/// Id of the single issuance float that funds the workload accounts.
const FUNDING_ACCOUNT_ID: &str = "acct-bench-issuance-float";

/// Currency of every benchmark account and transfer.
const BENCH_CURRENCY: Currency = Currency::Usd;

/// Largest amount (minor units) one workload transfer can request.
const WORKLOAD_AMOUNT_CEILING_MINOR: usize = 1_000;

/// Funding model: the documented Zipfian skew concentrates ~80% of debit
/// volume in the top 5 accounts, which is the worst case the funding level
/// has to survive (constants: 4/5 of the volume in `HOT_ACCOUNTS` accounts).
const HOT_ACCOUNTS: u128 = 5;
const HOT_DEBIT_SHARE_NUM: u128 = 4;
const HOT_DEBIT_SHARE_DEN: u128 = 5;
/// Headroom above that worst case, so no overdraft rejection can be blamed on
/// funding luck.
const HOT_HEADROOM: u128 = 8;

/// Everything a caller chooses for one measured run.
///
/// The request is a struct rather than a long argument list so the private
/// core ([`run_engine_workload`]) keeps a two-parameter signature that both
/// public modes and the in-file tests drive.
struct WorkloadRequest {
    /// Number of workload accounts (excluding the funding float).
    accounts: usize,
    /// Number of measured transfers.
    transfers: usize,
    /// Number of concurrent workers pulling transfers from the claim counter.
    concurrency: usize,
    /// Workload seed: drives the PRNG stream, hence the whole plan.
    seed: u64,
    /// `(debit, credit)` index selector for one transfer.
    selector: AccountSelector,
    /// Which writer knobs this run opens its WAL with.
    writer: WriterConfig,
}

/// Which writer knobs a run opens its WAL with.
enum WriterConfig {
    /// Mode B: the service defaults, opened through
    /// [`WalWriter::open_from_settings`](crate::wal::WalWriter::open_from_settings).
    FromSettings(Settings),
    /// Mode C: an explicit `(batch_max, window_us)` variant under test.
    Explicit {
        /// Frames per synced batch.
        batch_max: usize,
        /// Maximum age (µs) an open batch may reach.
        window_us: u64,
    },
}

/// One pre-drawn workload transfer (see [`plan_workload`]).
#[derive(Debug, Clone)]
struct PlannedTransfer {
    /// Index of the debit leg account.
    debit_index: usize,
    /// Index of the credit leg account.
    credit_index: usize,
    /// Strictly positive minor units.
    amount_minor: i64,
    /// Idempotency key, unique per `(seed, index)`.
    idempotency_key: String,
}

/// What one worker collected while claiming transfers.
#[derive(Debug, Default)]
struct WorkerOutcome {
    /// Per-attempt latency in milliseconds, in claim order.
    latencies: Vec<f64>,
    /// Rejected selections (self-pairs, overdrafts, unknown accounts).
    errors: u64,
    /// Idempotent replays — must stay 0: the workload never repeats a key.
    retries: u64,
    /// `(plan index, transfer id)` of every committed transfer.
    ids: Vec<(usize, String)>,
}

/// Full measured outcome of one run (richer than the public
/// [`ModeBCResult`]: the tests inspect receipts and on-disk state).
#[derive(Debug)]
struct RunOutcome {
    /// Measured statistics of the workload transfers.
    summary: StatsSummary,
    /// `true` iff the checked `i128` balance sum is exactly zero.
    invariant_ok: bool,
    /// The checked balance sum (0 for a conserving run).
    net_sum_minor: i64,
    /// Transfer id per plan index (`None` where the selection was rejected).
    transfer_ids: Vec<Option<String>>,
    /// Final account snapshot, sorted by account id.
    final_accounts: Vec<Account>,
}

/// Result of one Mode B or Mode C run — the contract Task 4 consumes.
#[derive(Debug, Clone, PartialEq)]
pub struct ModeBCResult {
    /// [`MODE_B_LABEL`] or [`MODE_C_LABEL`].
    pub mode: &'static str,
    /// The group-commit variant under test; `None` for Mode B, which runs on
    /// the service defaults rather than a chosen batch config.
    pub batch_config: Option<(usize, u64)>,
    /// Measured statistics of the workload transfers.
    pub summary: StatsSummary,
    /// Number of workload accounts (the funding float is engine
    /// infrastructure and is not counted here).
    pub accounts: usize,
    /// Number of measured transfers.
    pub transfers: usize,
    /// `true` iff the checked global balance sum is exactly zero. Always
    /// `true` for a returned result: a violated invariant fails the run.
    pub invariant_ok: bool,
    /// The checked global balance sum, `0` for a conserving run.
    pub net_sum_minor: i64,
    /// Distinct transfer ids handed out by the run (no committer shares or
    /// loses a receipt).
    pub distinct_transfer_ids: usize,
}

/// Failures of a benchmark run.
///
/// Per-transfer engine rejections are **not** failures: they are counted in
/// [`StatsSummary::errors`]. These variants cover setup, parameters, and the
/// one condition that must never be published as a statistic — a broken
/// conservation invariant.
#[derive(Debug, thiserror::Error)]
pub enum ModeError {
    /// [`Settings::load`](crate::config::Settings::load) could not resolve
    /// the default writer knobs Mode B runs with.
    #[error("settings could not be loaded for the default writer knobs: {0}")]
    Settings(#[from] ConfigError),
    /// Opening or scanning the temporary WAL failed.
    #[error("wal setup failed: {0}")]
    Wal(#[from] WalError),
    /// The engine rejected a benchmark setup step (account registration or a
    /// funding commit) — a run that cannot seed itself is not a measurement.
    #[error("ledger rejected benchmark setup: {0}")]
    Ledger(#[from] LedgerError),
    /// Latency statistics could not be summarized.
    #[error("latency statistics could not be summarized: {0}")]
    Stats(#[from] StatsError),
    /// The checked global balance sum is not exactly zero: the ledger is
    /// broken, so the run refuses to publish anything.
    #[error("conservation invariant violated: checked net sum is {net_sum_minor} minor units, expected exactly 0")]
    InvariantViolation {
        /// The offending checked `i128` sum.
        net_sum_minor: i128,
    },
    /// A transfer needs two distinct accounts.
    #[error("a workload needs at least 2 accounts, got {accounts}")]
    TooFewAccounts {
        /// The rejected account count.
        accounts: usize,
    },
    /// A cell with no transfers has no latency sample to report.
    #[error("a workload needs at least 1 transfer, got {transfers}")]
    NoTransfers {
        /// The rejected transfer count.
        transfers: usize,
    },
    /// A cell with no workers can never claim a transfer.
    #[error("a workload needs at least 1 worker, got {concurrency}")]
    NoWorkers {
        /// The rejected concurrency.
        concurrency: usize,
    },
    /// `batch_max == 0` would silently behave like a per-frame sync instead
    /// of the config the caller named.
    #[error("wal batch_max must be at least 1, got {batch_max}")]
    InvalidBatchMax {
        /// The rejected batch size.
        batch_max: usize,
    },
    /// The derived funding level does not fit an `i64` balance.
    #[error("derived funding level {requested} does not fit an i64 account balance")]
    FundingOverflow {
        /// The offending funding level.
        requested: u128,
    },
    /// A worker task panicked or was cancelled.
    #[error("benchmark worker task failed: {0}")]
    WorkerJoin(String),
    /// The run's temporary directory could not be created.
    #[error("temporary benchmark directory could not be created: {0}")]
    TempDir(std::io::Error),
}

// ---------------------------------------------------------------------------
// public API
// ---------------------------------------------------------------------------

/// Runs **Mode B**: one `commit_transfer_with_wal` per transfer through a
/// writer opened from the service's default [`Settings`].
///
/// The writer knobs Mode B actually ran with come from
/// [`Settings::load`](crate::config::Settings::load) (defaults: 256 frames per
/// batch, 100 µs window) — the log path itself is a fresh temporary file, never
/// the service's real WAL. `batch_config` is reported as `None` because Mode B
/// is the un-parameterized baseline, not a measured batch variant.
pub async fn run_mode_b(
    accounts: usize,
    transfers: usize,
    concurrency: usize,
    seed: u64,
    selector: AccountSelector,
) -> Result<ModeBCResult, ModeError> {
    let settings = Settings::load()?;
    let directory = BenchTempDir::new().map_err(ModeError::TempDir)?;
    let outcome = run_engine_workload(
        &directory.path().join(WAL_FILE_NAME),
        WorkloadRequest {
            accounts,
            transfers,
            concurrency,
            seed,
            selector,
            writer: WriterConfig::FromSettings(settings),
        },
    )
    .await?;
    Ok(into_result(MODE_B_LABEL, None, transfers, outcome))
}

/// Runs **Mode C**: one run per `(batch_max, window_us)` config, each with a
/// fresh engine, writer and temporary log so the tradeoff surface (batch size
/// **and** staleness window) is measured honestly.
///
/// Configs are returned in the order given, each tagged with the config that
/// produced it. An empty `batch_configs` returns an empty vector. Concurrent
/// workers drive commits into the **same** writer, so the group coalescing
/// under test genuinely happens.
pub async fn run_mode_c(
    accounts: usize,
    transfers: usize,
    concurrency: usize,
    seed: u64,
    selector: AccountSelector,
    batch_configs: &[(usize, u64)],
) -> Result<Vec<ModeBCResult>, ModeError> {
    let mut results = Vec::with_capacity(batch_configs.len());
    for &(batch_max, window_us) in batch_configs {
        if batch_max == 0 {
            return Err(ModeError::InvalidBatchMax { batch_max });
        }
        let directory = BenchTempDir::new().map_err(ModeError::TempDir)?;
        let outcome = run_engine_workload(
            &directory.path().join(WAL_FILE_NAME),
            WorkloadRequest {
                accounts,
                transfers,
                concurrency,
                seed,
                selector,
                writer: WriterConfig::Explicit {
                    batch_max,
                    window_us,
                },
            },
        )
        .await?;
        results.push(into_result(
            MODE_C_LABEL,
            Some((batch_max, window_us)),
            transfers,
            outcome,
        ));
    }
    Ok(results)
}

// ---------------------------------------------------------------------------
// core driver
// ---------------------------------------------------------------------------

/// Seeds the workload and measures `transfers` commits across `concurrency`
/// workers pulling from one shared claim counter.
///
/// Setup (account registration + funding) happens before the measured window
/// and is never counted in the statistics. Every worker commits through the
/// real engine path; a rejected selection is counted as an error, never
/// retried and never fabricated into a success.
async fn run_engine_workload(
    wal_path: &Path,
    request: WorkloadRequest,
) -> Result<RunOutcome, ModeError> {
    let WorkloadRequest {
        accounts,
        transfers,
        concurrency,
        seed,
        selector,
        writer,
    } = request;
    validate_run(accounts, transfers, concurrency)?;

    // ---- 1. draw the whole workload plan up front ------------------------
    // The plan is a pure function of (seed, transfers, selector), so a cell
    // replays the identical workload whichever concurrency or batch config
    // executes it. Only the commit interleaving varies.
    let plan = Arc::new(plan_workload(transfers, seed, selector));
    // Resolving account ids before the measured loop keeps id allocation out
    // of the per-transfer measurement (a real caller already holds the ids).
    let account_ids = Arc::new((0..accounts).map(account_id).collect::<Vec<String>>());
    let funding_minor = funding_per_account(transfers, WORKLOAD_AMOUNT_CEILING_MINOR)?;

    // ---- 2. engine + writer ----------------------------------------------
    let engine = Arc::new(LedgerEngine::new());
    let writer = Arc::new(open_writer(wal_path, writer).map_err(ModeError::Wal)?);

    // ---- 3. register and fund accounts (setup, never measured) -----------
    // Every balance opens at zero, and every funding leg is a real WAL frame:
    // no minor unit enters an account outside `commit_transfer_with_wal`.
    engine.create_account(Account {
        account_id: FUNDING_ACCOUNT_ID.to_string(),
        currency: BENCH_CURRENCY,
        kind: AccountKind::Issuance,
        balance_minor: 0,
        version: 0,
    })?;
    for index in 0..accounts {
        engine.create_account(Account {
            account_id: account_ids[index].clone(),
            currency: BENCH_CURRENCY,
            kind: AccountKind::User,
            balance_minor: 0,
            version: 0,
        })?;
    }
    for index in 0..accounts {
        engine
            .commit_transfer_with_wal(
                &funding_key(seed, index),
                FUNDING_ACCOUNT_ID,
                &account_ids[index],
                funding_minor,
                BENCH_CURRENCY,
                None,
                &writer,
            )
            .await?;
    }

    // ---- 4. measured phase: concurrent commits ---------------------------
    let started = Instant::now();
    let claim = Arc::new(AtomicUsize::new(0));
    let mut workers: JoinSet<Result<WorkerOutcome, ModeError>> = JoinSet::new();
    for _ in 0..concurrency {
        let engine = Arc::clone(&engine);
        let writer = Arc::clone(&writer);
        let plan = Arc::clone(&plan);
        let account_ids = Arc::clone(&account_ids);
        let claim = Arc::clone(&claim);
        workers.spawn(async move {
            commit_worker(engine, writer, plan, account_ids, claim, transfers).await
        });
    }
    let mut latencies: Vec<f64> = Vec::with_capacity(transfers);
    let mut errors = 0u64;
    let mut retries = 0u64;
    let mut committed: Vec<(usize, String)> = Vec::with_capacity(transfers);
    while let Some(joined) = workers.join_next().await {
        let outcome = joined.map_err(|err| ModeError::WorkerJoin(err.to_string()))??;
        latencies.extend(outcome.latencies);
        errors += outcome.errors;
        retries += outcome.retries;
        committed.extend(outcome.ids);
    }
    let elapsed = started.elapsed();
    // Sync the tail batch before anything inspects the log or the state.
    drop(writer);

    // ---- 5. summarize ----------------------------------------------------
    let mut transfer_ids: Vec<Option<String>> = vec![None; transfers];
    for (index, transfer_id) in committed {
        // The claim counter only ever hands out indexes below `transfers`.
        transfer_ids[index] = Some(transfer_id);
    }
    let summary = StatsSummary::from_latencies(&latencies, elapsed, errors, retries)?;
    let final_accounts = engine.accounts();
    let net_sum_minor = engine.net_sum_minor()?;
    if net_sum_minor != 0 {
        return Err(ModeError::InvariantViolation { net_sum_minor });
    }
    Ok(RunOutcome {
        summary,
        invariant_ok: true,
        net_sum_minor: i64::try_from(net_sum_minor)
            .map_err(|_| ModeError::InvariantViolation { net_sum_minor })?,
        transfer_ids,
        final_accounts,
    })
}

/// Claims transfers from the shared counter until the workload is exhausted,
/// committing each one through the real engine path and timing it.
async fn commit_worker(
    engine: Arc<LedgerEngine>,
    writer: Arc<WalWriter>,
    plan: Arc<Vec<PlannedTransfer>>,
    account_ids: Arc<Vec<String>>,
    claim: Arc<AtomicUsize>,
    transfers: usize,
) -> Result<WorkerOutcome, ModeError> {
    let mut outcome = WorkerOutcome {
        latencies: Vec::with_capacity(transfers / 8 + 1),
        errors: 0,
        retries: 0,
        ids: Vec::new(),
    };
    loop {
        let index = claim.fetch_add(1, Ordering::Relaxed);
        if index >= transfers {
            return Ok(outcome);
        }
        let planned = &plan[index];
        let started = Instant::now();
        let receipt = engine
            .commit_transfer_with_wal(
                &planned.idempotency_key,
                &account_ids[planned.debit_index],
                &account_ids[planned.credit_index],
                planned.amount_minor,
                BENCH_CURRENCY,
                None,
                &writer,
            )
            .await;
        outcome
            .latencies
            .push(started.elapsed().as_secs_f64() * 1_000.0);
        match receipt {
            // A replay can only happen if a key repeats; the workload never
            // repeats one, so this stays 0 and is reported if it ever moves.
            Ok(receipt) if receipt.idempotent_replay => outcome.retries += 1,
            Ok(receipt) => outcome.ids.push((index, receipt.transfer_id)),
            // Invalid or overdraft selections are counted, never retried and
            // never fabricated into a success.
            Err(_) => outcome.errors += 1,
        }
    }
}

/// Opens the run's WAL with the knobs the caller chose.
fn open_writer(path: &Path, config: WriterConfig) -> Result<WalWriter, WalError> {
    match config {
        WriterConfig::FromSettings(settings) => WalWriter::open_from_settings(path, &settings),
        WriterConfig::Explicit {
            batch_max,
            window_us,
        } => WalWriter::open(path, batch_max, window_us),
    }
}

/// Rejects parameter combinations that cannot produce a measurement.
fn validate_run(accounts: usize, transfers: usize, concurrency: usize) -> Result<(), ModeError> {
    if accounts < 2 {
        return Err(ModeError::TooFewAccounts { accounts });
    }
    if transfers == 0 {
        return Err(ModeError::NoTransfers { transfers });
    }
    if concurrency == 0 {
        return Err(ModeError::NoWorkers { concurrency });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// workload + seeding helpers
// ---------------------------------------------------------------------------

/// Draws the whole workload plan: for every transfer index the selector draws
/// the `(debit, credit)` pair first, then the amount, then the idempotency key
/// is derived from the seed and index.
///
/// The draw order is fixed, so a `(seed, transfers, selector)` triple always
/// produces the identical plan.
fn plan_workload(transfers: usize, seed: u64, selector: AccountSelector) -> Vec<PlannedTransfer> {
    let mut rng = BenchRng::from_seed(seed);
    let mut plan = Vec::with_capacity(transfers);
    for index in 0..transfers {
        let (debit_index, credit_index) = selector(&mut rng);
        let amount_minor = 1 + rng.next_usize(WORKLOAD_AMOUNT_CEILING_MINOR) as i64;
        plan.push(PlannedTransfer {
            debit_index,
            credit_index,
            amount_minor,
            idempotency_key: transfer_key(seed, index),
        });
    }
    plan
}

/// Funds every account with enough minor units that even the documented worst
/// case — `HOT_DEBIT_SHARE_NUM`/`HOT_DEBIT_SHARE_DEN` of the entire debit
/// volume landing on `HOT_ACCOUNTS` accounts — cannot produce an overdraft
/// rejection.
///
/// The level is derived from the workload parameters (`transfers` × the amount
/// ceiling), never guessed. A selector that concentrates debit volume beyond
/// that skew will show its overdrafts as [`StatsSummary::errors`] instead of
/// being quietly re-funded.
fn funding_per_account(transfers: usize, amount_ceiling: usize) -> Result<i64, ModeError> {
    let ceiling = widen(amount_ceiling);
    let worst_case_volume = ceiling.saturating_mul(widen(transfers));
    let hot_exposure =
        worst_case_volume.saturating_mul(HOT_DEBIT_SHARE_NUM) / HOT_DEBIT_SHARE_DEN / HOT_ACCOUNTS;
    let funding = hot_exposure.saturating_mul(HOT_HEADROOM).max(ceiling);
    i64::try_from(funding).map_err(|_| ModeError::FundingOverflow { requested: funding })
}

/// Account id of workload account `index` (fixed width so the engine's
/// lexicographic ordering matches the numeric order).
fn account_id(index: usize) -> String {
    format!("acct-bench-{index:012}")
}

/// Idempotency key of workload transfer `index`: a pure function of
/// `(seed, index)`, so Modes B and C and repeated runs name the same transfer
/// identically.
fn transfer_key(seed: u64, index: usize) -> String {
    format!("bench-xfer-{seed:016x}-{index:012}")
}

/// Idempotency key of the funding leg of workload account `index`.
fn funding_key(seed: u64, index: usize) -> String {
    format!("bench-fund-{seed:016x}-{index:012}")
}

/// Widens a `usize` into `u128` without a narrowing cast (a value that cannot
/// be widened saturates, which the callers already handle).
fn widen(value: usize) -> u128 {
    u128::try_from(value).unwrap_or(u128::MAX)
}

// ---------------------------------------------------------------------------
// result assembly
// ---------------------------------------------------------------------------

/// Folds a private [`RunOutcome`] into the public [`ModeBCResult`].
///
/// The published account count is derived from the live account snapshot the
/// run finished with (workload accounts only — the funding float is engine
/// infrastructure), so a reported count can never disagree with the state that
/// was actually measured.
fn into_result(
    mode: &'static str,
    batch_config: Option<(usize, u64)>,
    transfers: usize,
    outcome: RunOutcome,
) -> ModeBCResult {
    let mut ids: Vec<&str> = outcome
        .transfer_ids
        .iter()
        .flatten()
        .map(String::as_str)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ModeBCResult {
        mode,
        batch_config,
        summary: outcome.summary,
        accounts: workload_account_count(&outcome.final_accounts),
        transfers,
        invariant_ok: outcome.invariant_ok,
        net_sum_minor: outcome.net_sum_minor,
        distinct_transfer_ids: ids.len(),
    }
}

/// Number of workload accounts in a final snapshot: everything except the
/// funding float.
fn workload_account_count(final_accounts: &[Account]) -> usize {
    final_accounts
        .iter()
        .filter(|account| account.account_id != FUNDING_ACCOUNT_ID)
        .count()
}

// ---------------------------------------------------------------------------
// temporary directory (dev-dependencies are unavailable to library code)
// ---------------------------------------------------------------------------

/// Monotonic suffix making each temporary directory name unique.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A uniquely named temporary directory, removed on drop.
///
/// `tempfile` is a dev-dependency, so library code cannot use it; this small
/// guard gives benchmark runs the same "per-run directory that cleans itself
/// up" contract without touching `Cargo.toml`. The WAL writer is always
/// dropped (and its tail batch synced) before the directory goes away.
struct BenchTempDir {
    path: PathBuf,
}

impl BenchTempDir {
    /// Creates a fresh directory under the platform temporary directory.
    fn new() -> std::io::Result<Self> {
        let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("chronos-bench-{}-{nanos}-{unique}", process::id()));
        std::fs::create_dir_all(&path)?;
        Ok(BenchTempDir { path })
    }

    /// Path of the temporary directory.
    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for BenchTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::wal::{replay_wal, FRAME_HEADER_LEN};

    use std::collections::BTreeSet;

    /// Workload size used by the single-run tests.
    const TEST_ACCOUNTS: usize = 200;
    const TEST_TRANSFERS: usize = 2_000;
    const TEST_CONCURRENCY: usize = 2;
    /// Smaller workload for tests that run several modes/configs back to back.
    const SMALL_ACCOUNTS: usize = 64;
    const SMALL_TRANSFERS: usize = 400;
    /// Deterministic workload seed.
    const TEST_SEED: u64 = 0x5EED_2026_1203;

    /// The group-commit variants Task 4 measures at minimum.
    const MATRIX_BATCH_CONFIGS: &[(usize, u64)] = &[(1, 0), (64, 100), (256, 100), (1_024, 1_000)];

    /// A batch window wide enough that only `batch_max` decides when a batch
    /// is synced — the tests below isolate one flush trigger at a time.
    const WIDE_WINDOW_US: u64 = 60_000_000;

    /// Bench-local uniform selector that never emits a self-pair, so a healthy
    /// run rejects nothing and `errors == 0` means "every valid selection
    /// committed". Task 4 owns the real `uniform_selector` / `zipfian_selector`.
    fn distinct_selector(rng: &mut BenchRng) -> (usize, usize) {
        pick_distinct(rng, TEST_ACCOUNTS)
    }

    /// Same contract as [`distinct_selector`] sized for the small workload.
    fn small_distinct_selector(rng: &mut BenchRng) -> (usize, usize) {
        pick_distinct(rng, SMALL_ACCOUNTS)
    }

    /// Draws `(debit, credit)` indexes below `accounts`, repairing the rare
    /// self-pair by advancing the credit index.
    fn pick_distinct(rng: &mut BenchRng, accounts: usize) -> (usize, usize) {
        let debit = rng.next_usize(accounts);
        let mut credit = rng.next_usize(accounts);
        if credit == debit {
            credit = (credit + 1) % accounts;
        }
        (debit, credit)
    }

    /// Fixed-width key for the anti-cheat fixture: one engine, one sink
    /// account, and amounts that always serialize to the same width, so every
    /// frame has the same on-disk size.
    fn anti_cheat_key(index: usize) -> String {
        format!("bench-anti-{index:012}")
    }

    /// Runs the private core against a caller-owned temporary directory so the
    /// test can inspect the log file afterwards.
    async fn run_core_for_test(
        accounts: usize,
        transfers: usize,
        concurrency: usize,
        seed: u64,
        selector: AccountSelector,
        batch_max: usize,
        window_us: u64,
    ) -> (RunOutcome, BenchTempDir) {
        let directory = BenchTempDir::new().expect("temporary directory");
        let outcome = run_engine_workload(
            &directory.path().join(WAL_FILE_NAME),
            WorkloadRequest {
                accounts,
                transfers,
                concurrency,
                seed,
                selector,
                writer: WriterConfig::Explicit {
                    batch_max,
                    window_us,
                },
            },
        )
        .await
        .expect("workload run");
        (outcome, directory)
    }

    /// The two-account fixture the anti-cheat tests commit through: one
    /// issuance float (it may overdraw) and one sink account.
    fn anti_cheat_fixture_engine() -> LedgerEngine {
        let engine = LedgerEngine::new();
        for (id, kind) in [
            (FUNDING_ACCOUNT_ID, AccountKind::Issuance),
            ("acct-bench-sink", AccountKind::User),
        ] {
            engine
                .create_account(Account {
                    account_id: id.to_string(),
                    currency: BENCH_CURRENCY,
                    kind,
                    balance_minor: 0,
                    version: 0,
                })
                .unwrap();
        }
        engine
    }

    /// Drives `frames` sequential commits through the real engine + writer
    /// path, recording the durable file length after every append.
    ///
    /// Sequential commits make the observable batch boundaries a pure function
    /// of the writer's `batch_max` / `window_us` — never of thread timing, so
    /// the flush count below is deterministic rather than statistical.
    async fn sequential_commit_lengths(
        wal_path: &Path,
        frames: usize,
        batch_max: usize,
        window_us: u64,
    ) -> (Vec<u64>, LedgerEngine) {
        let engine = anti_cheat_fixture_engine();
        let writer = WalWriter::open(wal_path, batch_max, window_us).unwrap();
        let mut lengths = Vec::with_capacity(frames);
        for index in 0..frames {
            // 100_000..=100_999 keeps every payload the same width, hence every
            // frame the same on-disk size.
            engine
                .commit_transfer_with_wal(
                    &anti_cheat_key(index),
                    FUNDING_ACCOUNT_ID,
                    "acct-bench-sink",
                    100_000 + index as i64,
                    BENCH_CURRENCY,
                    None,
                    &writer,
                )
                .await
                .unwrap();
            lengths.push(std::fs::metadata(wal_path).unwrap().len());
        }
        writer.flush().await.unwrap();
        drop(writer);
        (lengths, engine)
    }

    /// Parses the on-disk frame headers and returns each frame's sequence in
    /// file order. Only the 16-byte header prefix is needed, so payloads are
    /// skipped by their declared length.
    fn on_disk_sequences(wal_path: &Path) -> Vec<u64> {
        let bytes = std::fs::read(wal_path).expect("wal file readable");
        let mut sequences = Vec::new();
        let mut offset = 0usize;
        while offset < bytes.len() {
            assert!(
                bytes.len() - offset >= FRAME_HEADER_LEN,
                "log ends inside a frame header at offset {offset}"
            );
            let seq = u64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("8 bytes"));
            let payload_len =
                u32::from_le_bytes(bytes[offset + 12..offset + 16].try_into().expect("4 bytes"))
                    as usize;
            sequences.push(seq);
            offset += FRAME_HEADER_LEN + payload_len;
        }
        sequences
    }

    /// Number of times the durable file length grew between appends — the
    /// observable batch-boundary count.
    fn durable_transitions(lengths: &[u64]) -> usize {
        (1..lengths.len())
            .filter(|&index| lengths[index] != lengths[index - 1])
            .count()
    }

    /// The transfer ids of every committed transfer, in plan order.
    fn committed_ids(outcome: &RunOutcome) -> Vec<String> {
        outcome.transfer_ids.iter().flatten().cloned().collect()
    }

    /// Rebuilds a fresh engine from `final_accounts` (zero balances) and
    /// replays the log into it.
    fn replay_into_fresh(
        wal_path: &Path,
        final_accounts: &[Account],
        transfers: usize,
    ) -> LedgerEngine {
        let engine = LedgerEngine::new();
        for account in final_accounts {
            engine
                .create_account(Account {
                    balance_minor: 0,
                    version: 0,
                    ..account.clone()
                })
                .unwrap();
        }
        let summary = replay_wal(wal_path, &engine).unwrap();
        assert_eq!(
            summary.truncate_to_offset, None,
            "the log must end on a frame boundary"
        );
        // Every account's funding frame plus every workload frame must be
        // readable back from the log alone.
        assert_eq!(
            summary.valid_frames,
            (final_accounts.len() - 1 + transfers) as u64,
            "the log must hold the funding frames plus the workload frames"
        );
        engine
    }

    // ---- required tests --------------------------------------------------

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn mode_b_commits_n_transfers() {
        let result = run_mode_b(
            TEST_ACCOUNTS,
            TEST_TRANSFERS,
            TEST_CONCURRENCY,
            TEST_SEED,
            distinct_selector,
        )
        .await
        .expect("mode b run");

        assert_eq!(result.mode, MODE_B_LABEL);
        assert_eq!(result.batch_config, None);
        assert_eq!(result.accounts, TEST_ACCOUNTS);
        assert_eq!(result.transfers, TEST_TRANSFERS);
        assert_eq!(result.summary.count, TEST_TRANSFERS as u64);
        assert_eq!(
            result.summary.errors, 0,
            "every distinct-pair selection must commit: {:?}",
            result.summary
        );
        assert_eq!(result.summary.retries, 0);
        assert_eq!(result.distinct_transfer_ids, TEST_TRANSFERS);
        assert!(result.invariant_ok);
        assert_eq!(result.net_sum_minor, 0);
        assert!(result.summary.tps.is_finite());
    }

    /// THE CRITICAL ANTI-CHEAT TEST.
    ///
    /// `batch_max = 64` over 1,000 frames must produce ~16 batch syncs, not
    /// 1,000. [`WalWriter`](crate::wal::WalWriter) exposes no flush counter,
    /// so the proof is behavioral: the durable file length only moves when a
    /// whole batch is written and synced, which is observed here after every
    /// append.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn mode_c_batches_and_syncs_per_batch() {
        let directory = BenchTempDir::new().expect("temporary directory");
        let wal_path = directory.path().join("anti-cheat.wal");
        const FRAMES: usize = 1_000;
        const BATCH_MAX: usize = 64;

        // A window wide enough that only `batch_max` decides when a batch is
        // synced: with one appender the flush count is then a deterministic
        // function of the frame count, not of machine speed.
        let (lengths, engine) =
            sequential_commit_lengths(&wal_path, FRAMES, BATCH_MAX, WIDE_WINDOW_US).await;
        let after_final_flush = std::fs::metadata(&wal_path).unwrap().len();

        // Frame size is derived from the first observable batch boundary, not
        // hard-coded.
        let frame_size = lengths[BATCH_MAX - 1] / BATCH_MAX as u64;
        assert!(frame_size > 0, "frames must have a non-zero on-disk size");

        // 1. The first 63 appends did not touch the file at all: they are
        //    buffering into ONE open batch, not being synced one by one.
        assert_eq!(
            lengths[BATCH_MAX - 2],
            0,
            "the first {BATCH_MAX} frames must still be buffered, not synced"
        );

        // 2. The 64th append closed exactly one 64-frame batch.
        assert_eq!(lengths[BATCH_MAX - 1], BATCH_MAX as u64 * frame_size);

        // 3. Mid-run the file only ever holds whole 64-frame batches — no
        //    partial flush, no per-frame sync.
        for (index, length) in lengths.iter().enumerate() {
            let expected = (index as u64 + 1) / BATCH_MAX as u64 * BATCH_MAX as u64 * frame_size;
            assert_eq!(
                *length, expected,
                "append {index} left {length} bytes on disk, expected {expected}"
            );
        }

        // 4. Exactly 15 batch boundaries during the appends, and the final
        //    explicit flush syncs the 40-frame tail once.
        let transitions = durable_transitions(&lengths);
        assert_eq!(transitions, 15, "15 whole-batch boundaries expected");
        assert_eq!(after_final_flush, FRAMES as u64 * frame_size);
        let syncs = transitions + 1;
        assert_eq!(
            syncs,
            FRAMES.div_ceil(BATCH_MAX),
            "{FRAMES} frames at batch_max={BATCH_MAX} must sync 16 batches, NOT {FRAMES}"
        );
        assert!(
            syncs * 32 <= FRAMES,
            "expected at least 32x fewer syncs than frames, got {syncs} syncs for {FRAMES} frames"
        );

        // 5. The log that produced those 16 syncs is complete and ordered.
        let sequences = on_disk_sequences(&wal_path);
        assert_eq!(sequences.len(), FRAMES);
        for (index, seq) in sequences.iter().enumerate() {
            assert_eq!(*seq, index as u64 + 1, "on-disk sequence is not ascending");
        }
        let fresh = anti_cheat_fixture_engine();
        let summary = replay_wal(&wal_path, &fresh).unwrap();
        assert_eq!(summary.valid_frames, FRAMES as u64);
        assert_eq!(summary.truncate_to_offset, None);
        // The 1,000 frames moved exactly the money the 1,000 commits moved.
        assert_eq!(
            fresh.account("acct-bench-sink").unwrap().balance_minor,
            engine.account("acct-bench-sink").unwrap().balance_minor
        );
    }

    /// The other half of the anti-cheat pair: a zero window really does force
    /// one sync per frame, so the `(1, 0)` config Task 4 measures is a real
    /// tradeoff rather than a label.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn mode_c_window_forces_a_sync_per_frame() {
        let directory = BenchTempDir::new().expect("temporary directory");
        let wal_path = directory.path().join("window-zero.wal");
        const FRAMES: usize = 1_000;
        const BATCH_MAX: usize = 64;

        let (lengths, _engine) = sequential_commit_lengths(&wal_path, FRAMES, BATCH_MAX, 0).await;
        let after_final_flush = std::fs::metadata(&wal_path).unwrap().len();
        let frame_size = after_final_flush / FRAMES as u64;
        assert!(frame_size > 0);

        // With window_us = 0 the writer flushes the open batch before every
        // append, so frame k is durable before frame k + 1 is buffered.
        assert_eq!(
            lengths[0], 0,
            "the first append has no earlier batch to flush"
        );
        for (index, length) in lengths.iter().enumerate().skip(1) {
            assert_eq!(
                *length,
                index as u64 * frame_size,
                "a zero window must sync every frame individually"
            );
        }
        assert_eq!(after_final_flush, FRAMES as u64 * frame_size);
        let transitions = durable_transitions(&lengths);
        assert_eq!(transitions, FRAMES - 1);
        assert_eq!(transitions + 1, FRAMES, "a zero window syncs every frame");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn mode_b_and_c_conserve_supply() {
        let mode_b = run_mode_b(
            TEST_ACCOUNTS,
            TEST_TRANSFERS,
            TEST_CONCURRENCY,
            TEST_SEED,
            distinct_selector,
        )
        .await
        .expect("mode b run");
        let mode_c = run_mode_c(
            SMALL_ACCOUNTS,
            SMALL_TRANSFERS,
            TEST_CONCURRENCY,
            TEST_SEED,
            small_distinct_selector,
            &[(64, 100)],
        )
        .await
        .expect("mode c run");

        for result in [&mode_b, &mode_c[0]] {
            assert_eq!(result.summary.count, result.transfers as u64);
            assert_eq!(result.summary.errors, 0);
            assert!(
                result.invariant_ok,
                "conservation must hold after the run: {:?}",
                result.summary
            );
            assert_eq!(result.net_sum_minor, 0);
            assert_eq!(result.distinct_transfer_ids, result.transfers);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn mode_c_orders_frames_monotonically() {
        let accounts = SMALL_ACCOUNTS;
        let transfers = SMALL_TRANSFERS;
        let (outcome, directory) = run_core_for_test(
            accounts,
            transfers,
            2,
            TEST_SEED,
            small_distinct_selector,
            64,
            100,
        )
        .await;
        let wal_path = directory.path().join(WAL_FILE_NAME);

        // Funding frames come first, then the workload frames: one strictly
        // ascending run of sequences.
        let sequences = on_disk_sequences(&wal_path);
        assert_eq!(sequences.len(), accounts + transfers);
        for (index, seq) in sequences.iter().enumerate() {
            assert_eq!(
                *seq,
                index as u64 + 1,
                "on-disk frame sequences must be strictly ascending"
            );
        }

        // Replaying the log into a fresh, zero-balance engine rebuilds the
        // exact final state (balances and versions) of the live engine.
        let fresh = replay_into_fresh(&wal_path, &outcome.final_accounts, transfers);
        assert_eq!(fresh.accounts(), outcome.final_accounts);
        assert!(fresh.invariant_ok().unwrap());
        assert_eq!(outcome.summary.errors, 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn mode_c_variants_all_conserve_supply() {
        let results = run_mode_c(
            SMALL_ACCOUNTS,
            SMALL_TRANSFERS,
            TEST_CONCURRENCY,
            TEST_SEED,
            small_distinct_selector,
            MATRIX_BATCH_CONFIGS,
        )
        .await
        .expect("every batch variant");

        assert_eq!(results.len(), MATRIX_BATCH_CONFIGS.len());
        for (result, &(batch_max, window_us)) in results.iter().zip(MATRIX_BATCH_CONFIGS) {
            assert_eq!(result.mode, MODE_C_LABEL);
            assert_eq!(result.batch_config, Some((batch_max, window_us)));
            assert_eq!(result.accounts, SMALL_ACCOUNTS);
            assert_eq!(result.transfers, SMALL_TRANSFERS);
            assert_eq!(result.summary.count, SMALL_TRANSFERS as u64);
            assert_eq!(
                result.summary.errors, 0,
                "batch config ({batch_max}, {window_us}) rejected valid selections: {:?}",
                result.summary
            );
            assert_eq!(result.summary.retries, 0);
            assert!(result.invariant_ok);
            assert_eq!(result.net_sum_minor, 0);
            assert_eq!(result.distinct_transfer_ids, SMALL_TRANSFERS);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn mode_b_and_c_receipts_are_distinct_and_deterministic() {
        // Determinism: the same seed replays the same receipts when a single
        // worker claims every transfer (no interleaving).
        let (first, _first_directory) =
            run_core_for_test(TEST_ACCOUNTS, 200, 1, TEST_SEED, distinct_selector, 64, 100).await;
        let (second, _second_directory) =
            run_core_for_test(TEST_ACCOUNTS, 200, 1, TEST_SEED, distinct_selector, 64, 100).await;
        assert_eq!(first.transfer_ids, second.transfer_ids);
        assert_eq!(first.summary.count, 200);
        assert_eq!(first.summary.errors, 0);

        // Modes B and C name the same transfer identically: a receipt is a
        // pure function of (workload plan, commit sequence), never of the
        // batching that carried it. Mode B's writer knobs come from Settings.
        let settings = Settings::load().expect("settings");
        let directory = BenchTempDir::new().expect("temporary directory");
        let default_settings_run = run_engine_workload(
            &directory.path().join(WAL_FILE_NAME),
            WorkloadRequest {
                accounts: TEST_ACCOUNTS,
                transfers: 200,
                concurrency: 1,
                seed: TEST_SEED,
                selector: distinct_selector,
                writer: WriterConfig::FromSettings(settings),
            },
        )
        .await
        .expect("default-settings run");
        assert_eq!(default_settings_run.transfer_ids, first.transfer_ids);

        // Concurrent committers never share or lose a receipt: exactly one
        // distinct id per transfer, in both modes.
        let (concurrent_b, _b_directory) = run_core_for_test(
            TEST_ACCOUNTS,
            TEST_TRANSFERS,
            TEST_CONCURRENCY,
            TEST_SEED,
            distinct_selector,
            256,
            100,
        )
        .await;
        let (concurrent_c, _c_directory) = run_core_for_test(
            TEST_ACCOUNTS,
            TEST_TRANSFERS,
            TEST_CONCURRENCY,
            TEST_SEED,
            distinct_selector,
            64,
            100,
        )
        .await;
        for outcome in [&concurrent_b, &concurrent_c] {
            let ids = committed_ids(outcome);
            assert_eq!(ids.len(), TEST_TRANSFERS, "no receipt may be lost");
            let unique: BTreeSet<&String> = ids.iter().collect();
            assert_eq!(
                unique.len(),
                TEST_TRANSFERS,
                "no two committers may share a receipt"
            );
            assert!(
                ids.iter().all(|id| id.len() == 64),
                "transfer ids are 32-byte lowercase hex"
            );
            assert_eq!(outcome.summary.errors, 0);
        }

        // Every plan index received a receipt in the concurrent runs too, so
        // nothing was dropped between the claim and the commit.
        for outcome in [&concurrent_b, &concurrent_c] {
            assert_eq!(
                outcome.transfer_ids.iter().flatten().count(),
                TEST_TRANSFERS
            );
        }
    }

    #[tokio::test]
    async fn run_functions_reject_degenerate_parameters() {
        // Fewer than two accounts, no transfers, no workers.
        assert!(matches!(
            run_mode_b(1, 16, 1, TEST_SEED, distinct_selector).await,
            Err(ModeError::TooFewAccounts { accounts: 1 })
        ));
        assert!(matches!(
            run_mode_b(16, 0, 1, TEST_SEED, distinct_selector).await,
            Err(ModeError::NoTransfers { transfers: 0 })
        ));
        assert!(matches!(
            run_mode_b(16, 16, 0, TEST_SEED, distinct_selector).await,
            Err(ModeError::NoWorkers { concurrency: 0 })
        ));
        // A zero batch_max would silently measure a different config.
        assert!(matches!(
            run_mode_c(16, 16, 1, TEST_SEED, distinct_selector, &[(0, 100)]).await,
            Err(ModeError::InvalidBatchMax { batch_max: 0 })
        ));
        // No configs is not an error: nothing was measured, so nothing is
        // reported.
        assert!(run_mode_c(16, 16, 1, TEST_SEED, distinct_selector, &[])
            .await
            .expect("empty config list")
            .is_empty());
    }
}
