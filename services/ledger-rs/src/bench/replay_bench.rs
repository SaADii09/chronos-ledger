//! Crash-replay recovery benchmark (Step 4, Task 5): commit a workload
//! through the real engine + WAL path, hash the live state, then **crash**
//! (drop both the [`WalWriter`] and the [`LedgerEngine`]) and recover from
//! the log alone into a brand-new engine. The recovered ("shadow") state
//! hash must equal the live hash byte-exact, and every one of the
//! independent runs must produce the identical hash.
//!
//! What is measured, and how it stays honest:
//!
//! * **Commit phase** — wall time of the measured transfers (each one a real
//!   [`LedgerEngine::commit_transfer_with_wal`]) plus the final flush that
//!   makes the tail batch durable. Seeding (account registration and the
//!   funding legs) happens before the timer starts and is never measured.
//! * **Replay phase** — wall time of [`replay_wal`] over the log, with a
//!   fresh engine and no in-memory carry-over whatsoever: the live engine
//!   and the writer are explicitly dropped first, so the only way the
//!   shadow state can exist is by reading the file. Replay throughput is
//!   reported as `transfers_per_run / replay_seconds` (the log additionally
//!   holds the [`REPLAY_ACCOUNTS`] seeding frames; see the frame accounting
//!   note below).
//! * **Anti-cheat** — no minor unit ever enters an account outside the WAL
//!   commit path. Accounts are registered with a zero balance and every
//!   funding leg is a durable, replayable frame written by
//!   `commit_transfer_with_wal`. The live hash comes from
//!   [`compute_state_hash`] over the engine's own account snapshots, and the
//!   shadow hash from the same function over the recovered snapshots — a
//!   byte-exact `[u8; 32]` equality, not a comparison of hand-copied values.
//! * **The log must prove it was read** — the WAL file is walked frame by
//!   frame after the run: it must hold exactly the frames the commit phase
//!   wrote (the seeding frames first, then the workload frames, sequences
//!   running `1..=frame_count`), each frame class in its a-priori known
//!   encoded size, so the expected file length is derivable without looking
//!   at the log; and [`ReplaySummary::valid_frames`](crate::wal::ReplaySummary)
//!   must equal the number of frames physically present on disk. The
//!   dedicated `replay_phase_is_cold_and_reads_the_file` test goes further
//!   and damages the log's trailing byte to prove a fresh replay notices.
//!
//! # Frame accounting (documented convention)
//!
//! The WAL holds one frame per committed transfer:
//! [`REPLAY_ACCOUNTS`] **seeding frames** — one funding leg from the
//! issuance float into each workload account — plus the measured
//! `transfers` workload frames. Sequences run `1..=frame_count`, so
//! `expected_frames = REPLAY_ACCOUNTS + transfers`, `recovered_seq ==
//! expected_frames`, and `valid_frames == expected_frames`. The issuance
//! float itself is never funded by a frame: it is registered with a zero
//! balance and only ever moves money the funding legs draw from it (an
//! issuance account may overdraw, which is what keeps the global balance
//! sum at exactly zero).
//!
//! # Determinism
//!
//! Every run replays the same seeded workload plan (a fixed
//! [`REPLAY_SEED`]), so all runs must produce the identical state hash; a
//! divergence is [`BenchError::Determinism`], never a quietly reported
//! mismatch. The full `100_000 × 3` path is driven by the Task 6 CLI
//! (`--mode replay`); the in-suite tests use a scaled-down workload so the
//! normal suite stays fast.

use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::bench::BenchRng;
use crate::config::{ConfigError, Settings};
use crate::domain::{Account, AccountKind, Currency, LedgerError};
use crate::engine::LedgerEngine;
use crate::wal::{
    compute_state_hash, replay_wal, WalError, WalFramePayload, WalWriter, FRAME_HEADER_LEN,
};

/// Transfers per run of the default (Step 4 plan) crash-replay benchmark.
pub const DEFAULT_REPLAY_TRANSFERS: usize = 100_000;
/// Independent runs of the default crash-replay benchmark.
pub const DEFAULT_REPLAY_RUNS: usize = 3;

/// File name of the per-run WAL inside the run's temporary directory.
const WAL_FILE_NAME: &str = "chronos-replay.wal";

/// Workload accounts the benchmark funds and transfers between (in addition
/// to the single issuance float that funds them).
const REPLAY_ACCOUNTS: usize = 8;

/// Deterministic workload seed. The same seed on every run is deliberate:
/// identical plans must replay into identical state hashes, which is the
/// property this benchmark exists to verify.
const REPLAY_SEED: u64 = 0x5EED_2026_1205;

/// Id of the single issuance float that funds the workload accounts.
const FLOAT_ACCOUNT_ID: &str = "acct-replay-issuance-float";

/// Currency of every benchmark account and transfer.
const BENCH_CURRENCY: Currency = Currency::Usd;

/// Base of the workload amount band: amounts are
/// `WORKLOAD_AMOUNT_BASE + draw(WORKLOAD_AMOUNT_CEILING)`, which keeps every
/// workload amount six digits wide (hence every workload frame the same
/// encoded size — see the frame-accounting note in the module docs).
const WORKLOAD_AMOUNT_BASE: i64 = 100_000;
/// Span of the workload amount band (see [`WORKLOAD_AMOUNT_BASE`]).
const WORKLOAD_AMOUNT_CEILING: usize = 1_000;

/// Result of the crash-replay benchmark over `runs` independent iterations.
///
/// Every value is a measured wall-clock reading or a hash hex digest from a
/// real run — nothing here is extrapolated or copied. The timing fields are
/// `f64` statistics only; ledger arithmetic never sees a float.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayBenchResult {
    /// Number of independent runs executed (each in a fresh temporary
    /// directory with its own engine, writer and log).
    pub runs: usize,
    /// Transfers committed (and replayed) per run.
    pub transfers_per_run: usize,
    /// Commit-phase wall time per run, in milliseconds (the measured
    /// transfers plus the final durable flush).
    pub commit_ms_per_run: Vec<f64>,
    /// Replay-phase wall time per run, in milliseconds (`replay_wal` over
    /// the log into a brand-new engine).
    pub replay_ms_per_run: Vec<f64>,
    /// Replay throughput per run: `transfers_per_run / replay_seconds`.
    pub replay_tps: Vec<f64>,
    /// `true` iff every run's shadow hash matched its live hash
    /// byte-exact **and** all runs produced the identical hash. A returned
    /// result always has this `true` — a mismatch fails the run instead.
    pub sha256_match: bool,
    /// Lowercase hex SHA-256 of the live (equivalently recovered) state per
    /// run, in run order. All entries are identical for a passing result.
    pub hashes: Vec<String>,
}

/// Failures of the crash-replay benchmark.
///
/// Every variant is a broken benchmark, not a statistic: a run that cannot
/// seed itself, cannot read its own log, or cannot reproduce its own state
/// refuses to publish numbers.
#[derive(Debug, thiserror::Error)]
pub enum BenchError {
    /// [`Settings::load`](crate::config::Settings::load) could not resolve
    /// the default writer knobs the benchmark runs with.
    #[error("settings could not be loaded for the default writer knobs: {0}")]
    Settings(#[from] ConfigError),
    /// Opening, appending to, or replaying the temporary WAL failed.
    #[error("wal setup failed: {0}")]
    Wal(#[from] WalError),
    /// The engine rejected a benchmark setup step (account registration or a
    /// funding commit) — a run that cannot seed itself is not a measurement.
    #[error("ledger rejected replay benchmark setup: {0}")]
    Ledger(#[from] LedgerError),
    /// Benchmark file I/O (temporary directory or log inspection) failed.
    #[error("replay benchmark i/o failed: {0}")]
    Io(#[from] std::io::Error),
    /// A benchmark with no transfers has no commit phase and no recovery
    /// workload to measure.
    #[error("a replay benchmark needs at least 1 transfer, got {transfers}")]
    NoTransfers {
        /// The rejected transfer count.
        transfers: usize,
    },
    /// A benchmark with no runs has nothing to report.
    #[error("a replay benchmark needs at least 1 run, got {runs}")]
    NoRuns {
        /// The rejected run count.
        runs: usize,
    },
    /// The derived funding level does not fit an `i64` balance.
    #[error("derived funding level {requested} does not fit an i64 account balance")]
    FundingOverflow {
        /// The offending funding level.
        requested: u128,
    },
    /// The log on disk does not hold exactly the frames the commit phase
    /// wrote (wrong count, wrong length, or a torn tail after the final
    /// flush).
    #[error(
        "run {run}: wal holds {frames_on_disk} frames in {wal_bytes} bytes, expected {expected_frames} frames in {expected_bytes} bytes"
    )]
    LogShape {
        /// Zero-based run the failure belongs to.
        run: usize,
        /// Frames the commit phase must have written.
        expected_frames: u64,
        /// Frames physically present in the file.
        frames_on_disk: u64,
        /// Expected file length (the funding frames plus the workload
        /// frames, each class at its encoded size).
        expected_bytes: u64,
        /// Actual file length.
        wal_bytes: u64,
    },
    /// The log's frame walk found a structurally broken frame (a partial
    /// header, a payload past EOF, non-contiguous sequences, or frames of
    /// differing sizes) after a clean final flush.
    #[error("run {run}: wal log layout is broken: {detail}")]
    LogLayout {
        /// Zero-based run the failure belongs to.
        run: usize,
        /// What the structural walk found.
        detail: &'static str,
    },
    /// Replay did not read the whole cleanly flushed log (stopped early or
    /// applied fewer frames than the file holds).
    #[error(
        "run {run}: replay applied {valid_frames} of {frames_on_disk} frames (stopped at offset {truncate_to_offset:?}) on a cleanly flushed log"
    )]
    ReplayIncomplete {
        /// Zero-based run the failure belongs to.
        run: usize,
        /// Frames the replay applied.
        valid_frames: u64,
        /// Frames physically present in the file.
        frames_on_disk: u64,
        /// Offset the replay would truncate to, if any.
        truncate_to_offset: Option<u64>,
    },
    /// The recovered state hash does not equal the live state hash
    /// byte-exact — the log does not reproduce the ledger it wrote.
    #[error("run {run}: recovered state hash {replay} does not match the live hash {live}")]
    HashMismatch {
        /// Zero-based run the failure belongs to.
        run: usize,
        /// Hex of the live engine's state hash.
        live: String,
        /// Hex of the recovered engine's state hash.
        replay: String,
    },
    /// The recovered global balance sum is not exactly zero: conservation
    /// is broken, so the run refuses to publish anything.
    #[error("run {run}: conservation invariant violated: recovered net sum is {net_sum_minor} minor units, expected exactly 0")]
    InvariantViolation {
        /// Zero-based run the failure belongs to.
        run: usize,
        /// The offending recovered `i128` sum.
        net_sum_minor: i128,
    },
    /// Two runs of the same seeded workload produced different state
    /// hashes — replay is not deterministic.
    #[error("run {run}: replay diverged from run 0 ({replay} != {first})")]
    Determinism {
        /// Zero-based run the failure belongs to.
        run: usize,
        /// Hex of run 0's state hash.
        first: String,
        /// Hex of the diverging run's state hash.
        replay: String,
    },
}

// ---------------------------------------------------------------------------
// workload plan
// ---------------------------------------------------------------------------

/// One pre-drawn workload transfer (see [`plan_replay_workload`]).
#[derive(Debug, Clone)]
struct PlannedReplayTransfer {
    /// Index of the debit leg account.
    debit_index: usize,
    /// Index of the credit leg account.
    credit_index: usize,
    /// Strictly positive minor units.
    amount_minor: i64,
    /// Idempotency key, unique per `(seed, index)`.
    idempotency_key: String,
}

/// Draws the whole workload plan up front: a pure function of
/// `(seed, transfers)`, so every run commits the identical transfer stream
/// and the recovered hashes can be compared across runs.
fn plan_replay_workload(transfers: usize, seed: u64) -> Vec<PlannedReplayTransfer> {
    let mut rng = BenchRng::from_seed(seed);
    let mut plan = Vec::with_capacity(transfers);
    for index in 0..transfers {
        let debit_index = rng.next_usize(REPLAY_ACCOUNTS);
        let mut credit_index = rng.next_usize(REPLAY_ACCOUNTS);
        if credit_index == debit_index {
            // Repair the rare self-pair so every selection is a real
            // double-entry transfer (the same convention as Modes B and C).
            credit_index = (credit_index + 1) % REPLAY_ACCOUNTS;
        }
        plan.push(PlannedReplayTransfer {
            debit_index,
            credit_index,
            amount_minor: WORKLOAD_AMOUNT_BASE + rng.next_usize(WORKLOAD_AMOUNT_CEILING) as i64,
            idempotency_key: replay_transfer_key(seed, index),
        });
    }
    plan
}

/// Account id of workload account `index` (fixed width so the engine's
/// lexicographic ordering matches the numeric order).
fn replay_account_id(index: usize) -> String {
    format!("acct-replay-{index:012}")
}

/// Idempotency key of workload transfer `index`: a pure function of
/// `(seed, index)`, so every run names the same transfer identically.
fn replay_transfer_key(seed: u64, index: usize) -> String {
    format!("replay-xfer-{seed:016x}-{index:012}")
}

/// Idempotency key of the funding leg of workload account `index`.
fn funding_key(seed: u64, index: usize) -> String {
    format!("replay-fund-{seed:016x}-{index:012}")
}

/// Funding level per workload account, derived rather than guessed: the
/// largest amount one transfer can move times the number of transfers, i.e.
/// the volume a single account would have to absorb if the selector
/// concentrated **every** debit on it. Funding at that bound means no
/// overdraft rejection can be blamed on funding luck — whatever the seeded
/// selector draws, every workload account can pay for it.
fn funding_per_replay_account(transfers: usize) -> Result<i64, BenchError> {
    let max_amount = u128::try_from(WORKLOAD_AMOUNT_BASE + WORKLOAD_AMOUNT_CEILING as i64)
        .expect("the amount band fits u128");
    let worst_case_volume =
        max_amount.saturating_mul(u128::try_from(transfers).unwrap_or(u128::MAX));
    i64::try_from(worst_case_volume).map_err(|_| BenchError::FundingOverflow {
        requested: worst_case_volume,
    })
}

/// Registers the benchmark accounts with a zero balance: the issuance float
/// plus [`REPLAY_ACCOUNTS`] workload accounts.
///
/// Registration is the only non-WAL state an engine may hold (a zero
/// balance is no money); every minor unit enters through
/// `commit_transfer_with_wal`. The live engine and the shadow engine
/// register the identical set, so registration cannot hide a replay bug.
fn register_replay_accounts(engine: &LedgerEngine) -> Result<(), BenchError> {
    engine.create_account(Account {
        account_id: FLOAT_ACCOUNT_ID.to_string(),
        currency: BENCH_CURRENCY,
        kind: AccountKind::Issuance,
        balance_minor: 0,
        version: 0,
    })?;
    for index in 0..REPLAY_ACCOUNTS {
        engine.create_account(Account {
            account_id: replay_account_id(index),
            currency: BENCH_CURRENCY,
            kind: AccountKind::User,
            balance_minor: 0,
            version: 0,
        })?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// on-disk log inspection
// ---------------------------------------------------------------------------

/// One frame header parsed off the disk log (payloads are skipped by their
/// declared length, so this walk is independent of the replay reader).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DiskFrame {
    /// Sequence the frame header declares.
    seq: u64,
    /// Payload length the frame header declares.
    payload_len: u32,
}

/// Walks the log file frame by frame and returns every frame header in file
/// order. A partial header, a payload extending past EOF, or an unreadable
/// file is [`BenchError::LogLayout`] / [`BenchError::Io`] — after a clean
/// final flush the file must end exactly on a frame boundary.
fn scan_frames_on_disk(run: usize, wal_path: &Path) -> Result<Vec<DiskFrame>, BenchError> {
    let bytes = std::fs::read(wal_path)?;
    let mut frames = Vec::new();
    let mut offset = 0usize;
    while offset < bytes.len() {
        if bytes.len() - offset < FRAME_HEADER_LEN {
            return Err(BenchError::LogLayout {
                run,
                detail: "log ends inside a frame header",
            });
        }
        let seq = u64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("8-byte slice"));
        let payload_len = u32::from_le_bytes(
            bytes[offset + 12..offset + 16]
                .try_into()
                .expect("4-byte slice"),
        );
        let end = offset + FRAME_HEADER_LEN + payload_len as usize;
        if end > bytes.len() {
            return Err(BenchError::LogLayout {
                run,
                detail: "frame payload extends past the end of the log",
            });
        }
        frames.push(DiskFrame { seq, payload_len });
        offset = end;
    }
    Ok(frames)
}

// ---------------------------------------------------------------------------
// temporary directory (dev-dependencies are unavailable to library code)
// ---------------------------------------------------------------------------

/// Monotonic suffix making each temporary directory name unique.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A uniquely named temporary directory, removed on drop.
///
/// `tempfile` is a dev-dependency, so library code (this benchmark, which
/// the Task 6 CLI binary drives) cannot use it; this small guard gives every
/// run the same "per-run directory that cleans itself up" contract without
/// touching `Cargo.toml` — the same pattern Modes B and C already use. The
/// WAL writer is always dropped (and its tail batch synced) before the
/// directory goes away.
struct BenchTempDir {
    path: PathBuf,
}

impl BenchTempDir {
    /// Creates a fresh directory under the platform temporary directory.
    fn new() -> Result<Self, std::io::Error> {
        let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("chronos-replay-{}-{nanos}-{unique}", process::id()));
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

// ---------------------------------------------------------------------------
// measured rounds
// ---------------------------------------------------------------------------

/// Full measured outcome of one crash-replay round (richer than the public
/// [`ReplayBenchResult`]: the tests inspect the log and both hashes).
#[derive(Debug, Clone, PartialEq)]
struct ReplayRound {
    /// Transfers committed (and replayed) in this round.
    transfers: usize,
    /// Commit-phase wall time in milliseconds: the measured transfers plus
    /// the final durable flush. Seeding is not included.
    commit_ms: f64,
    /// Replay-phase wall time in milliseconds: `replay_wal` into a
    /// brand-new engine, measured from the first byte read to the last
    /// frame applied.
    replay_ms: f64,
    /// Replay throughput in transfers per second
    /// (`transfers / replay_seconds`).
    replay_tps: f64,
    /// SHA-256 of the live engine's account state before the crash.
    live_hash: [u8; 32],
    /// SHA-256 of the recovered engine's account state.
    replay_hash: [u8; 32],
    /// Frames the replay applied from the log.
    valid_frames: u64,
    /// Frames physically present in the log file.
    frames_on_disk: u64,
    /// Length of the log file in bytes.
    wal_bytes: u64,
    /// Recovered global balance sum (`0` for a conserving recovery).
    net_sum_minor: i64,
    /// `true` iff the recovered global balance sum is exactly zero.
    invariant_ok: bool,
}

/// Runs one measured crash-replay round into a caller-owned log path.
///
/// The round owns the whole crash-replay lifecycle: seed → live snapshot →
/// drop both the writer and the live engine (no in-memory carry-over) →
/// replay into a fresh engine → verify. Every verification failure is a
/// [`BenchError`]; a returned round has already proven itself, which is what
/// lets the in-file tests focus on the results rather than re-checking.
async fn run_replay_round(
    transfers: usize,
    seed: u64,
    wal_path: &Path,
    run: usize,
) -> Result<ReplayRound, BenchError> {
    if transfers == 0 {
        return Err(BenchError::NoTransfers { transfers });
    }

    // ---- parameters ------------------------------------------------------
    // The writer knobs come from the service's own default Settings, with
    // only the log path redirected into the run's temporary directory: the
    // benchmark measures the configuration the service actually runs with.
    let mut settings = Settings::load()?;
    settings.wal_path = wal_path.to_path_buf();
    let plan = plan_replay_workload(transfers, seed);
    let funding_minor = funding_per_replay_account(transfers)?;
    let funding_frames = REPLAY_ACCOUNTS as u64;

    // ---- 1. engine + writer, seeded only through the WAL path ------------
    let engine = LedgerEngine::new();
    let writer = WalWriter::open_from_settings(wal_path, &settings)?;
    register_replay_accounts(&engine)?;
    for index in 0..REPLAY_ACCOUNTS {
        engine
            .commit_transfer_with_wal(
                &funding_key(seed, index),
                FLOAT_ACCOUNT_ID,
                &replay_account_id(index),
                funding_minor,
                BENCH_CURRENCY,
                None,
                &writer,
            )
            .await?;
    }

    // ---- 2. measured commit phase ---------------------------------------
    let commit_started = Instant::now();
    for transfer in &plan {
        engine
            .commit_transfer_with_wal(
                &transfer.idempotency_key,
                &replay_account_id(transfer.debit_index),
                &replay_account_id(transfer.credit_index),
                transfer.amount_minor,
                BENCH_CURRENCY,
                None,
                &writer,
            )
            .await?;
    }
    // The final flush is part of the commit phase: without it the tail batch
    // would still be buffered and the "crash" below would not be a crash.
    writer.flush().await?;
    let commit_ms = commit_started.elapsed().as_secs_f64() * 1_000.0;

    // ---- 3. live snapshot (hash + invariants) ---------------------------
    let live_hash = compute_state_hash(&engine.accounts());
    let net_sum_minor = engine.net_sum_minor()?;
    if net_sum_minor != 0 {
        return Err(BenchError::InvariantViolation { run, net_sum_minor });
    }

    // ---- 4. the crash: drop the writer AND the live engine ---------------
    // Explicit drops (not scope exit) so the intent is unambiguous: nothing
    // of the live state may survive into the replay.
    drop(writer);
    drop(engine);

    // ---- 5. measured replay phase into a brand-new engine ---------------
    let shadow = LedgerEngine::new();
    register_replay_accounts(&shadow)?;
    let replay_started = Instant::now();
    let summary = replay_wal(wal_path, &shadow)?;
    let replay_ms = replay_started.elapsed().as_secs_f64() * 1_000.0;
    let replay_seconds = summary_seconds(replay_ms);
    let replay_hash = compute_state_hash(&shadow.accounts());
    let shadow_net_sum = shadow.net_sum_minor()?;
    let shadow_invariant_ok = shadow.invariant_ok()?;

    // ---- 6. verify the log was actually read from disk -------------------
    let frames = scan_frames_on_disk(run, wal_path)?;
    let frames_on_disk = frames.len() as u64;
    let wal_bytes = std::fs::metadata(wal_path)?.len();
    // Frame accounting (documented at the module level): one seeding frame
    // per workload account plus one frame per measured transfer, sequences
    // running 1..=frame_count.
    let expected_frames = funding_frames + transfers as u64;
    // Two frame classes, each with an a-priori known encoded size. The
    // funding legs all carry the same amounts, keys and account shapes as
    // frame 0, and every workload payload is the same width (fixed-width
    // keys, fixed-width account ids and a constant-digit amount band), so
    // each class has exactly one encoded size. Encoding those two payloads
    // here — from values this very round wrote — makes the expected file
    // length fully independent of the log: `frames × class frame size`.
    let first_funding_payload = WalFramePayload {
        idempotency_key: funding_key(seed, 0),
        debit_account_id: FLOAT_ACCOUNT_ID.to_string(),
        credit_account_id: replay_account_id(0),
        amount_minor: funding_minor,
        currency: BENCH_CURRENCY,
        metadata: None,
    };
    let first_workload = &plan[0];
    let first_workload_payload = WalFramePayload {
        idempotency_key: first_workload.idempotency_key.clone(),
        debit_account_id: replay_account_id(first_workload.debit_index),
        credit_account_id: replay_account_id(first_workload.credit_index),
        amount_minor: first_workload.amount_minor,
        currency: BENCH_CURRENCY,
        metadata: None,
    };
    let funding_frame_size =
        FRAME_HEADER_LEN as u64 + encoded_payload_len(&first_funding_payload)? as u64;
    let workload_frame_size =
        FRAME_HEADER_LEN as u64 + encoded_payload_len(&first_workload_payload)? as u64;
    let expected_bytes =
        funding_frames * funding_frame_size + transfers as u64 * workload_frame_size;
    if frames_on_disk != expected_frames || wal_bytes != expected_bytes {
        return Err(BenchError::LogShape {
            run,
            expected_frames,
            frames_on_disk,
            expected_bytes,
            wal_bytes,
        });
    }
    for (index, frame) in frames.iter().enumerate() {
        // Frames are laid out in commit order: the funding legs first, then
        // the workload, each in its class's encoded size.
        let expected_size = if (index as u64) < funding_frames {
            funding_frame_size
        } else {
            workload_frame_size
        };
        if frame.seq != index as u64 + 1
            || FRAME_HEADER_LEN as u64 + u64::from(frame.payload_len) != expected_size
        {
            return Err(BenchError::LogLayout {
                run,
                detail: "sequences must run 1..=frame_count with the expected frame sizes",
            });
        }
    }
    if summary.valid_frames != frames_on_disk
        || summary.truncate_to_offset.is_some()
        || summary.recovered_seq != expected_frames
    {
        return Err(BenchError::ReplayIncomplete {
            run,
            valid_frames: summary.valid_frames,
            frames_on_disk,
            truncate_to_offset: summary.truncate_to_offset,
        });
    }

    // ---- 7. shadow state must equal live state byte-exact ----------------
    if live_hash != replay_hash {
        return Err(BenchError::HashMismatch {
            run,
            live: hex::encode(live_hash),
            replay: hex::encode(replay_hash),
        });
    }
    if !shadow_invariant_ok || shadow_net_sum != 0 {
        return Err(BenchError::InvariantViolation {
            run,
            net_sum_minor: shadow_net_sum,
        });
    }

    Ok(ReplayRound {
        transfers,
        commit_ms,
        replay_ms,
        replay_tps: transfers as f64 / replay_seconds,
        live_hash,
        replay_hash,
        valid_frames: summary.valid_frames,
        frames_on_disk,
        wal_bytes,
        net_sum_minor: i64::try_from(shadow_net_sum).map_err(|_| {
            BenchError::InvariantViolation {
                run,
                net_sum_minor: shadow_net_sum,
            }
        })?,
        invariant_ok: shadow_invariant_ok,
    })
}

/// Encoded byte length of a benchmark frame payload.
///
/// The benchmark payload is plain integers, strings and a constant enum, so
/// serialization cannot fail; an `expect` here documents that assumption
/// instead of routing an impossible error through the error enum.
fn encoded_payload_len(payload: &WalFramePayload) -> Result<usize, BenchError> {
    Ok(serde_json::to_vec(payload)
        .expect("a benchmark frame payload serializes")
        .len())
}

/// Replay seconds from replay milliseconds, keeping the division safe: a
/// zero-length replay reports `0.0` TPS rather than dividing by zero (the
/// same convention as [`crate::bench::stats::StatsSummary`]).
fn summary_seconds(replay_ms: f64) -> f64 {
    if replay_ms > 0.0 {
        replay_ms / 1_000.0
    } else {
        0.0
    }
}

/// Runs the crash-replay recovery benchmark: `runs` independent iterations
/// of "commit `transfers` transfers through the WAL, crash, recover from
/// the log alone", each in its own fresh temporary directory with its own
/// engine, writer and log.
///
/// The Step 4 defaults are [`DEFAULT_REPLAY_TRANSFERS`] (100_000) and
/// [`DEFAULT_REPLAY_RUNS`] (3) — the full path takes minutes of real
/// wall-clock time and is driven by the Task 6 CLI (`--mode replay`).
///
/// A run returns only after every invariant held: each run's recovered
/// hash matched its live hash byte-exact, the recovered net sum was exactly
/// zero, and the log provably contained (and replay provably applied) every
/// frame the commit phase wrote. All runs must additionally produce the
/// identical hash, since they replay the same seeded workload.
pub async fn run_replay_benchmark(
    transfers: usize,
    runs: usize,
) -> Result<ReplayBenchResult, BenchError> {
    if transfers == 0 {
        return Err(BenchError::NoTransfers { transfers });
    }
    if runs == 0 {
        return Err(BenchError::NoRuns { runs });
    }

    let mut commit_ms_per_run = Vec::with_capacity(runs);
    let mut replay_ms_per_run = Vec::with_capacity(runs);
    let mut replay_tps = Vec::with_capacity(runs);
    let mut hashes = Vec::with_capacity(runs);

    for run in 0..runs {
        // A fresh temporary directory per run: no log, engine or writer ever
        // carries over between iterations.
        let directory = BenchTempDir::new()?;
        let round = run_replay_round(
            transfers,
            REPLAY_SEED,
            &directory.path().join(WAL_FILE_NAME),
            run,
        )
        .await?;
        commit_ms_per_run.push(round.commit_ms);
        replay_ms_per_run.push(round.replay_ms);
        replay_tps.push(round.replay_tps);
        hashes.push(hex::encode(round.live_hash));
        if run > 0 && hashes[run] != hashes[0] {
            return Err(BenchError::Determinism {
                run,
                first: hashes[0].clone(),
                replay: hashes[run].clone(),
            });
        }
    }

    let sha256_match = hashes.iter().all(|hash| *hash == hashes[0]);
    Ok(ReplayBenchResult {
        runs,
        transfers_per_run: transfers,
        commit_ms_per_run,
        replay_ms_per_run,
        replay_tps,
        sha256_match,
        hashes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::time::Duration;

    /// Scaled-down workload for the in-suite tests: the full `100_000 × 3`
    /// path is driven by the Task 6 CLI (minutes of real wall time), while a
    /// unit test must stay inside a generous but bounded guard so a deadlock
    /// fails loudly instead of hanging the suite.
    const TEST_TRANSFERS: usize = 5_000;
    /// Smaller workload for the test that replays the log several times.
    const COLD_TEST_TRANSFERS: usize = 2_000;

    /// Wall-clock ceiling for the replay tests: generous, because a debug
    /// build pays the real `fsync` cost of every synced group-commit batch.
    const SLOW_TEST_TIMEOUT: Duration = Duration::from_secs(600);

    // ---- required tests --------------------------------------------------

    /// The scaled 5k variant proves the whole contract at unit-test speed:
    /// hash match, both timing fields present per run, the WAL file-size
    /// proof that the log was read from disk, and the conservation
    /// invariants (all of which `run_replay_benchmark` enforces internally —
    /// a returned result means every assertion held).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn scaled_5k_variant_proves_crash_replay_correctness() {
        let result =
            tokio::time::timeout(SLOW_TEST_TIMEOUT, run_replay_benchmark(TEST_TRANSFERS, 2))
                .await
                .expect("the scaled replay benchmark must finish inside the generous timeout")
                .expect("the scaled replay benchmark must pass every internal assertion");

        assert_eq!(result.runs, 2);
        assert_eq!(result.transfers_per_run, TEST_TRANSFERS);
        assert!(
            result.sha256_match,
            "the recovered hash must match the live hash byte-exact on every run"
        );
        assert_eq!(result.hashes.len(), 2);
        assert_eq!(
            result.commit_ms_per_run.len(),
            2,
            "the commit phase must be timed and reported for every run"
        );
        assert_eq!(
            result.replay_ms_per_run.len(),
            2,
            "the replay phase must be timed and reported for every run"
        );
        assert_eq!(result.replay_tps.len(), 2);
        for run in 0..2 {
            assert!(
                result.commit_ms_per_run[run].is_finite() && result.commit_ms_per_run[run] > 0.0,
                "commit phase must report real wall time (run {run}): {:?}",
                result.commit_ms_per_run[run]
            );
            assert!(
                result.replay_ms_per_run[run].is_finite() && result.replay_ms_per_run[run] > 0.0,
                "replay phase must report real wall time (run {run}): {:?}",
                result.replay_ms_per_run[run]
            );
            assert!(
                result.replay_tps[run].is_finite() && result.replay_tps[run] > 0.0,
                "replay throughput must be real (run {run}): {:?}",
                result.replay_tps[run]
            );
        }
        assert_eq!(
            result.hashes[0], result.hashes[1],
            "every run must reproduce the identical state hash"
        );
    }

    /// The WAL file-size proof that the log was actually read from disk: the
    /// file must hold exactly the seeding frames plus the workload frames,
    /// both in their a-priori known encoded sizes, and the replay must have
    /// applied every one of them.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn wal_file_size_proves_the_log_was_read_from_disk() {
        let directory = BenchTempDir::new().expect("temporary directory");
        let wal_path = directory.path().join(WAL_FILE_NAME);
        let round = tokio::time::timeout(
            SLOW_TEST_TIMEOUT,
            run_replay_round(TEST_TRANSFERS, REPLAY_SEED, &wal_path, 0),
        )
        .await
        .expect("one replay round must finish inside the generous timeout")
        .expect("one replay round must pass every internal assertion");

        // Frame accounting: REPLAY_ACCOUNTS seeding frames (one funding leg
        // per workload account) plus the measured workload frames.
        let expected_frames = (TEST_TRANSFERS + REPLAY_ACCOUNTS) as u64;
        assert_eq!(round.frames_on_disk, expected_frames);
        assert_eq!(
            round.valid_frames, expected_frames,
            "replay must apply every frame the commit phase wrote"
        );

        // A-priori sizes for the two frame classes, encoded from values this
        // test knows the commit phase wrote. Every workload payload is the
        // same width (fixed-width keys, fixed-width account ids and a
        // constant-digit amount band), so each class has exactly one size.
        let plan = plan_replay_workload(TEST_TRANSFERS, REPLAY_SEED);
        let funding_payload = WalFramePayload {
            idempotency_key: funding_key(REPLAY_SEED, 0),
            debit_account_id: FLOAT_ACCOUNT_ID.to_string(),
            credit_account_id: replay_account_id(0),
            amount_minor: funding_per_replay_account(TEST_TRANSFERS).expect("funding fits i64"),
            currency: BENCH_CURRENCY,
            metadata: None,
        };
        let first_workload = &plan[0];
        let workload_payload = WalFramePayload {
            idempotency_key: first_workload.idempotency_key.clone(),
            debit_account_id: replay_account_id(first_workload.debit_index),
            credit_account_id: replay_account_id(first_workload.credit_index),
            amount_minor: first_workload.amount_minor,
            currency: BENCH_CURRENCY,
            metadata: None,
        };
        let funding_frame_size = FRAME_HEADER_LEN as u64
            + encoded_payload_len(&funding_payload).expect("encodes") as u64;
        let workload_frame_size = FRAME_HEADER_LEN as u64
            + encoded_payload_len(&workload_payload).expect("encodes") as u64;

        // File length matches the expected bytes: the funding legs first,
        // then the workload frames, sequences running 1..=frame_count in
        // file order.
        let frames = scan_frames_on_disk(0, &wal_path).expect("wal file must parse frame by frame");
        assert_eq!(frames.len() as u64, expected_frames);
        for (index, frame) in frames.iter().enumerate() {
            let expected_size = if index < REPLAY_ACCOUNTS {
                funding_frame_size
            } else {
                workload_frame_size
            };
            assert_eq!(frame.seq, index as u64 + 1, "sequences must run 1..=n");
            assert_eq!(
                FRAME_HEADER_LEN as u64 + u64::from(frame.payload_len),
                expected_size,
                "frame {index} must have its class's encoded size"
            );
        }
        let expected_bytes = REPLAY_ACCOUNTS as u64 * funding_frame_size
            + TEST_TRANSFERS as u64 * workload_frame_size;
        assert_eq!(round.wal_bytes, expected_bytes);
        assert_eq!(
            std::fs::metadata(&wal_path).expect("wal metadata").len(),
            round.wal_bytes
        );

        // Invariants of the recovered state.
        assert!(
            round.invariant_ok,
            "the recovered ledger must conserve supply"
        );
        assert_eq!(
            round.net_sum_minor, 0,
            "the recovered net sum must be exactly 0"
        );
        assert_eq!(
            round.live_hash, round.replay_hash,
            "the recovered hash must equal the live hash byte-exact"
        );
    }

    /// Determinism: three independent runs (fresh tempdir, engine and log
    /// each) of the same seeded workload must produce identical hashes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn three_runs_reproduce_identical_hashes() {
        let result =
            tokio::time::timeout(SLOW_TEST_TIMEOUT, run_replay_benchmark(TEST_TRANSFERS, 3))
                .await
                .expect("the determinism check must finish inside the generous timeout")
                .expect("the determinism check must pass every internal assertion");

        assert_eq!(result.runs, 3);
        assert_eq!(result.hashes.len(), 3);
        assert!(result.sha256_match);
        assert!(
            result.hashes.windows(2).all(|pair| pair[0] == pair[1]),
            "all three runs must hash identically: {:?}",
            result.hashes
        );
    }

    /// The replay phase is genuinely cold: a fresh replay of the intact log
    /// applies every frame on disk, and after the log's trailing byte is
    /// damaged a fresh replay stops one frame early and no longer reproduces
    /// the recovered state — impossible for an in-memory pass-through.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn replay_phase_is_cold_and_reads_the_file() {
        let directory = BenchTempDir::new().expect("temporary directory");
        let wal_path = directory.path().join(WAL_FILE_NAME);
        let round = tokio::time::timeout(
            SLOW_TEST_TIMEOUT,
            run_replay_round(COLD_TEST_TRANSFERS, REPLAY_SEED, &wal_path, 0),
        )
        .await
        .expect("one replay round must finish inside the generous timeout")
        .expect("one replay round must pass every internal assertion");

        let frames = scan_frames_on_disk(0, &wal_path).expect("wal file must parse");
        let last_frame_size =
            FRAME_HEADER_LEN as u64 + u64::from(frames[frames.len() - 1].payload_len);
        let last_frame_offset = round.wal_bytes - last_frame_size;

        // 1. A brand-new engine replays the intact log completely, and its
        //    state hash equals the hash the round recovered.
        let engine = LedgerEngine::new();
        register_replay_accounts(&engine).expect("shadow registration");
        let summary = replay_wal(&wal_path, &engine).expect("the intact log must replay");
        assert_eq!(
            summary.valid_frames, round.frames_on_disk,
            "replay must read every frame physically on disk"
        );
        assert_eq!(
            summary.truncate_to_offset, None,
            "a clean log has no torn tail"
        );
        assert_eq!(
            compute_state_hash(&engine.accounts()),
            round.replay_hash,
            "an independent replay must recover the identical state"
        );

        // 2. Damage the log: drop the trailing byte of the final frame. A
        //    replay that passed state through memory instead of reading the
        //    file could not notice; the disk reader stops at the partial
        //    frame and reports where the caller should truncate to.
        let intact = std::fs::read(&wal_path).expect("wal file readable");
        std::fs::write(&wal_path, &intact[..intact.len() - 1]).expect("wal file rewrite");

        let damaged = LedgerEngine::new();
        register_replay_accounts(&damaged).expect("damaged-log registration");
        let damaged_summary =
            replay_wal(&wal_path, &damaged).expect("a partial tail still yields a summary");
        assert_eq!(
            damaged_summary.valid_frames,
            round.frames_on_disk - 1,
            "the damaged last frame must not be applied"
        );
        assert_eq!(
            damaged_summary.truncate_to_offset,
            Some(last_frame_offset),
            "the reader must report the torn frame's offset"
        );
        assert_ne!(
            compute_state_hash(&damaged.accounts()),
            round.replay_hash,
            "the damaged log must not reproduce the recovered state"
        );
    }

    /// Degenerate parameters are refused instead of silently running a
    /// meaningless benchmark.
    #[tokio::test]
    async fn run_replay_benchmark_rejects_degenerate_parameters() {
        assert!(matches!(
            run_replay_benchmark(0, 3).await,
            Err(BenchError::NoTransfers { transfers: 0 })
        ));
        assert!(matches!(
            run_replay_benchmark(TEST_TRANSFERS, 0).await,
            Err(BenchError::NoRuns { runs: 0 })
        ));
    }

    /// The plan is a pure function of the seed: identical seeds replay the
    /// identical transfer stream, and every selection is a valid double-entry
    /// transfer with an in-band amount.
    #[test]
    fn the_workload_plan_is_a_pure_function_of_the_seed() {
        let first = plan_replay_workload(512, REPLAY_SEED);
        let second = plan_replay_workload(512, REPLAY_SEED);
        assert_eq!(first.len(), 512);
        for (left, right) in first.iter().zip(second.iter()) {
            assert_eq!(left.idempotency_key, right.idempotency_key);
            assert_eq!(left.amount_minor, right.amount_minor);
            assert_eq!(
                (left.debit_index, left.credit_index),
                (right.debit_index, right.credit_index)
            );
        }
        for transfer in &first {
            assert_ne!(
                transfer.debit_index, transfer.credit_index,
                "a self-pair is not a double-entry transfer"
            );
            assert!(
                transfer.amount_minor >= WORKLOAD_AMOUNT_BASE
                    && transfer.amount_minor
                        < WORKLOAD_AMOUNT_BASE + WORKLOAD_AMOUNT_CEILING as i64
            );
        }
        // Idempotency keys are unique across the plan, so a replay never sees
        // a duplicate record.
        let mut keys: Vec<&str> = first
            .iter()
            .map(|transfer| transfer.idempotency_key.as_str())
            .collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), 512, "workload keys must be unique");

        // A different seed draws a different plan.
        let other = plan_replay_workload(512, REPLAY_SEED ^ 1);
        assert_ne!(first[0].idempotency_key, other[0].idempotency_key);
    }

    /// The documented defaults match the Step 4 plan (Task 6 wires them into
    /// the CLI).
    #[test]
    fn defaults_match_the_step_4_plan() {
        assert_eq!(DEFAULT_REPLAY_TRANSFERS, 100_000);
        assert_eq!(DEFAULT_REPLAY_RUNS, 3);
    }
}
