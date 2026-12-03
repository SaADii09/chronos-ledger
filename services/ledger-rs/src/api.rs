//! Axum HTTP API for the ledger service.
//!
//! # Routes and exact contracts
//!
//! | Route | Contract |
//! |---|---|
//! | `GET /health` | `{status, db_backend, cache_backend, wal_seq, state_hash}` |
//! | `POST /v1/accounts` | request `{account_id, currency, kind, balance_minor?}` → `{account_id, version}` |
//! | `GET /v1/accounts` | `{accounts: [...], invariant_ok, net_sum_minor}` |
//! | `POST /v1/transfers` | request `{idempotency_key, debit_account_id, credit_account_id, amount_minor, currency, metadata?}` → `{transfer_id, sequence, idempotent_replay}` |
//! | `GET /v1/transfers?limit=50` | `{transfers: [...]}` (newest sequence first, limit 1..=1000, default 50) |
//! | `GET /v1/ledger/state-hash` | `{state_hash_sha256, wal_seq}` |
//! | `POST /v1/ledger/replay-verify` | `{shadow_hash_sha256, live_hash_sha256, match, wal_seq}` |
//! | `POST /v1/bench/run` | benchmark report; mounted only when `CHRONOS_ENABLE_BENCH=true` |
//!
//! `transfer_id` is the engine's existing deterministic hex string — never a
//! random UUID.
//!
//! # Error mapping (HTTP status contract)
//!
//! - `InvalidAmount`, `SelfTransfer`, `CurrencyMismatch`, `UnknownAccount` → 400
//! - `InsufficientFunds`, `IdempotencyConflict` → 409
//! - Malformed request JSON / query → 400 (the engine maps WAL append
//!   failures to `InvalidAmount`, so see the CRITICAL note in
//!   [`ApiError::from`])
//! - Storage / WAL infrastructure failures → 500
//!
//! # Critical hand-off: 400 can mean "persist failed"
//!
//! `LedgerError` has no I/O variant, so a failed WAL append surfaces as
//! `InvalidAmount` and is reported as **400** on `POST /v1/transfers`. Such
//! a 400 means the request was valid but the persist step failed — the
//! engine is provably untouched (append happens before commit), so **the
//! retry is always safe** and is answered by the idempotency path. This
//! contract is pinned by
//! `tests::wal_append_failure_maps_to_bad_request_and_state_unchanged`.
//!
//! # CORS (local dev)
//!
//! [`CorsLayer::permissive()`]: any origin, any method, any header, and
//! credentials **not** allowed (`allow_credentials` is never enabled).
//!
//! # Bench gating
//!
//! `POST /v1/bench/run` runs only when the state was built with the
//! `CHRONOS_ENABLE_BENCH` flag (`Settings::enable_bench`); otherwise it
//! reports **404** — not 403 — so a disabled administrative endpoint is
//! indistinguishable from a nonexistent one. The benchmark runs against an
//! isolated throwaway engine + WAL in a scratch directory, so a bench run
//! can never mutate real ledger state.
//!
//! # State wiring
//!
//! [`ApiState::new`] consumes the collaborators produced by the other
//! modules; `main.rs` wires them as:
//!
//! ```text
//! Settings::load()
//!   └─ engine + WalWriter::open_from_settings + replay_wal
//!        (initial_wal_seq = ReplaySummary::recovered_seq)
//!   └─ storage::create_backends -> (db, cache)
//!   └─ ApiState::new(engine, wal, settings.wal_path, db, cache,
//!                    initial_wal_seq, settings.enable_bench)
//!   └─ router(state)
//! ```

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use axum::extract::rejection::JsonRejection;
use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tower_http::cors::CorsLayer;

use crate::domain::{
    Account, AccountKind, Currency, LedgerError, TransferReceipt, TransferRequest,
};
use crate::engine::LedgerEngine;
use crate::storage::{
    cache_label, db_label, CacheBackend, DbBackend, StorageError, TransferMetadata, TransferRecord,
};
use crate::wal::{compute_state_hash, replay_wal, WalError, WalWriter};

/// `GET /v1/transfers` default page size (the documented `?limit=50`).
const TRANSFERS_DEFAULT_LIMIT: u64 = 50;
/// `GET /v1/transfers` maximum page size.
const TRANSFERS_MAX_LIMIT: u64 = 1000;
/// TTL (seconds) for the sequence-keyed transfers cache read-through.
const TRANSFERS_CACHE_TTL_SECONDS: u64 = 300;
/// Bench defaults and bounds.
const BENCH_DEFAULT_TRANSFERS: u64 = 100;
const BENCH_MAX_TRANSFERS: u64 = 10_000;
const BENCH_TRANSFER_AMOUNT_MINOR: i64 = 100;

// ---------------------------------------------------------------------
// Shared state
// ---------------------------------------------------------------------

/// Shared application state for the HTTP API. Cheap to clone: every heavy
/// member is an [`Arc`], so handlers and tests can hold [`ApiState`] by
/// value behind `axum::extract::State`.
#[derive(Clone)]
pub struct ApiState {
    inner: Arc<ApiStateInner>,
}

struct ApiStateInner {
    engine: Arc<LedgerEngine>,
    wal: Arc<WalWriter>,
    /// Path of the WAL file, read by the replay-verify shadow replay.
    wal_path: PathBuf,
    db: Arc<dyn DbBackend>,
    cache: Arc<dyn CacheBackend>,
    /// `CHRONOS_ENABLE_BENCH` (`Settings::enable_bench`), resolved once at
    /// startup — never from the request path.
    bench_enabled: bool,
    /// Highest committed WAL sequence known to this process. Seeded from the
    /// startup replay (`ReplaySummary::recovered_seq`) and advanced by every
    /// committed transfer receipt.
    wal_seq: AtomicU64,
}

impl ApiState {
    /// Builds the shared API state, initializing the database tables.
    ///
    /// * `initial_wal_seq` — the highest sequence recovered from the WAL at
    ///   startup (`crate::wal::ReplaySummary::recovered_seq`); `0` for a
    ///   fresh deployment. The caller must have replayed the WAL into
    ///   `engine` and opened `wal` from the same log, so the engine's next
    ///   planned commit sequence continues the log exactly. (If it does not,
    ///   every transfer fails the WAL sequence check and reports 400 — see
    ///   the "persist failed" note in the module docs.)
    /// * `bench_enabled` — pass `Settings::enable_bench` here.
    pub async fn new(
        engine: Arc<LedgerEngine>,
        wal: Arc<WalWriter>,
        wal_path: PathBuf,
        db: Arc<dyn DbBackend>,
        cache: Arc<dyn CacheBackend>,
        initial_wal_seq: u64,
        bench_enabled: bool,
    ) -> Result<Self, StorageError> {
        db.init().await?;
        Ok(Self {
            inner: Arc::new(ApiStateInner {
                engine,
                wal,
                wal_path,
                db,
                cache,
                bench_enabled,
                wal_seq: AtomicU64::new(initial_wal_seq),
            }),
        })
    }

    /// Highest committed WAL/engine sequence known to this process.
    pub fn wal_seq(&self) -> u64 {
        self.inner.wal_seq.load(Ordering::Acquire)
    }

    /// Advances the tracked sequence to `sequence` if it is higher.
    fn note_wal_seq(&self, sequence: u64) {
        self.inner.wal_seq.fetch_max(sequence, Ordering::AcqRel);
    }
}

// ---------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------

/// API error: an HTTP status plus a JSON-rendered message
/// (`{"error": "<message>"}`).
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: message.into(),
        }
    }

    fn internal(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: message.into(),
        }
    }
}

impl From<LedgerError> for ApiError {
    fn from(error: LedgerError) -> Self {
        // CRITICAL hand-off: `LedgerError` has no I/O variant, so a WAL
        // append failure surfaces as `InvalidAmount` and maps to 400. A 400
        // on POST /v1/transfers can therefore mean "persist failed, retry is
        // safe": the engine commits only after a successful append, so a
        // failed append never mutated any state.
        let status = match &error {
            LedgerError::InvalidAmount
            | LedgerError::SelfTransfer
            | LedgerError::CurrencyMismatch
            | LedgerError::UnknownAccount(_) => StatusCode::BAD_REQUEST,
            LedgerError::InsufficientFunds | LedgerError::IdempotencyConflict => {
                StatusCode::CONFLICT
            }
        };
        Self {
            status,
            message: error.to_string(),
        }
    }
}

impl From<StorageError> for ApiError {
    fn from(error: StorageError) -> Self {
        Self::internal(error.to_string())
    }
}

impl From<WalError> for ApiError {
    fn from(error: WalError) -> Self {
        Self::internal(error.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

// ---------------------------------------------------------------------
// Request / response payloads
// ---------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct CreateAccountRequest {
    account_id: String,
    currency: String,
    kind: String,
    /// Initial balance in minor units; defaults to 0. Callers must keep the
    /// global conservation sum at zero themselves (e.g. by seeding an
    /// offsetting `ISSUANCE` account), or every listing reports
    /// `invariant_ok: false`.
    #[serde(default)]
    balance_minor: i64,
}

#[derive(Debug, Serialize)]
struct CreateAccountResponse {
    account_id: String,
    version: u64,
}

#[derive(Debug, Serialize)]
struct AccountDto {
    account_id: String,
    currency: &'static str,
    kind: &'static str,
    balance_minor: i64,
    version: u64,
}

impl From<&Account> for AccountDto {
    fn from(account: &Account) -> Self {
        Self {
            account_id: account.account_id.clone(),
            currency: account.currency.as_str(),
            kind: kind_code(account.kind),
            balance_minor: account.balance_minor,
            version: account.version,
        }
    }
}

#[derive(Debug, Serialize)]
struct ListAccountsResponse {
    accounts: Vec<AccountDto>,
    invariant_ok: bool,
    net_sum_minor: i128,
}

/// Transfer request body. `metadata` is optional free-form JSON: it is
/// persisted verbatim in the WAL frame, and its string `correlation_id`
/// member (when present) is persisted in the database audit row. It is
/// deliberately excluded from the engine's payload hash, so idempotency
/// stays based on the canonical financial payload only.
#[derive(Debug, Deserialize)]
struct CreateTransferRequest {
    idempotency_key: String,
    debit_account_id: String,
    credit_account_id: String,
    amount_minor: i64,
    currency: String,
    #[serde(default)]
    metadata: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct ListTransfersQuery {
    limit: Option<u64>,
}

impl ListTransfersQuery {
    fn validated_limit(&self) -> Result<usize, ApiError> {
        let limit = match self.limit {
            None => TRANSFERS_DEFAULT_LIMIT,
            Some(0) => {
                return Err(ApiError::bad_request(format!(
                    "limit must be between 1 and {TRANSFERS_MAX_LIMIT}"
                )))
            }
            Some(limit) if limit > TRANSFERS_MAX_LIMIT => {
                return Err(ApiError::bad_request(format!(
                    "limit must be between 1 and {TRANSFERS_MAX_LIMIT}"
                )))
            }
            Some(limit) => limit,
        };
        // Bounded by TRANSFERS_MAX_LIMIT above, so this always fits.
        Ok(usize::try_from(limit).expect("limit bounded by TRANSFERS_MAX_LIMIT"))
    }
}

#[derive(Debug, Serialize)]
struct StoredTransferDto {
    transfer_id: String,
    sequence: u64,
    idempotent_replay: bool,
    debit_account_id: String,
    credit_account_id: String,
    amount_minor: i64,
    currency: String,
    idempotency_key: String,
    correlation_id: Option<String>,
}

impl From<&crate::storage::StoredTransfer> for StoredTransferDto {
    fn from(row: &crate::storage::StoredTransfer) -> Self {
        Self {
            transfer_id: row.transfer_id.clone(),
            sequence: row.sequence,
            idempotent_replay: row.idempotent_replay,
            debit_account_id: row.debit_account_id.clone(),
            credit_account_id: row.credit_account_id.clone(),
            amount_minor: row.amount_minor,
            currency: row.currency.clone(),
            idempotency_key: row.idempotency_key.clone(),
            correlation_id: row.correlation_id.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
struct TransfersResponse {
    transfers: Vec<StoredTransferDto>,
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
    db_backend: &'static str,
    cache_backend: &'static str,
    wal_seq: u64,
    state_hash: String,
}

#[derive(Debug, Serialize)]
struct StateHashResponse {
    state_hash_sha256: String,
    wal_seq: u64,
}

#[derive(Debug, Serialize)]
struct ReplayVerifyResponse {
    shadow_hash_sha256: String,
    live_hash_sha256: String,
    #[serde(rename = "match")]
    matched: bool,
    wal_seq: u64,
}

#[derive(Debug, Default, Deserialize)]
struct BenchRequest {
    transfers: Option<u64>,
}

#[derive(Debug, Serialize)]
struct BenchResponse {
    transfers: u64,
    elapsed_ms: u64,
    avg_nanos_per_transfer: u64,
}

/// Canonical stored code for an [`AccountKind`] (matches the storage layer's
/// row encoding).
fn kind_code(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::User => "USER",
        AccountKind::Merchant => "MERCHANT",
        AccountKind::Treasury => "TREASURY",
        AccountKind::Issuance => "ISSUANCE",
    }
}

/// Parses a canonical uppercase account kind code from a request.
fn parse_account_kind(raw: &str) -> Result<AccountKind, ApiError> {
    match raw {
        "USER" => Ok(AccountKind::User),
        "MERCHANT" => Ok(AccountKind::Merchant),
        "TREASURY" => Ok(AccountKind::Treasury),
        "ISSUANCE" => Ok(AccountKind::Issuance),
        other => Err(ApiError::bad_request(format!(
            "unknown account kind {other:?} (expected USER, MERCHANT, TREASURY, or ISSUANCE)"
        ))),
    }
}

/// Extracts the optional string `correlation_id` member from transfer
/// metadata for the database audit row.
fn extract_correlation_id(metadata: &Option<Value>) -> Option<String> {
    metadata
        .as_ref()
        .and_then(|value| value.get("correlation_id"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

// ---------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------

async fn health(State(state): State<ApiState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        db_backend: db_label(state.inner.db.label()),
        cache_backend: cache_label(state.inner.cache.label()),
        wal_seq: state.wal_seq(),
        state_hash: hex::encode(compute_state_hash(&state.inner.engine.accounts())),
    })
}

async fn create_account(
    State(state): State<ApiState>,
    payload: Result<Json<CreateAccountRequest>, JsonRejection>,
) -> Result<Json<CreateAccountResponse>, ApiError> {
    let Json(request) =
        payload.map_err(|rejection| ApiError::bad_request(rejection.body_text()))?;
    if request.account_id.trim().is_empty() {
        return Err(ApiError::bad_request(
            "account_id must be a non-empty string",
        ));
    }
    // Unknown currency codes surface as LedgerError::CurrencyMismatch -> 400
    // (the shared error enum has no dedicated unknown-currency variant).
    let currency = Currency::parse(&request.currency)?;
    let kind = parse_account_kind(&request.kind)?;

    let account = Account {
        account_id: request.account_id,
        currency,
        kind,
        balance_minor: request.balance_minor,
        version: 0,
    };

    // The engine is the authority: register first, then persist. The durable
    // accounts table only ever stores this INITIAL (creation-time) snapshot,
    // which is what lets replay-verify rebuild live state as seeds + WAL
    // frames. If the persist fails, the engine keeps the account and a
    // replay-verify run reports the divergence.
    state.inner.engine.create_account(account.clone())?;
    state.inner.db.upsert_account(&account).await?;

    Ok(Json(CreateAccountResponse {
        account_id: account.account_id,
        version: account.version,
    }))
}

async fn list_accounts(
    State(state): State<ApiState>,
) -> Result<Json<ListAccountsResponse>, ApiError> {
    let accounts = state.inner.engine.accounts();
    // One lock pass computes both fields, so `invariant_ok` can never
    // disagree with `net_sum_minor`.
    let net_sum_minor = state.inner.engine.net_sum_minor()?;
    Ok(Json(ListAccountsResponse {
        accounts: accounts.iter().map(AccountDto::from).collect(),
        invariant_ok: net_sum_minor == 0,
        net_sum_minor,
    }))
}

async fn create_transfer(
    State(state): State<ApiState>,
    payload: Result<Json<CreateTransferRequest>, JsonRejection>,
) -> Result<Json<TransferReceipt>, ApiError> {
    let Json(request) =
        payload.map_err(|rejection| ApiError::bad_request(rejection.body_text()))?;
    let currency = Currency::parse(&request.currency)?;
    let correlation_id = extract_correlation_id(&request.metadata);

    // Durable commit: WAL append happens before the engine commit, and the
    // engine serializes the whole sequence. A failed append leaves the
    // engine untouched (mapped to 400 — see the module docs' "persist
    // failed" note); a replay returns the original receipt without writing
    // a new frame.
    let receipt = state
        .inner
        .engine
        .commit_transfer_with_wal(
            &request.idempotency_key,
            &request.debit_account_id,
            &request.credit_account_id,
            request.amount_minor,
            currency,
            request.metadata,
            &state.inner.wal,
        )
        .await?;

    // Track the live commit sequence for /health, state-hash and the
    // transfers cache key (fetch_max keeps this monotonic under concurrency).
    state.note_wal_seq(receipt.sequence);

    // Audit row for fresh commits only: a replayed receipt must not rewrite
    // the original row (which would flip its `idempotent_replay` flag and
    // diverge from the sequence-keyed cache). Correlation ids ride in the
    // optional metadata object.
    if !receipt.idempotent_replay {
        let transfer_request = TransferRequest {
            debit_account_id: request.debit_account_id,
            credit_account_id: request.credit_account_id,
            amount_minor: request.amount_minor,
            currency,
        };
        let record = TransferRecord::from_parts(
            &transfer_request,
            &receipt,
            TransferMetadata {
                idempotency_key: &request.idempotency_key,
                correlation_id: correlation_id.as_deref(),
            },
        );
        state.inner.db.record_transfer(&record).await?;
    }

    Ok(Json(receipt))
}

async fn list_transfers(
    State(state): State<ApiState>,
    Query(query): Query<ListTransfersQuery>,
) -> Result<Response, ApiError> {
    let limit = query.validated_limit()?;

    // Read-through cache keyed by the live commit sequence: a cached key can
    // never answer for an older or newer state, because any new commit
    // advances the sequence and produces a new key. Correctness comes from
    // the key; the TTL only bounds memory. Cache failures degrade to the
    // database and never fail the request.
    let cache_key = format!("transfers:recent:{limit}:{}", state.wal_seq());
    match state.inner.cache.get(&cache_key).await {
        Ok(Some(cached)) => return Ok(json_response(&cached)),
        Ok(None) => {}
        Err(error) => {
            tracing::warn!("cache: transfers read failed ({error}); serving from database")
        }
    }

    let rows = state.inner.db.recent_transfers(limit).await?;
    let response = TransfersResponse {
        transfers: rows.iter().map(StoredTransferDto::from).collect(),
    };
    let body = serde_json::to_string(&response)
        .map_err(|error| ApiError::internal(format!("transfers serialization failed: {error}")))?;
    if let Err(error) = state
        .inner
        .cache
        .set(&cache_key, &body, Some(TRANSFERS_CACHE_TTL_SECONDS))
        .await
    {
        tracing::warn!("cache: transfers write failed ({error}); serving uncached next time");
    }
    Ok(json_response(&body))
}

async fn state_hash(State(state): State<ApiState>) -> Json<StateHashResponse> {
    Json(StateHashResponse {
        state_hash_sha256: hex::encode(compute_state_hash(&state.inner.engine.accounts())),
        wal_seq: state.wal_seq(),
    })
}

async fn replay_verify(
    State(state): State<ApiState>,
) -> Result<Json<ReplayVerifyResponse>, ApiError> {
    let live_hash = compute_state_hash(&state.inner.engine.accounts());

    // Flush the writer first: frames still sitting in the in-memory
    // group-commit batch are not yet in the file the shadow replay reads.
    state.inner.wal.flush().await?;

    // Capture the sequence only AFTER the flush: a commit that completes
    // between an earlier read and the flush lands in the file (and thus in
    // the shadow replay) but would be missing from a stale `wal_seq`, making
    // a matching replay report an off-by-one sequence.
    let wal_seq = state.wal_seq();

    // Shadow engine: fresh state seeded from the durable INITIAL account
    // snapshots (the accounts table only stores creation-time state), then
    // every valid WAL frame applied on top via `apply_for_replay`. A match
    // proves the log alone (plus seeds) reconstructs the live ledger.
    let shadow = LedgerEngine::new();
    for account in state.inner.db.load_all_accounts().await? {
        shadow.create_account(account)?;
    }
    let _summary = replay_wal(&state.inner.wal_path, &shadow)?;
    let shadow_hash = compute_state_hash(&shadow.accounts());

    Ok(Json(ReplayVerifyResponse {
        shadow_hash_sha256: hex::encode(shadow_hash),
        live_hash_sha256: hex::encode(live_hash),
        matched: shadow_hash == live_hash,
        wal_seq,
    }))
}

async fn run_bench(
    State(state): State<ApiState>,
    body: String,
) -> Result<Json<BenchResponse>, ApiError> {
    // Gated behind CHRONOS_ENABLE_BENCH (resolved once at startup). A
    // disabled bench reports 404 — not 403 — so the disabled administrative
    // endpoint is indistinguishable from a nonexistent one.
    if !state.inner.bench_enabled {
        return Err(ApiError::not_found("not found"));
    }

    // The body is optional (`{"transfers": N}`); an empty body uses the
    // default workload size.
    let requested = if body.trim().is_empty() {
        BenchRequest::default()
    } else {
        serde_json::from_str::<BenchRequest>(&body)
            .map_err(|error| ApiError::bad_request(format!("invalid bench request: {error}")))?
    };
    let transfers = match requested.transfers {
        None => BENCH_DEFAULT_TRANSFERS,
        Some(n) if (1..=BENCH_MAX_TRANSFERS).contains(&n) => n,
        Some(n) => {
            return Err(ApiError::bad_request(format!(
                "transfers must be between 1 and {BENCH_MAX_TRANSFERS}, got {n}"
            )))
        }
    };

    Ok(Json(run_benchmark(transfers).await?))
}

/// Runs the benchmark workload against an isolated throwaway engine and WAL
/// in a unique scratch directory, so a bench run can never mutate real
/// ledger state. Group-commit knobs mirror the documented `Settings`
/// defaults (256 frames / 100µs window).
async fn run_benchmark(transfers: u64) -> Result<BenchResponse, ApiError> {
    static RUN_COUNTER: AtomicU64 = AtomicU64::new(0);
    let run_id = RUN_COUNTER.fetch_add(1, Ordering::Relaxed);
    let unix_nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap_or(0);
    let dir_path = std::env::temp_dir().join(format!(
        "chronos-bench-{}-{}-{}",
        std::process::id(),
        unix_nanos,
        run_id
    ));

    // Removes the scratch directory when the scope ends. Declared BEFORE the
    // WAL writer so the writer (and its open file handle) drops first — open
    // handles block directory deletion on Windows.
    struct BenchDirGuard(PathBuf);
    impl Drop for BenchDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    std::fs::create_dir_all(&dir_path).map_err(|error| {
        ApiError::internal(format!("bench scratch directory creation failed: {error}"))
    })?;
    let _dir_guard = BenchDirGuard(dir_path.clone());

    let wal_path = dir_path.join("bench.wal");
    let writer = WalWriter::open(&wal_path, 256, 100)?;
    let engine = LedgerEngine::new();
    // Seed: a mint plus two user accounts, funded by one issuance transfer
    // (the mint may overdraw), keeping the bench ledger's global sum at zero.
    engine.create_account(bench_account("bench-mint", AccountKind::Issuance, 0))?;
    engine.create_account(bench_account("bench-alice", AccountKind::User, 0))?;
    engine.create_account(bench_account("bench-bob", AccountKind::User, 0))?;
    let mint_total = transfers
        .checked_mul(u64::try_from(BENCH_TRANSFER_AMOUNT_MINOR).expect("positive constant"))
        .and_then(|total| i64::try_from(total).ok())
        .ok_or_else(|| ApiError::bad_request("bench workload size overflows ledger amounts"))?;
    // The mint goes through the WAL path too: `execute_transfer` advances
    // the engine sequence without writing a frame, which would desync the
    // engine's next planned commit sequence from the bench log and make the
    // first benchmarked transfer fail its WAL sequence check.
    engine
        .commit_transfer_with_wal(
            "bench-mint-0001",
            "bench-mint",
            "bench-alice",
            mint_total,
            Currency::Usd,
            None,
            &writer,
        )
        .await?;

    // The bench legs alternate between the two seeded users so balances stay
    // valid for any workload size.
    const BENCH_LEGS: [&str; 2] = ["bench-alice", "bench-bob"];
    let started = Instant::now();
    for index in 0..transfers {
        let debit_index = (index as usize) % BENCH_LEGS.len();
        let mut credit_index = (debit_index + 1) % BENCH_LEGS.len();
        // GUARD (known pitfall): a loop that can pick debit == credit — a
        // one-element account list, or an index formula that aliases — turns
        // every iteration into a self-transfer error and breaks the
        // endpoint. Advance the credit index until the legs differ, and
        // refuse to run when fewer than two distinct legs exist.
        let mut attempts = 0;
        while credit_index == debit_index {
            credit_index = (credit_index + 1) % BENCH_LEGS.len();
            attempts += 1;
            if attempts >= BENCH_LEGS.len() {
                return Err(ApiError::internal(
                    "bench requires at least two distinct accounts",
                ));
            }
        }
        let idempotency_key = format!("bench-{run_id:016x}-{index:06}");
        engine
            .commit_transfer_with_wal(
                &idempotency_key,
                BENCH_LEGS[debit_index],
                BENCH_LEGS[credit_index],
                BENCH_TRANSFER_AMOUNT_MINOR,
                Currency::Usd,
                None,
                &writer,
            )
            .await?;
    }
    // Durability is part of the measurement: flush and sync the tail batch
    // before the clock stops.
    writer.flush().await?;
    let elapsed = started.elapsed();

    Ok(BenchResponse {
        transfers,
        elapsed_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
        avg_nanos_per_transfer: u64::try_from(elapsed.as_nanos() / u128::from(transfers))
            .unwrap_or(u64::MAX),
    })
}

fn bench_account(id: &str, kind: AccountKind, balance_minor: i64) -> Account {
    Account {
        account_id: id.to_string(),
        currency: Currency::Usd,
        kind,
        balance_minor,
        version: 0,
    }
}

/// A JSON response served from a pre-serialized body (used by the cached
/// transfers listing so cached and fresh reads emit identical bytes).
fn json_response(body: &str) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        body.to_owned(),
    )
        .into_response()
}

// ---------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------

/// Builds the application router with the local-dev CORS contract:
/// [`CorsLayer::permissive()`] allows any origin, any method, and any
/// header, and never enables credentials (`allow_credentials` stays off).
pub fn router(state: ApiState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/accounts", post(create_account).get(list_accounts))
        .route("/v1/transfers", post(create_transfer).get(list_transfers))
        .route("/v1/ledger/state-hash", get(state_hash))
        .route("/v1/ledger/replay-verify", post(replay_verify))
        .route("/v1/bench/run", post(run_bench))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use axum::http::HeaderValue;
    use axum_test::{TestResponse, TestServer};
    use serde_json::{json, Value};
    use tempfile::{tempdir, TempDir};

    use super::*;
    use crate::domain::{AccountKind, Currency, LedgerError};
    use crate::engine::LedgerEngine;
    use crate::storage::{InMemoryCache, SqliteBackend};
    use crate::wal::{WalFramePayload, WalWriter, FRAME_HEADER_LEN};

    // ---- fixtures -------------------------------------------------------

    async fn build_state(
        dir: &TempDir,
        bench_enabled: bool,
    ) -> (ApiState, Arc<LedgerEngine>, Arc<WalWriter>) {
        let engine = Arc::new(LedgerEngine::new());
        let wal_path = dir.path().join("api-test.wal");
        let wal = Arc::new(WalWriter::open(&wal_path, 256, 100).unwrap());
        let db = Arc::new(
            SqliteBackend::open(&dir.path().join("api-test.db"))
                .await
                .unwrap(),
        );
        let cache = Arc::new(InMemoryCache::default());
        let state = ApiState::new(
            engine.clone(),
            wal.clone(),
            wal_path,
            db,
            cache,
            0,
            bench_enabled,
        )
        .await
        .unwrap();
        (state, engine, wal)
    }

    async fn build_server(dir: &TempDir, bench_enabled: bool) -> (TestServer, Arc<LedgerEngine>) {
        let (state, engine, _wal) = build_state(dir, bench_enabled).await;
        let server = TestServer::new(router(state)).unwrap();
        (server, engine)
    }

    async fn create_account(
        server: &TestServer,
        account_id: &str,
        kind: &str,
        currency: &str,
        balance_minor: i64,
    ) -> TestResponse {
        server
            .post("/v1/accounts")
            .json(&json!({
                "account_id": account_id,
                "kind": kind,
                "currency": currency,
                "balance_minor": balance_minor,
            }))
            .await
    }

    /// alice (10,000) + bob (0) + an offsetting issuance float (-10,000), so
    /// the global conservation sum starts at exactly zero.
    async fn seed_standard_ledger(server: &TestServer) {
        for (id, kind, balance) in [
            ("acct-alice", "USER", 10_000),
            ("acct-bob", "USER", 0),
            ("acct-issuance-float", "ISSUANCE", -10_000),
        ] {
            let response = create_account(server, id, kind, "USD", balance).await;
            assert_eq!(response.status_code(), StatusCode::OK, "seed {id}");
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

    fn account_entry<'a>(response: &'a Value, account_id: &str) -> &'a Value {
        response["accounts"]
            .as_array()
            .expect("accounts array")
            .iter()
            .find(|account| account["account_id"] == json!(account_id))
            .unwrap_or_else(|| panic!("account {account_id} missing from listing"))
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

    fn warm_payload() -> WalFramePayload {
        WalFramePayload {
            idempotency_key: "warm-key-01".to_string(),
            debit_account_id: "acct-alice".to_string(),
            credit_account_id: "acct-bob".to_string(),
            amount_minor: 1,
            currency: Currency::Usd,
            metadata: None,
        }
    }

    /// Decodes the last frame payload from a WAL file (header length +
    /// little-endian `payload_len`, then the JSON payload).
    fn decode_last_wal_frame(path: &Path) -> WalFramePayload {
        let bytes = std::fs::read(path).unwrap();
        let mut offset = 0usize;
        let mut last = None;
        while offset + FRAME_HEADER_LEN <= bytes.len() {
            let payload_len =
                u32::from_le_bytes(bytes[offset + 12..offset + 16].try_into().unwrap()) as usize;
            let start = offset + FRAME_HEADER_LEN;
            last = Some(
                serde_json::from_slice::<WalFramePayload>(&bytes[start..start + payload_len])
                    .unwrap(),
            );
            offset = start + payload_len;
        }
        last.expect("at least one frame")
    }

    // ---- required API tests ---------------------------------------------

    #[tokio::test]
    async fn health_reports_sqlite_and_in_memory_fallbacks() {
        let dir = tempdir().unwrap();
        let (server, engine) = build_server(&dir, false).await;

        let response = server.get("/health").await;
        assert_eq!(response.status_code(), StatusCode::OK);
        let body: Value = response.json();

        assert_eq!(body["status"], "ok");
        assert_eq!(body["db_backend"], "sqlite_fallback");
        assert_eq!(body["cache_backend"], "in_memory");
        assert_eq!(body["wal_seq"], 0);

        let expected_hash = hex::encode(compute_state_hash(&engine.accounts()));
        assert_eq!(body["state_hash"], expected_hash.as_str());
        let reported = body["state_hash"].as_str().unwrap();
        assert_eq!(reported.len(), 64);
        assert!(reported.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[tokio::test]
    async fn create_account_rejects_duplicate() {
        let dir = tempdir().unwrap();
        let (server, _engine) = build_server(&dir, false).await;

        let first = create_account(&server, "acct-alice", "USER", "USD", 1_000).await;
        assert_eq!(first.status_code(), StatusCode::OK);
        let body: Value = first.json();
        assert_eq!(body["account_id"], "acct-alice");
        assert_eq!(body["version"], 0);

        let duplicate = create_account(&server, "acct-alice", "USER", "USD", 999).await;
        assert_eq!(duplicate.status_code(), StatusCode::CONFLICT);
        let body: Value = duplicate.json();
        assert!(body["error"].as_str().unwrap().contains("idempotency"));
    }

    #[tokio::test]
    async fn list_accounts_reports_invariant_ok_and_net_sum() {
        let dir = tempdir().unwrap();
        let (server, _engine) = build_server(&dir, false).await;
        seed_standard_ledger(&server).await;

        let response = server.get("/v1/accounts").await;
        assert_eq!(response.status_code(), StatusCode::OK);
        let body: Value = response.json();

        assert_eq!(body["invariant_ok"], true);
        assert_eq!(body["net_sum_minor"], 0);

        let alice = account_entry(&body, "acct-alice");
        assert_eq!(alice["account_id"], "acct-alice");
        assert_eq!(alice["currency"], "USD");
        assert_eq!(alice["kind"], "USER");
        assert_eq!(alice["balance_minor"], 10_000);
        assert_eq!(alice["version"], 0);

        let float = account_entry(&body, "acct-issuance-float");
        assert_eq!(float["kind"], "ISSUANCE");
        assert_eq!(float["balance_minor"], -10_000);
    }

    #[tokio::test]
    async fn transfer_applies_and_returns_receipt() {
        let dir = tempdir().unwrap();
        let (server, engine) = build_server(&dir, false).await;
        seed_standard_ledger(&server).await;

        let response = server
            .post("/v1/transfers")
            .json(&transfer_body(
                "xfer-key-001",
                "acct-alice",
                "acct-bob",
                2_500,
            ))
            .await;
        assert_eq!(response.status_code(), StatusCode::OK);
        let receipt: Value = response.json();

        let transfer_id = receipt["transfer_id"].as_str().unwrap();
        assert_eq!(transfer_id.len(), 64);
        assert!(transfer_id.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(receipt["sequence"], 1);
        assert_eq!(receipt["idempotent_replay"], false);

        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 7_500);
        assert_eq!(engine.account("acct-bob").unwrap().balance_minor, 2_500);
        assert!(engine.invariant_ok().unwrap());
    }

    #[tokio::test]
    async fn duplicate_transfer_returns_idempotent_replay() {
        let dir = tempdir().unwrap();
        let (server, engine) = build_server(&dir, false).await;
        seed_standard_ledger(&server).await;

        let body = transfer_body("xfer-key-001", "acct-alice", "acct-bob", 2_500);
        let first: Value = server.post("/v1/transfers").json(&body).await.json();
        assert_eq!(first["idempotent_replay"], false);

        let replay: Value = server.post("/v1/transfers").json(&body).await.json();
        assert_eq!(replay["idempotent_replay"], true);
        assert_eq!(replay["transfer_id"], first["transfer_id"]);
        assert_eq!(replay["sequence"], first["sequence"]);
        assert_eq!(replay["sequence"], 1);

        // Money moved exactly once.
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 7_500);
        assert!(engine.invariant_ok().unwrap());
    }

    #[tokio::test]
    async fn conflicting_transfer_returns_conflict() {
        let dir = tempdir().unwrap();
        let (server, engine) = build_server(&dir, false).await;
        seed_standard_ledger(&server).await;

        let committed: Value = server
            .post("/v1/transfers")
            .json(&transfer_body(
                "xfer-key-001",
                "acct-alice",
                "acct-bob",
                100,
            ))
            .await
            .json();
        assert_eq!(committed["idempotent_replay"], false);

        // Same idempotency key, different amount: 409 conflict, no money
        // moves.
        let response = server
            .post("/v1/transfers")
            .json(&transfer_body(
                "xfer-key-001",
                "acct-alice",
                "acct-bob",
                200,
            ))
            .await;
        assert_eq!(response.status_code(), StatusCode::CONFLICT);
        let body: Value = response.json();
        assert!(body["error"].as_str().unwrap().contains("idempotency"));

        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 9_900);
        assert_eq!(engine.account("acct-bob").unwrap().balance_minor, 100);
    }

    #[tokio::test]
    async fn state_hash_returns_hash_and_wal_seq() {
        let dir = tempdir().unwrap();
        let (server, engine) = build_server(&dir, false).await;
        seed_standard_ledger(&server).await;

        server
            .post("/v1/transfers")
            .json(&transfer_body(
                "xfer-key-001",
                "acct-alice",
                "acct-bob",
                500,
            ))
            .await;

        let response = server.get("/v1/ledger/state-hash").await;
        assert_eq!(response.status_code(), StatusCode::OK);
        let body: Value = response.json();

        let expected = hex::encode(compute_state_hash(&engine.accounts()));
        assert_eq!(body["state_hash_sha256"], expected.as_str());
        assert_eq!(body["wal_seq"], 1);
        assert_eq!(body["state_hash_sha256"].as_str().unwrap().len(), 64);
    }

    #[tokio::test]
    async fn replay_verify_reports_matching_hash() {
        let dir = tempdir().unwrap();
        let (server, engine) = build_server(&dir, false).await;
        seed_standard_ledger(&server).await;

        server
            .post("/v1/transfers")
            .json(&transfer_body(
                "xfer-key-001",
                "acct-alice",
                "acct-bob",
                500,
            ))
            .await;

        let response = server.post("/v1/ledger/replay-verify").await;
        assert_eq!(response.status_code(), StatusCode::OK);
        let body: Value = response.json();

        let expected = hex::encode(compute_state_hash(&engine.accounts()));
        assert_eq!(body["match"], true);
        assert_eq!(body["live_hash_sha256"], expected.as_str());
        assert_eq!(body["shadow_hash_sha256"], expected.as_str());
        assert_eq!(body["wal_seq"], 1);
    }

    #[tokio::test]
    async fn bench_route_is_disabled_without_env_flag() {
        let dir = tempdir().unwrap();
        let (server, _engine) = build_server(&dir, false).await;

        let response = server
            .post("/v1/bench/run")
            .json(&json!({ "transfers": 5 }))
            .await;
        assert_eq!(response.status_code(), StatusCode::NOT_FOUND);
        let body: Value = response.json();
        assert!(body["error"].as_str().unwrap().contains("not found"));
    }

    #[tokio::test]
    async fn bench_route_is_enabled_with_env_flag() {
        let dir = tempdir().unwrap();
        let (server, _engine) = build_server(&dir, true).await;

        let response = server
            .post("/v1/bench/run")
            .json(&json!({ "transfers": 10 }))
            .await;
        assert_eq!(response.status_code(), StatusCode::OK);
        let body: Value = response.json();

        assert_eq!(body["transfers"], 10);
        assert!(body["elapsed_ms"].as_u64().is_some());
        assert!(body["avg_nanos_per_transfer"].as_u64().unwrap() > 0);
    }

    // ---- mapping-contract and route-coverage tests -----------------------

    /// CRITICAL hand-off contract: `LedgerError` has no I/O variant, so a WAL
    /// append failure surfaces as `InvalidAmount` -> 400. A 400 on
    /// `/v1/transfers` can therefore mean "persist failed, retry is safe".
    #[tokio::test]
    async fn wal_append_failure_maps_to_bad_request_and_state_unchanged() {
        let dir = tempdir().unwrap();
        // Pre-advance the WAL writer so its expected next sequence (2) no
        // longer matches the fresh engine's first planned commit sequence
        // (1): the append fails with a sequence gap.
        let wal_path = dir.path().join("gap.wal");
        let wal = Arc::new(WalWriter::open(&wal_path, 8, 60_000_000).unwrap());
        wal.append_transfer(1, &warm_payload()).await.unwrap();

        let engine = Arc::new(LedgerEngine::new());
        engine
            .create_account(account("acct-alice", AccountKind::User, 1_000))
            .unwrap();
        engine
            .create_account(account("acct-bob", AccountKind::User, 0))
            .unwrap();
        engine
            .create_account(account(
                "acct-issuance-float",
                AccountKind::Issuance,
                -1_000,
            ))
            .unwrap();

        let db = Arc::new(
            SqliteBackend::open(&dir.path().join("gap.db"))
                .await
                .unwrap(),
        );
        let state = ApiState::new(
            engine.clone(),
            wal,
            wal_path,
            db,
            Arc::new(InMemoryCache::default()),
            0,
            false,
        )
        .await
        .unwrap();
        let server = TestServer::new(router(state)).unwrap();

        // A perfectly valid request...
        let response = server
            .post("/v1/transfers")
            .json(&transfer_body(
                "key-gap-0001",
                "acct-alice",
                "acct-bob",
                100,
            ))
            .await;

        // ...fails with 400 because the WAL append (the persist step) failed.
        assert_eq!(response.status_code(), StatusCode::BAD_REQUEST);
        let body: Value = response.json();
        assert!(body["error"].as_str().unwrap().contains("invalid amount"));

        // The engine is untouched — retrying the same transfer later is safe.
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 1_000);
        assert_eq!(engine.account("acct-bob").unwrap().balance_minor, 0);
        assert_eq!(engine.account("acct-alice").unwrap().version, 0);
        assert!(engine.invariant_ok().unwrap());
    }

    #[test]
    fn ledger_error_status_mapping_is_exact() {
        let cases: [(LedgerError, u16); 6] = [
            (LedgerError::InvalidAmount, 400),
            (LedgerError::SelfTransfer, 400),
            (LedgerError::CurrencyMismatch, 400),
            (LedgerError::UnknownAccount("acct-ghost".to_string()), 400),
            (LedgerError::InsufficientFunds, 409),
            (LedgerError::IdempotencyConflict, 409),
        ];
        for (error, expected) in cases {
            let api_error = ApiError::from(error);
            assert_eq!(api_error.status.as_u16(), expected);
        }
    }

    #[tokio::test]
    async fn list_transfers_returns_recent_from_database() {
        let dir = tempdir().unwrap();
        let (server, _engine) = build_server(&dir, false).await;
        seed_standard_ledger(&server).await;

        server
            .post("/v1/transfers")
            .json(&transfer_body(
                "list-key-001",
                "acct-alice",
                "acct-bob",
                100,
            ))
            .await;
        server
            .post("/v1/transfers")
            .json(&transfer_body(
                "list-key-002",
                "acct-alice",
                "acct-bob",
                200,
            ))
            .await;

        let all: Value = server.get("/v1/transfers").await.json();
        let transfers = all["transfers"].as_array().unwrap();
        assert_eq!(transfers.len(), 2);
        // Newest sequence first.
        assert_eq!(transfers[0]["sequence"], 2);
        assert_eq!(transfers[0]["idempotency_key"], "list-key-002");
        assert_eq!(transfers[0]["idempotent_replay"], false);
        assert_eq!(transfers[1]["sequence"], 1);

        let limited: Value = server
            .get("/v1/transfers")
            .add_query_params([("limit", "1")])
            .await
            .json();
        let limited = limited["transfers"].as_array().unwrap();
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0]["sequence"], 2);
    }

    #[tokio::test]
    async fn transfer_metadata_is_persisted_but_excluded_from_idempotency() {
        let dir = tempdir().unwrap();
        let (state, _engine, wal) = build_state(&dir, false).await;
        let server = TestServer::new(router(state)).unwrap();
        seed_standard_ledger(&server).await;

        let mut body = transfer_body("meta-key-0001", "acct-alice", "acct-bob", 500);
        body["metadata"] = json!({ "correlation_id": "corr-123", "note": "hello" });
        let receipt: Value = server.post("/v1/transfers").json(&body).await.json();
        assert_eq!(receipt["idempotent_replay"], false);

        // The database persisted the correlation id from the metadata.
        let listed: Value = server.get("/v1/transfers").await.json();
        assert_eq!(listed["transfers"][0]["correlation_id"], "corr-123");

        // The WAL frame carries the full metadata verbatim.
        wal.flush().await.unwrap();
        let frame = decode_last_wal_frame(&dir.path().join("api-test.wal"));
        assert_eq!(
            frame.metadata,
            Some(json!({ "correlation_id": "corr-123", "note": "hello" }))
        );

        // Same key + same financial payload + different metadata: still an
        // idempotent replay, because the engine hash never sees metadata.
        body["metadata"] = json!({ "correlation_id": "corr-999" });
        let replay: Value = server.post("/v1/transfers").json(&body).await.json();
        assert_eq!(replay["idempotent_replay"], true);
        assert_eq!(replay["transfer_id"], receipt["transfer_id"]);

        // Replay appended no new frame, so state verification still matches.
        let verify: Value = server.post("/v1/ledger/replay-verify").await.json();
        assert_eq!(verify["match"], true);
    }

    #[tokio::test]
    async fn cors_allows_any_origin_without_credentials() {
        let dir = tempdir().unwrap();
        let (server, _engine) = build_server(&dir, false).await;

        let response = server
            .get("/health")
            .add_header(
                header::ORIGIN,
                HeaderValue::from_static("http://localhost:5173"),
            )
            .await;
        response.assert_status_ok();
        assert_eq!(response.header("access-control-allow-origin"), "*");
        assert!(
            response
                .headers()
                .get("access-control-allow-credentials")
                .is_none(),
            "credentials must not be allowed"
        );
    }
}
