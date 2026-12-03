//! ChronosLedger service binary: startup bootstrap and HTTP serving.
//!
//! The bootstrap sequence (every stage logged at `info`) is:
//!
//! 1. initialize tracing (`RUST_LOG` wins when set, otherwise `info`),
//! 2. load [`Settings`][ledger_rs::config::Settings] from direct environment
//!    variables only,
//! 3. create the DB/cache backends ([`ledger_rs::storage::create_backends`]),
//! 4. initialize storage (`DbBackend::init`),
//! 5. hydrate the engine from the durable account snapshots
//!    (`DbBackend::load_all_accounts`),
//! 6. recover the WAL (`replay_wal`, then open the writer at the recovered
//!    sequence), and
//! 7. build the [`ApiState`]/router and serve on `Settings::ledger_port`.
//!
//! # Wiring contract (see `api.rs` module docs)
//!
//! * `initial_wal_seq` passed to [`ApiState::new`] **must** be
//!   [`ReplaySummary::recovered_seq`] — the engine's next planned commit
//!   sequence has to continue the recovered log exactly, or every transfer
//!   fails the WAL sequence check and reports 400.
//! * Accounts are only ever **hydrated** from the durable seeds table or the
//!   WAL. Bootstrap never mints money directly into the engine outside the
//!   WAL path and never mutates the engine outside
//!   `LedgerEngine::commit_transfer_with_wal` (server-side state changes go
//!   through the API), otherwise a later replay-verify honestly reports a
//!   live/shadow mismatch.
//! * Replay runs BEFORE the writer is opened: `replay_wal` applies every
//!   valid frame into the engine and only *reports* a corrupt tail offset
//!   (it never rewrites the log), while [`WalWriter::open`] owns that tail
//!   truncation and resumes appending at `recovered_seq + 1`. Applying replay
//!   first keeps the engine state equal to the truncated log.
//! * `Settings::enable_bench` is resolved once here and passed into
//!   [`ApiState::new`]; no request-path code reads the environment.
//!
//! Credentials and connection URLs are never logged: startup logs carry the
//! resolved backend *labels* and the WAL file path only.

#![forbid(unsafe_code)]

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use ledger_rs::api::{router, ApiState};
use ledger_rs::config::Settings;
use ledger_rs::engine::LedgerEngine;
use ledger_rs::storage::{cache_label, create_backends, db_label, DbBackend};
use ledger_rs::wal::{replay_wal, ReplaySummary, WalWriter};

/// Startup/bootstrap failure, boxed so `main` can report any module error
/// (config, storage, WAL, engine) through a single return type.
type BootstrapError = Box<dyn std::error::Error>;

#[tokio::main]
async fn main() -> Result<(), BootstrapError> {
    init_tracing();

    // Stage 1: settings (connection strings are never logged).
    let settings = match Settings::load() {
        Ok(settings) => settings,
        Err(error) => {
            tracing::error!("bootstrap failed while loading settings: {}", error);
            return Err(error.into());
        }
    };

    let state = match bootstrap(&settings).await {
        Ok(state) => state,
        Err(error) => {
            tracing::error!("bootstrap failed: {}", error);
            return Err(error);
        }
    };

    // Local-only bind: the documented smoke flow and every plan example target
    // 127.0.0.1, and nothing in Settings widens the listen address. A future
    // LAN/cloud deployment can add a bind-address setting instead of silently
    // exposing the ledger port.
    let addr = SocketAddr::from(([127, 0, 0, 1], settings.ledger_port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(
        stage = 8,
        %addr,
        "ledger api listening (local-only bind; WAL flush on drop)"
    );

    axum::serve(listener, router(state)).await?;
    Ok(())
}

/// Installs the process-wide tracing subscriber. `RUST_LOG` wins when set;
/// an unset or invalid filter falls back to `info` so every startup stage is
/// observable by default.
fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
}

/// Builds the fully wired [`ApiState`] from `settings`: backends, storage
/// init, engine hydration, WAL recovery, and the group-commit writer.
///
/// The stage order is part of the durability contract — see the module docs
/// (hydration before replay; replay before opening the writer).
async fn bootstrap(settings: &Settings) -> Result<ApiState, BootstrapError> {
    tracing::info!(
        stage = 1,
        db_mode = %settings.db_mode,
        database_url_configured = settings.database_url.is_some(),
        redis_url_configured = settings.redis_url.is_some(),
        wal_path = %settings.wal_path.display(),
        ledger_port = settings.ledger_port,
        enable_bench = settings.enable_bench,
        "settings loaded (backend labels and counts are logged; connection strings are not)"
    );

    // Stage 2: backends. Cloud endpoints are attempted here and degrade to
    // the local fallbacks internally; only the resolved labels are logged.
    let (db, cache) = create_backends(settings).await?;
    let db_backend = db_label(db.label());
    let cache_backend = cache_label(cache.label());
    tracing::info!(
        stage = 2,
        db = db_backend,
        cache = cache_backend,
        "storage backends ready"
    );

    // Stage 3: create the tables (idempotent; `ApiState::new` repeats it).
    db.init().await?;
    tracing::info!(stage = 3, "storage initialized");

    // Stage 4: hydrate the engine from the durable creation-time account
    // snapshots. Hydration must precede the WAL replay: replay frames apply
    // balances on top of these seeds, exactly like the replay-verify shadow
    // engine. No money is ever minted here outside the WAL path.
    let engine = Arc::new(LedgerEngine::new());
    let hydrated = hydrate_engine(&engine, db.as_ref()).await?;
    tracing::info!(
        stage = 4,
        accounts = hydrated,
        "engine hydrated from durable account snapshots"
    );

    // Stage 5/6: recover the log, then open the writer at the recovered
    // sequence (its open path also truncates a corrupt/partial tail).
    let summary = recover_wal(&engine, &settings.wal_path)?;
    let wal = Arc::new(WalWriter::open_from_settings(&settings.wal_path, settings)?);
    tracing::info!(
        stage = 6,
        wal_seq = summary.recovered_seq,
        "wal writer open; group-commit batching owns the log"
    );

    let state = ApiState::new(
        engine,
        wal,
        settings.wal_path.clone(),
        db.into(),
        cache.into(),
        summary.recovered_seq,
        settings.enable_bench,
    )
    .await?;
    tracing::info!(
        stage = 7,
        "api state assembled (initial wal_seq = recovered_seq)"
    );
    Ok(state)
}

/// Loads every durable account snapshot and registers it in the engine,
/// returning the hydrated count. A registration failure is fatal: the seeds
/// table is keyed by account id, so it can only fail if the log or the table
/// is inconsistent, and serving a half-hydrated ledger would silently corrupt
/// replay verification.
async fn hydrate_engine(
    engine: &LedgerEngine,
    db: &dyn DbBackend,
) -> Result<usize, BootstrapError> {
    let accounts = db.load_all_accounts().await?;
    for account in &accounts {
        engine.create_account(account.clone())?;
    }
    Ok(accounts.len())
}

/// Replays the WAL at `wal_path` into `engine` and returns the summary.
///
/// A missing log is a fresh deployment (an empty summary, sequence 0) — the
/// writer creates the file on open. Any other replay failure is propagated:
/// a corrupt mid-log frame or a frame for an unknown account means the
/// durable state cannot be rebuilt honestly, and serving anyway would report
/// a live/shadow divergence on the next replay-verify.
///
/// The recovered state is the report of [`replay_wal`], so the engine's
/// sequence after recovery equals `recovered_seq`.
fn recover_wal(engine: &LedgerEngine, wal_path: &Path) -> Result<ReplaySummary, BootstrapError> {
    if !wal_path.exists() {
        tracing::info!(
            stage = 5,
            wal_path = %wal_path.display(),
            "no wal file yet; starting a fresh log"
        );
        return Ok(ReplaySummary {
            recovered_seq: 0,
            truncate_to_offset: None,
            valid_frames: 0,
        });
    }
    let summary = replay_wal(wal_path, engine)?;
    match summary.truncate_to_offset {
        Some(offset) => tracing::info!(
            stage = 5,
            valid_frames = summary.valid_frames,
            recovered_seq = summary.recovered_seq,
            truncate_to_offset = offset,
            "wal replay stopped at an invalid or partial trailing frame; the writer truncates it on open"
        ),
        None => tracing::info!(
            stage = 5,
            valid_frames = summary.valid_frames,
            recovered_seq = summary.recovered_seq,
            "wal replay reached a clean end; engine state recovered"
        ),
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use axum_test::TestServer;
    use serde_json::{json, Value};
    use tempfile::tempdir;

    use super::*;
    use ledger_rs::config::DbMode;
    use ledger_rs::domain::{Account, AccountKind, Currency};
    use ledger_rs::storage::{sqlite_path_from_wal, SqliteBackend};
    use ledger_rs::wal::compute_state_hash;

    // ---- fixtures -------------------------------------------------------

    /// Scratch settings with no cloud endpoints (the mandatory local
    /// fallbacks: SQLite + in-memory cache) and a WAL inside `dir`.
    fn scratch_settings(dir: &Path) -> Settings {
        Settings {
            db_mode: DbMode::Auto,
            database_url: None,
            redis_url: None,
            wal_path: dir.join("bootstrap.wal"),
            ledger_port: 8080,
            enable_bench: false,
            wal_batch_max: 8,
            wal_batch_window_us: 1_000_000,
        }
    }

    /// The seeded ledger: two funded users plus an offsetting issuance float,
    /// so the global conservation sum starts at exactly zero.
    fn seed_accounts() -> Vec<Account> {
        vec![
            account("alice", AccountKind::User, 10_000),
            account("bob", AccountKind::User, 0),
            account("issuance-float", AccountKind::Issuance, -10_000),
        ]
    }

    fn account(id: &str, kind: AccountKind, balance_minor: i64) -> Account {
        Account {
            account_id: id.to_string(),
            currency: Currency::Usd,
            kind,
            balance_minor,
            version: 0,
        }
    }

    fn transfer_body(key: &str, debit: &str, credit: &str, amount_minor: i64) -> Value {
        json!({
            "idempotency_key": key,
            "debit_account_id": debit,
            "credit_account_id": credit,
            "amount_minor": amount_minor,
            "currency": "USD",
        })
    }

    fn account_entry(listing: &Value, account_id: &str) -> Value {
        listing["accounts"]
            .as_array()
            .expect("accounts array")
            .iter()
            .find(|entry| entry["account_id"] == account_id)
            .unwrap_or_else(|| panic!("account {account_id} missing from listing"))
            .clone()
    }

    /// Seeds the durable stores exactly the way the API path would: creation
    /// time account snapshots in SQLite, plus WAL frames committed through
    /// `commit_transfer_with_wal`. Both backends are closed before returning
    /// so the bootstrap under test opens the same files cleanly.
    async fn seed_durable_stores(settings: &Settings, transfers: &[(&str, &str, i64)]) {
        let db = SqliteBackend::open(&sqlite_path_from_wal(&settings.wal_path))
            .await
            .expect("seed sqlite opens");
        db.init().await.expect("seed sqlite init");
        for account in seed_accounts() {
            db.upsert_account(&account)
                .await
                .expect("seed account upsert");
        }
        drop(db);

        let writer = WalWriter::open(&settings.wal_path, 8, 60_000_000).expect("seed wal opens");
        let engine = LedgerEngine::new();
        for account in seed_accounts() {
            engine.create_account(account).expect("seed engine account");
        }
        for (index, (debit, credit, amount)) in transfers.iter().enumerate() {
            let key = format!("seed-key-{:04}", index + 1);
            engine
                .commit_transfer_with_wal(
                    &key,
                    debit,
                    credit,
                    *amount,
                    Currency::Usd,
                    None,
                    &writer,
                )
                .await
                .expect("seed transfer commits");
        }
        // Drop flushes the tail batch: the seeded log is fully durable.
        drop(writer);
    }

    async fn server_for(dir: &Path) -> TestServer {
        let settings = scratch_settings(dir);
        let state = bootstrap(&settings)
            .await
            .expect("bootstrap must succeed on a fresh scratch directory");
        TestServer::new(router(state)).expect("test server must build")
    }

    // ---- bootstrap wiring tests ------------------------------------------

    #[tokio::test]
    async fn fresh_deployment_recovers_empty_log_and_serves() {
        let dir = tempdir().unwrap();
        let server = server_for(dir.path()).await;

        // No WAL yet: recovered_seq 0, no hydrated accounts.
        let health: Value = server.get("/health").await.json();
        assert_eq!(health["status"], "ok");
        assert_eq!(health["db_backend"], "sqlite_fallback");
        assert_eq!(health["cache_backend"], "in_memory");
        assert_eq!(health["wal_seq"], 0);
        let listing: Value = server.get("/v1/accounts").await.json();
        assert_eq!(listing["accounts"].as_array().unwrap().len(), 0);

        // Seeding happens through the API path only (never minted into the
        // engine outside the WAL).
        for (id, kind, balance) in [
            ("alice", "USER", 10_000),
            ("bob", "USER", 0),
            ("issuance-float", "ISSUANCE", -10_000),
        ] {
            let response = server
                .post("/v1/accounts")
                .json(&json!({
                    "account_id": id,
                    "kind": kind,
                    "currency": "USD",
                    "balance_minor": balance,
                }))
                .await;
            assert_eq!(
                response.status_code(),
                axum::http::StatusCode::OK,
                "create {id}"
            );
        }

        let receipt: Value = server
            .post("/v1/transfers")
            .json(&transfer_body("smoke-key-001", "alice", "bob", 500))
            .await
            .json();
        assert_eq!(receipt["sequence"], 1);
        assert_eq!(receipt["idempotent_replay"], false);

        let hash: Value = server.get("/v1/ledger/state-hash").await.json();
        assert_eq!(hash["wal_seq"], 1);
        assert_eq!(hash["state_hash_sha256"].as_str().unwrap().len(), 64);

        let verify: Value = server.post("/v1/ledger/replay-verify").await.json();
        assert_eq!(verify["match"], true);
        assert_eq!(verify["wal_seq"], 1);
    }

    #[tokio::test]
    async fn bootstrap_recovers_wal_sequence_and_hydrated_state() {
        let dir = tempdir().unwrap();
        let settings = scratch_settings(dir.path());
        seed_durable_stores(&settings, &[("alice", "bob", 500)]).await;

        let state = bootstrap(&settings)
            .await
            .expect("bootstrap must recover a durable log");
        assert_eq!(
            state.wal_seq(),
            1,
            "initial_wal_seq must come from ReplaySummary::recovered_seq, never 0"
        );

        let server = TestServer::new(router(state)).unwrap();

        // Hydration (seeds) + replay (one frame) reproduce the live ledger.
        let listing: Value = server.get("/v1/accounts").await.json();
        assert_eq!(listing["invariant_ok"], true);
        assert_eq!(listing["net_sum_minor"], 0);
        let alice = account_entry(&listing, "alice");
        assert_eq!(alice["balance_minor"], 9_500);
        assert_eq!(alice["version"], 1);
        let bob = account_entry(&listing, "bob");
        assert_eq!(bob["balance_minor"], 500);
        assert_eq!(bob["version"], 1);

        // The writer resumed at recovered_seq + 1, so the next commit takes 2.
        let receipt: Value = server
            .post("/v1/transfers")
            .json(&transfer_body("smoke-key-002", "alice", "bob", 250))
            .await
            .json();
        assert_eq!(receipt["sequence"], 2);
        assert_eq!(receipt["idempotent_replay"], false);

        // The fresh commit is persisted as an audit row. The seeded frame was
        // committed straight through the engine/WAL by this fixture (bypassing
        // the API), so it carries no `transfers` row: the audit projection is
        // written by the API commit path, while replay-verify — which does
        // prove full recovery — rebuilds from the accounts seeds + WAL.
        let transfers: Value = server.get("/v1/transfers").await.json();
        let list = transfers["transfers"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["sequence"], 2);
        assert_eq!(list[0]["idempotency_key"], "smoke-key-002");
        assert_eq!(list[0]["amount_minor"], 250);

        let verify: Value = server.post("/v1/ledger/replay-verify").await.json();
        assert_eq!(verify["match"], true);
        assert_eq!(verify["wal_seq"], 2);
        assert_eq!(verify["shadow_hash_sha256"], verify["live_hash_sha256"]);
    }

    #[tokio::test]
    async fn bootstrap_truncates_a_partial_trailing_frame_before_serving() {
        let dir = tempdir().unwrap();
        let settings = scratch_settings(dir.path());
        seed_durable_stores(&settings, &[("alice", "bob", 500), ("bob", "alice", 100)]).await;

        // A crash mid-append leaves a torn tail behind: 28 bytes that no
        // valid frame can start with (an all-0x5a header claims a payload
        // far past the 64 MiB frame cap).
        let wal_path = &settings.wal_path;
        let mut bytes = std::fs::read(wal_path).unwrap();
        bytes.extend_from_slice(&[0x5a; 28]);
        std::fs::write(wal_path, &bytes).unwrap();

        let state = bootstrap(&settings)
            .await
            .expect("bootstrap must discard the torn tail");
        assert_eq!(state.wal_seq(), 2, "only the two valid frames recover");
        let server = TestServer::new(router(state)).unwrap();

        // The writer truncated the torn tail and resumed at sequence 3.
        let receipt: Value = server
            .post("/v1/transfers")
            .json(&transfer_body("smoke-key-003", "alice", "bob", 250))
            .await
            .json();
        assert_eq!(receipt["sequence"], 3);

        // replay-verify flushes the writer and rebuilds from seeds + log.
        let verify: Value = server.post("/v1/ledger/replay-verify").await.json();
        assert_eq!(verify["match"], true);
        assert_eq!(verify["wal_seq"], 3);

        // The torn tail is gone: an independent replay of the on-disk log is
        // clean and reproduces the live hash.
        let shadow = LedgerEngine::new();
        for account in seed_accounts() {
            shadow.create_account(account).expect("shadow seed");
        }
        let summary = replay_wal(wal_path, &shadow).unwrap();
        assert_eq!(summary.valid_frames, 3);
        assert_eq!(summary.recovered_seq, 3);
        assert_eq!(
            summary.truncate_to_offset, None,
            "corrupt tail must be truncated"
        );
        assert_eq!(
            hex::encode(compute_state_hash(&shadow.accounts())),
            verify["live_hash_sha256"].as_str().unwrap()
        );
    }
}
