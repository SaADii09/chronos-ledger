//! Mode A — the naive row-locking baseline on the SQLite fallback.
//!
//! This mode is the honest "traditional database" contender of the Step 4
//! benchmark suite: every single transfer gets its **own** SQLite
//! transaction that
//!
//! 1. opens with `BEGIN IMMEDIATE` — the write lock is taken the moment the
//!    transfer starts, exactly like a naive `SELECT ... FOR UPDATE`
//!    row-locking baseline would (a deferred `BEGIN` is *not* acceptable,
//!    it would only take the write lock at the first `UPDATE`);
//! 2. `SELECT`s both account rows;
//! 3. checks the request (amount, self-transfer, existence, currency,
//!    funds) — a refusal stays inside the transaction and is counted as an
//!    `errors` observation, exactly like the engine's rejections;
//! 4. `UPDATE`s the debit leg and the credit leg (integer minor units with
//!    checked arithmetic, the same discipline as the engine);
//! 5. `INSERT`s one audit row;
//! 6. `COMMIT`s.
//!
//! One round trip per transfer: no batching, no multi-row statements, no
//! prepared-statement tricks beyond a plain [`SqlitePool`].
//!
//! ## Honesty rules encoded here
//!
//! * **Label.** The reported `db_backend` label is
//!   [`crate::storage::db_label`]`("sqlite")` — the exact canonical string
//!   `/health` reports for the fallback backend. Mode A always drives the
//!   SQLite fallback it constructs in a private scratch directory (never a
//!   Postgres it did not measure), so the label is `sqlite_fallback` in
//!   every environment, including a developer machine with `DATABASE_URL`
//!   set.
//! * **Concurrency.** `concurrency` worker tasks pull transfers from one
//!   shared atomic counter — real parallel work on a multi-thread runtime,
//!   never a serial loop wearing a concurrency costume. The SQLite write
//!   lock is genuinely contended, which is the whole point of the baseline.
//! * **Scratch data.** The database lives in a process-private scratch
//!   directory under the OS temp dir and is removed when the run ends; the
//!   repository `data/` directory is never touched.
//! * **Statistics.** Timing percentiles/throughput are `f64` statistics
//!   ([`StatsSummary`]) and never feed ledger arithmetic: ledger math stays
//!   integer minor units.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions, SqliteSynchronous};

use crate::bench::stats::StatsError;
use crate::bench::{AccountSelector, BenchRng, StatsSummary};
use crate::config::{DbMode, Settings};
use crate::domain::{AccountKind, Currency};

/// The exact statement the per-transfer transaction opens with.
///
/// `IMMEDIATE` (not deferred) takes the SQLite write lock at `BEGIN`, so
/// each naive transfer serializes against every other one at the instant it
/// starts — the row-locking property the baseline exists to demonstrate.
const BEGIN_IMMEDIATE: &str = "BEGIN IMMEDIATE";

/// Stored `kind` code of the only overdraftable account class (mirrors
/// `storage::kind_to_str`; see
/// [`crate::domain::AccountKind::allows_overdraft`]).
const ISSUANCE_KIND: &str = "ISSUANCE";

/// Move size of one baseline transfer, in minor units.
const TRANSFER_AMOUNT_MINOR: i64 = 1_000;

/// Per-account seed funding in minor units. Generous on purpose: the seeded
/// population is a zero-sum ledger, not a drainable faucet, so a workload is
/// measured on transfers that commit, not on rejections.
const SEED_FUNDING_MINOR: i64 = 1_000_000_000;

/// Currency of every seeded account (and of every baseline transfer): a
/// single-currency population, so cross-currency legs never appear.
const SEED_CURRENCY: Currency = Currency::Usd;

/// SQLite busy timeout for the baseline pool. Contended workers queue on the
/// write lock instead of failing the run on a transient `SQLITE_BUSY`; this
/// is contention handling, not a pooling trick (the pool itself stays a
/// plain, small pool).
const BUSY_TIMEOUT: Duration = Duration::from_secs(30);

/// Connection cap of the baseline pool (the same small cap the service's own
/// [`crate::storage::SqliteBackend`] fallback uses — no pooling tricks).
const POOL_MAX_CONNECTIONS: u32 = 4;

const SQL_CREATE_ACCOUNTS: &str = r#"
    CREATE TABLE IF NOT EXISTS bench_accounts (
        account_id    TEXT PRIMARY KEY,
        currency      TEXT NOT NULL,
        kind          TEXT NOT NULL,
        balance_minor INTEGER NOT NULL,
        version       INTEGER NOT NULL
    )
"#;

const SQL_CREATE_AUDIT: &str = r#"
    CREATE TABLE IF NOT EXISTS bench_audit (
        audit_id          INTEGER PRIMARY KEY,
        debit_account_id  TEXT NOT NULL,
        credit_account_id TEXT NOT NULL,
        amount_minor      INTEGER NOT NULL,
        currency          TEXT NOT NULL
    )
"#;

const SQL_INSERT_ACCOUNT: &str = r#"
    INSERT INTO bench_accounts (account_id, currency, kind, balance_minor, version)
    VALUES (?, ?, ?, ?, ?)
"#;

const SQL_SELECT_ACCOUNT: &str = r#"
    SELECT balance_minor, currency, kind
    FROM bench_accounts
    WHERE account_id = ?
"#;

const SQL_SET_BALANCE: &str = r#"
    UPDATE bench_accounts
    SET balance_minor = ?, version = version + 1
    WHERE account_id = ?
"#;

const SQL_INSERT_AUDIT: &str = r#"
    INSERT INTO bench_audit (debit_account_id, credit_account_id, amount_minor, currency)
    VALUES (?, ?, ?, ?)
"#;

const SQL_SUM_BALANCES: &str = r#"
    SELECT balance_minor FROM bench_accounts
"#;

/// Result of one measured Mode A run.
#[derive(Debug, Clone, PartialEq)]
pub struct ModeAResult {
    /// Canonical backend label (`sqlite_fallback`) — the string
    /// [`crate::storage::db_label`] returns and `/health` reports.
    pub label: &'static str,
    /// Measured statistics of the concurrent transfer phase.
    pub summary: StatsSummary,
    /// Accounts seeded into the run.
    pub accounts: usize,
    /// Transfers attempted by the run.
    pub transfers: usize,
    /// `true` when the final balance sum is exactly zero (conservation).
    pub invariant_ok: bool,
    /// Final sum of all balances (zero for a conserved ledger).
    pub net_sum_minor: i64,
}

/// Errors that abort a Mode A run. Deliberately distinct from the ledger's
/// rejection channel: a rejected transfer is a *counted observation*
/// ([`StatsSummary::errors`]), never a run failure.
#[derive(Debug, thiserror::Error)]
pub enum BenchError {
    /// Storage layer failure (pool open, SQL execution).
    #[error("storage error: {0}")]
    Storage(#[from] sqlx::Error),
    /// Statistics failure (currently only an empty run's missing
    /// percentiles).
    #[error("statistics error: {0}")]
    Stats(#[from] StatsError),
    /// Scratch-directory I/O failure.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// Ledger state left the persistence contract (e.g. the final balance
    /// sum cannot be represented in `i64`).
    #[error("ledger state out of contract: {0}")]
    Invariant(String),
}

/// The canonical backend label Mode A reports: [`crate::storage::db_label`]
/// applied to the SQLite fallback actually driven — the same string `/health`
/// exposes when `DATABASE_URL` is unset or unreachable.
fn mode_a_db_label() -> &'static str {
    crate::storage::db_label("sqlite")
}

/// Runs the Mode A baseline: seeds `accounts` zero-sum funded accounts into
/// a private SQLite database inside a scratch directory, attempts
/// `transfers` naive per-transfer transactions from `concurrency` worker
/// tasks, and reports the measured statistics.
///
/// The account pair of every transfer comes from `selector` driven by a
/// [`BenchRng`] seeded with `seed`. The whole plan is drawn **before** the
/// measured phase, so the workload of a cell is identical regardless of how
/// workers interleave (and reproducible from the seed alone).
///
/// Rejections (overdraft, invalid selection) are counted in
/// [`StatsSummary::errors`] with their latency still recorded as an
/// observation, and `retries` is always zero: the naive baseline has no
/// retry path. `concurrency == 0` runs single-worker (a zero-worker run
/// would deadlock on an empty work queue).
pub async fn run_mode_a(
    accounts: usize,
    transfers: usize,
    concurrency: usize,
    seed: u64,
    selector: AccountSelector,
) -> Result<ModeAResult, BenchError> {
    if accounts == 0 {
        return Err(BenchError::Invariant(
            "mode A needs at least one account to transfer between".to_string(),
        ));
    }
    // A zero-worker run would never start the first transfer; a single
    // worker is the honest minimum (documented above).
    let workers = concurrency.max(1);

    // Scratch state: private directory under the OS temp dir, removed with
    // the run. The repository `data/` directory is never involved.
    let scratch = BenchTempDir::new("mode_a")?;
    let settings = Settings {
        db_mode: DbMode::Auto,
        database_url: None,
        redis_url: None,
        wal_path: scratch.path().join("chronos.wal"),
        ledger_port: 8080,
        enable_bench: false,
        wal_batch_max: 256,
        wal_batch_window_us: 100,
    };
    let pool = open_pool(&bench_db_path(&settings.wal_path)).await?;
    seed_accounts(&pool, accounts).await?;

    // Deterministic workload: the full transfer plan is drawn from the seeded
    // PRNG before the measured phase, so a cell's account sequence does not
    // depend on how the workers happen to interleave.
    let mut rng = BenchRng::from_seed(seed);
    let plan: Arc<Vec<(usize, usize)>> =
        Arc::new((0..transfers).map(|_| selector(&mut rng)).collect());
    let next_transfer = Arc::new(AtomicUsize::new(0));

    // The measured phase: `workers` tasks pulling transfers from one shared
    // counter — real parallel work, contended write lock.
    let mut handles = Vec::with_capacity(workers);
    let started = Instant::now();
    for _worker in 0..workers {
        let pool = pool.clone();
        let plan = Arc::clone(&plan);
        let next_transfer = Arc::clone(&next_transfer);
        handles.push(tokio::spawn(async move {
            drive_worker(&pool, &plan, &next_transfer).await
        }));
    }

    let mut latencies: Vec<f64> = Vec::with_capacity(transfers);
    let mut errors: u64 = 0;
    for handle in handles {
        let (worker_latencies, worker_errors) = handle.await.map_err(|join_error| {
            BenchError::Invariant(format!("mode A worker task failed: {join_error}"))
        })??;
        latencies.extend(worker_latencies);
        errors += worker_errors;
    }
    let elapsed = started.elapsed();

    // Conservation check over the persisted state: integer-only, checked
    // i128 accumulation exactly like the engine's `net_sum_minor`.
    let net_sum_minor = final_balance_sum(&pool, accounts).await?;

    let summary = StatsSummary::from_latencies(&latencies, elapsed, errors, 0)?;
    Ok(ModeAResult {
        label: mode_a_db_label(),
        summary,
        accounts,
        transfers,
        invariant_ok: net_sum_minor == 0,
        net_sum_minor,
    })
}

/// One worker's attempt loop: pulls transfer indexes from the shared
/// counter until the plan is exhausted, recording per-attempt latency and
/// the rejection count. Infrastructure failures propagate as `Err` and
/// abort the run; ledger rejections are counted, never propagated.
async fn drive_worker(
    pool: &SqlitePool,
    plan: &[(usize, usize)],
    next_transfer: &AtomicUsize,
) -> Result<(Vec<f64>, u64), BenchError> {
    let mut latencies: Vec<f64> = Vec::new();
    let mut errors: u64 = 0;
    loop {
        let index = next_transfer.fetch_add(1, Ordering::Relaxed);
        if index >= plan.len() {
            break;
        }
        let (debit_index, credit_index) = plan[index];
        let started = Instant::now();
        let outcome = apply_naive_transfer(
            pool,
            &account_id(debit_index),
            &account_id(credit_index),
            TRANSFER_AMOUNT_MINOR,
            Currency::Usd,
        )
        .await?;
        // A rejection is still an attempted transfer: one observation, one
        // error, one recorded latency (the stats contract).
        latencies.push(started.elapsed().as_secs_f64() * 1_000.0);
        if outcome.is_some() {
            errors += 1;
        }
    }
    Ok((latencies, errors))
}

/// Applies one transfer through the naive per-transfer transaction.
///
/// `Ok(None)` means committed; `Ok(Some(_))` means rejected (counted by the
/// caller as an error, with the transaction rolled back by dropping it);
/// `Err(_)` is an infrastructure failure that aborts the run.
async fn apply_naive_transfer(
    pool: &SqlitePool,
    debit_account_id: &str,
    credit_account_id: &str,
    amount_minor: i64,
    currency: Currency,
) -> Result<Option<Rejected>, BenchError> {
    // One transaction per transfer, opened IMMEDIATE: the write lock is
    // taken at BEGIN, so the baseline serializes against every concurrent
    // transfer from its very first statement.
    let mut tx = pool.begin_with(BEGIN_IMMEDIATE).await?;

    let debit: Option<(i64, String, String)> = sqlx::query_as(SQL_SELECT_ACCOUNT)
        .bind(debit_account_id)
        .fetch_optional(&mut *tx)
        .await?;
    let credit: Option<(i64, String, String)> = sqlx::query_as(SQL_SELECT_ACCOUNT)
        .bind(credit_account_id)
        .fetch_optional(&mut *tx)
        .await?;

    // Validation mirrors the engine's rejection order: amount, self
    // transfer, existence, currency, funds. A rejection drops `tx`, which
    // rolls the transaction back — no balance moves, no audit row.
    if amount_minor <= 0 {
        return Ok(Some(Rejected::InvalidAmount));
    }
    if debit_account_id == credit_account_id {
        return Ok(Some(Rejected::SelfTransfer));
    }
    let Some((debit_balance, debit_currency, debit_kind)) = debit else {
        return Ok(Some(Rejected::UnknownAccount));
    };
    let Some((credit_balance, credit_currency, _credit_kind)) = credit else {
        return Ok(Some(Rejected::UnknownAccount));
    };
    if debit_currency != currency.as_str() || credit_currency != currency.as_str() {
        return Ok(Some(Rejected::CurrencyMismatch));
    }
    if debit_kind != ISSUANCE_KIND && debit_balance < amount_minor {
        return Ok(Some(Rejected::InsufficientFunds));
    }
    // Checked arithmetic before any mutation keeps failures atomic and keeps
    // ledger math in integers (SQLite would silently promote an overflowing
    // `balance_minor - ?` to a float otherwise).
    let (debit_after, credit_after) = match (
        debit_balance.checked_sub(amount_minor),
        credit_balance.checked_add(amount_minor),
    ) {
        (Some(debit), Some(credit)) => (debit, credit),
        (None, _) => return Ok(Some(Rejected::InsufficientFunds)),
        (_, None) => return Ok(Some(Rejected::InvalidAmount)),
    };

    sqlx::query(SQL_SET_BALANCE)
        .bind(debit_after)
        .bind(debit_account_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(SQL_SET_BALANCE)
        .bind(credit_after)
        .bind(credit_account_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(SQL_INSERT_AUDIT)
        .bind(debit_account_id)
        .bind(credit_account_id)
        .bind(amount_minor)
        .bind(currency.as_str())
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok(None)
}

/// A transfer the baseline refused. Counted as an `errors` observation in
/// [`StatsSummary`], never retried (the naive baseline has no retry path).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rejected {
    /// Non-positive amount (mirrors the engine's malformed-request class).
    InvalidAmount,
    /// Debit and credit legs are the same account.
    SelfTransfer,
    /// A selected account id is missing (unreachable for in-range
    /// selectors; defensive so a corrupt state cannot silently pass).
    UnknownAccount,
    /// Leg currencies do not both match the request currency.
    CurrencyMismatch,
    /// Debit leg is a non-issuance account with too low a balance.
    InsufficientFunds,
}

/// Opens the baseline SQLite pool: plain small pool, default rollback
/// journal, explicit FULL synchronous durability, generous busy timeout for
/// contended writers. No WAL, no pooling tricks.
async fn open_pool(db_path: &Path) -> Result<SqlitePool, BenchError> {
    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .create_if_missing(true)
        .busy_timeout(BUSY_TIMEOUT)
        // The honest naive configuration: the SQLite default (FULL) made
        // explicit — every commit is durable, which is what the synchronous
        // `fsync` cost of a naive baseline is about.
        .synchronous(SqliteSynchronous::Full);
    let pool = SqlitePoolOptions::new()
        .max_connections(POOL_MAX_CONNECTIONS)
        .connect_with(options)
        .await?;
    Ok(pool)
}

/// Creates the bench-local tables if missing. Idempotent.
async fn create_schema(pool: &SqlitePool) -> Result<(), BenchError> {
    sqlx::query(SQL_CREATE_ACCOUNTS).execute(pool).await?;
    sqlx::query(SQL_CREATE_AUDIT).execute(pool).await?;
    Ok(())
}

/// Seeds `accounts` zero-sum funded accounts in one setup transaction.
///
/// Every user account is funded with [`SEED_FUNDING_MINOR`] and paired with
/// an issuance account holding the exact negation, so the seeded global sum
/// is zero by construction; an odd trailing account is funded at zero
/// (an unpaired non-zero balance would break zero-sum). Mirrors the engine's
/// seeding convention where only issuance accounts may overdraft.
async fn seed_accounts(pool: &SqlitePool, accounts: usize) -> Result<(), BenchError> {
    create_schema(pool).await?;
    let mut tx = pool.begin_with(BEGIN_IMMEDIATE).await?;
    for index in 0..accounts {
        let (kind, balance) = seeded_profile(accounts, index);
        sqlx::query(SQL_INSERT_ACCOUNT)
            .bind(account_id(index))
            .bind(SEED_CURRENCY.as_str())
            .bind(kind_code(kind))
            .bind(balance)
            .bind(0_i64)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Funding profile `(kind, balance_minor)` of the account at `index`.
fn seeded_profile(accounts: usize, index: usize) -> (AccountKind, i64) {
    if accounts % 2 == 1 && index + 1 == accounts {
        // Odd trailing account: zero, so the zero-sum invariant holds.
        return (AccountKind::User, 0);
    }
    match index % 2 {
        0 => (AccountKind::User, SEED_FUNDING_MINOR),
        _ => (AccountKind::Issuance, -SEED_FUNDING_MINOR),
    }
}

/// Canonical stored code for an [`AccountKind`] (mirrors
/// `storage::kind_to_str`).
fn kind_code(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::User => "USER",
        AccountKind::Merchant => "MERCHANT",
        AccountKind::Treasury => "TREASURY",
        AccountKind::Issuance => ISSUANCE_KIND,
    }
}

/// Account id for an index: zero-padded so ids sort in index order.
fn account_id(index: usize) -> String {
    format!("bench-acct-{index:06}")
}

/// Sums every persisted balance with checked `i128` arithmetic — the same
/// ledger discipline as `LedgerEngine::net_sum_minor`. Returns the sum as
/// `i64`, or an error when the persisted state violates the contract
/// (wrong row count, unrepresentable sum).
async fn final_balance_sum(pool: &SqlitePool, accounts: usize) -> Result<i64, BenchError> {
    let balances: Vec<(i64,)> = sqlx::query_as(SQL_SUM_BALANCES).fetch_all(pool).await?;
    if balances.len() != accounts {
        return Err(BenchError::Invariant(format!(
            "expected {accounts} account rows, found {}",
            balances.len()
        )));
    }
    let mut total: i128 = 0;
    for (balance,) in &balances {
        total = total
            .checked_add(i128::from(*balance))
            .ok_or_else(|| BenchError::Invariant("balance sum overflowed i128".to_string()))?;
    }
    i64::try_from(total)
        .map_err(|_| BenchError::Invariant("balance sum outside the i64 range".to_string()))
}

/// Local SQLite scratch path for a WAL path: `<wal_path>.bench_a.db`.
fn bench_db_path(wal_path: &Path) -> PathBuf {
    let mut path = wal_path.as_os_str().to_os_string();
    path.push(".bench_a.db");
    PathBuf::from(path)
}

/// Process-private scratch directory under the OS temp dir, removed on drop.
///
/// Benchmark scratch data must never land in the repository `data/`
/// directory and must not outlive the run. `tempfile::tempdir()` would be
/// the natural choice, but `tempfile` is a dev-dependency here and this
/// module is library code linked into the `bench` binary (dev-dependencies
/// are not available there), so the guard is built from `std` only: unique
/// per process and per run, and always cleaned up.
struct BenchTempDir {
    path: PathBuf,
}

impl BenchTempDir {
    fn new(tag: &str) -> Result<Self, BenchError> {
        static UNIQUE: AtomicU64 = AtomicU64::new(0);
        let unique = UNIQUE.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since_epoch| since_epoch.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "chronos-ledger-{tag}-{}-{nanos}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for BenchTempDir {
    fn drop(&mut self) {
        // A failed cleanup must not fail the run: the directory is scratch.
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wall-clock ceiling for the small-scale Mode A unit tests: generous,
    /// because every transfer commits with SQLite `synchronous = FULL` and
    /// a debug build's `fsync` cost dominates the small-scale runs; still
    /// bounded so a deadlock fails loudly instead of hanging the suite.
    const SLOW_TEST_TIMEOUT: Duration = Duration::from_secs(300);

    /// Defines a non-capturing uniform account-pair selector over `accounts`
    /// accounts (collisions are nudged apart so the baseline never sees a
    /// self-selection). A nested `fn` (not a closure) so it coerces to the
    /// [`AccountSelector`] function pointer.
    macro_rules! uniform_pair_selector {
        ($name:ident, $accounts:expr) => {
            fn $name(rng: &mut BenchRng) -> (usize, usize) {
                let debit = rng.next_usize($accounts);
                let mut credit = rng.next_usize($accounts);
                if credit == debit {
                    credit = (credit + 1) % $accounts;
                }
                (debit, credit)
            }
        };
    }

    uniform_pair_selector!(uniform_pair_200, 200);
    uniform_pair_selector!(uniform_pair_64, 64);

    /// A selector whose every pick is an invalid self-selection.
    fn self_pair(rng: &mut BenchRng) -> (usize, usize) {
        let _ = rng;
        (0, 0)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn mode_a_runs_and_reports_tps() {
        let result = tokio::time::timeout(
            SLOW_TEST_TIMEOUT,
            run_mode_a(200, 2_000, 2, 0x5EED_A0A0, uniform_pair_200),
        )
        .await
        .expect("mode a run must finish inside the generous test timeout")
        .expect("mode a run must succeed");

        assert_eq!(result.label, "sqlite_fallback");
        assert_eq!(result.accounts, 200);
        assert_eq!(result.transfers, 2_000);
        assert_eq!(
            result.summary.count, 2_000,
            "every attempted transfer is one recorded observation"
        );
        assert_eq!(
            result.summary.errors, 0,
            "the generously funded uniform workload must not reject"
        );
        assert_eq!(
            result.summary.retries, 0,
            "the naive baseline never retries"
        );
        assert!(
            result.summary.tps.is_finite(),
            "no NaN may enter the results"
        );
        assert!(
            result.summary.tps > 0.0,
            "measured throughput must be positive"
        );
        assert!(result.summary.p50_ms.is_finite());
        assert!(
            result.summary.p99_ms >= result.summary.p50_ms,
            "the tail must sit above the median"
        );
        assert!(result.invariant_ok, "zero-sum conservation must hold");
        assert_eq!(result.net_sum_minor, 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn mode_a_rejects_overdraft_and_counts_errors() {
        // (a) The transaction itself refuses an overdraft: no balance moves
        //     and no audit row appears.
        let dir = tempfile::tempdir().expect("temp dir");
        let pool = open_pool(&dir.path().join("mode_a_overdraft.db"))
            .await
            .expect("pool");
        create_schema(&pool).await.expect("schema");
        for (index, balance) in [(0usize, 50_i64), (1, 500)] {
            sqlx::query(SQL_INSERT_ACCOUNT)
                .bind(account_id(index))
                .bind("USD")
                .bind("USER")
                .bind(balance)
                .bind(0_i64)
                .execute(&pool)
                .await
                .expect("seed account");
        }

        let rejected =
            apply_naive_transfer(&pool, &account_id(0), &account_id(1), 100, Currency::Usd)
                .await
                .expect("infrastructure must not fail");
        assert_eq!(
            rejected,
            Some(Rejected::InsufficientFunds),
            "a 50-unit account cannot pay a 100-unit transfer"
        );

        let balances: Vec<(i64,)> =
            sqlx::query_as("SELECT balance_minor FROM bench_accounts ORDER BY account_id")
                .fetch_all(&pool)
                .await
                .expect("balances");
        assert_eq!(
            balances,
            vec![(50,), (500,)],
            "a rejection must not move money"
        );
        let audited: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM bench_audit")
            .fetch_one(&pool)
            .await
            .expect("audit count");
        assert_eq!(audited, (0,), "a rejected transfer must not be audited");

        // (b) End to end: an always-invalid selection is counted as an error
        //     on every attempt, observations still cover every transfer, and
        //     the zero-sum invariant survives the rejections.
        let result = tokio::time::timeout(SLOW_TEST_TIMEOUT, run_mode_a(64, 200, 2, 7, self_pair))
            .await
            .expect("mode a run must finish inside the generous test timeout")
            .expect("mode a run must succeed");

        assert_eq!(result.summary.count, 200);
        assert_eq!(
            result.summary.errors, 200,
            "every invalid selection is an error"
        );
        assert_eq!(result.summary.retries, 0);
        assert!(result.invariant_ok);
        assert_eq!(result.net_sum_minor, 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn mode_a_label_is_sqlite_fallback_without_database_url() {
        // `run_mode_a` is hermetic by design: it builds its own SQLite-only
        // settings inside a scratch directory and never consults the process
        // environment, so the canonical fallback label is reported with
        // `DATABASE_URL` unset (as this suite runs) and everywhere else.
        let result = tokio::time::timeout(
            SLOW_TEST_TIMEOUT,
            run_mode_a(64, 200, 2, 0x0BAD_C0DE, uniform_pair_64),
        )
        .await
        .expect("mode a run must finish inside the generous test timeout")
        .expect("mode a run must succeed");

        assert_eq!(result.label, "sqlite_fallback");
        // The exact string `/health` reports when no Postgres is connected:
        // `storage::db_label` maps everything that is not Postgres to the
        // SQLite fallback label.
        assert_eq!(result.label, crate::storage::db_label("sqlite"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn mode_a_uses_immediate_locking() {
        // (a) Source anchor: the transaction opens with the `BEGIN IMMEDIATE`
        //     constant the implementation passes to `begin_with`, and nowhere
        //     opens a deferred transaction (which would only lock at the
        //     first UPDATE and flatter the baseline).
        let source = include_str!("mode_a.rs");
        assert_eq!(BEGIN_IMMEDIATE, "BEGIN IMMEDIATE");
        assert!(
            source.contains("begin_with(BEGIN_IMMEDIATE)"),
            "the per-transfer transaction must open through `begin_with(BEGIN_IMMEDIATE)`"
        );
        assert!(
            !source.contains("begin_with(\"BEGIN\")"),
            "a deferred BEGIN would not take the write lock at open"
        );

        // (b) Behavioral anchor: while a foreign transaction holds the SQLite
        //     write lock, the baseline's own transfer cannot proceed — its
        //     transaction demands the write lock at open, not at the UPDATE.
        //     `busy_timeout(ZERO)` turns contention into an immediate error
        //     instead of a multi-second wait.
        let dir = tempfile::tempdir().expect("temp dir");
        let options = SqliteConnectOptions::new()
            .filename(dir.path().join("mode_a_locking.db"))
            .create_if_missing(true)
            .busy_timeout(Duration::ZERO);
        let pool = SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(options)
            .await
            .expect("pool");
        create_schema(&pool).await.expect("schema");
        seed_accounts(&pool, 4).await.expect("seed");

        // A concurrent worker holding the write lock the same naive way.
        let lock_holder = pool
            .begin_with(BEGIN_IMMEDIATE)
            .await
            .expect("the lock holder takes the write lock");
        let blocked = apply_naive_transfer(
            &pool,
            &account_id(0),
            &account_id(1),
            TRANSFER_AMOUNT_MINOR,
            Currency::Usd,
        )
        .await;
        assert!(
            blocked.is_err(),
            "the baseline transfer must not proceed while the write lock is held"
        );

        // Releasing the lock restores normal service.
        drop(lock_holder);
        let committed = apply_naive_transfer(
            &pool,
            &account_id(0),
            &account_id(1),
            TRANSFER_AMOUNT_MINOR,
            Currency::Usd,
        )
        .await
        .expect("the transfer must commit once the lock is released");
        assert_eq!(
            committed, None,
            "a valid transfer commits with no rejection"
        );
    }
}
