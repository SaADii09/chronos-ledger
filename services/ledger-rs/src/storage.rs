//! Durable storage and hot-path cache backends with mandatory local
//! fallbacks.
//!
//! The engine and WAL are the authority for committed ledger state; this
//! module persists projections of that state and caches hot reads. Every
//! cloud endpoint has a local fallback so the service always runs:
//!
//! | Endpoint | Connects | Backend |
//! |---|---|---|
//! | `DATABASE_URL` (Postgres) | yes | [`PostgresBackend`] |
//! | `DATABASE_URL` | no / unset | [`SqliteBackend`] at `<wal_path>.db` |
//! | `REDIS_URL` (Upstash) | yes | [`UpstashCache`] |
//! | `REDIS_URL` | no / unset | [`InMemoryCache`] (DashMap) |
//!
//! [`create_backends`] encodes the selection rules: Postgres is only chosen
//! when `DATABASE_URL` exists, `db_mode` is not [`DbMode::Sqlite`], and the
//! connection succeeds; any other outcome logs a warning and degrades to
//! SQLite. Redis is only chosen when `REDIS_URL` exists and the connection
//! succeeds. Failure paths never log credentials or connection URLs — error
//! text is passed through [`sanitize_for_log`] first.
//!
//! [`TransferRecord`] keeps metadata separate from
//! [`crate::domain::TransferRequest`], so the engine's canonical financial
//! payload (and therefore its hash and idempotency semantics) never changes.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use dashmap::DashMap;
use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

use crate::config::{DbMode, Settings};
use crate::domain::{Account, AccountKind, Currency, TransferReceipt, TransferRequest};

/// Errors surfaced by the storage and cache layers.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    /// The durable database (SQLite or Postgres) failed.
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    /// The Redis/Upstash cache failed.
    #[error("cache error: {0}")]
    Cache(#[from] redis::RedisError),
    /// Local filesystem access failed (e.g. creating the SQLite parent
    /// directory).
    #[error("storage I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// A bounded cloud connection attempt exceeded its deadline.
    #[error("backend connection timed out: {0}")]
    Timeout(String),
    /// A stored value violated the persistence contract (unknown enum code).
    #[error("stored value out of contract: {0}")]
    Corrupt(String),
}

/// Caller-supplied transfer metadata, persisted next to the financial
/// payload. Deliberately separate from [`crate::domain::TransferRequest`]:
/// the engine's canonical payload, hash, and idempotency comparison never
/// see these fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferMetadata<'a> {
    /// Idempotency key supplied by the API caller.
    pub idempotency_key: &'a str,
    /// Optional correlation id for cross-service tracing.
    pub correlation_id: Option<&'a str>,
}

/// Persistence payload for one committed transfer (or its idempotent
/// replay): the canonical request, its receipt, and the caller metadata as
/// a borrowed view. Backends copy the fields into their row encoding inside
/// [`DbBackend::record_transfer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferRecord<'a> {
    /// Canonical financial payload (never extended with metadata).
    pub request: &'a TransferRequest,
    /// Receipt of the committed transfer (or its idempotent replay).
    pub receipt: &'a TransferReceipt,
    /// Caller metadata persisted alongside the payload.
    pub metadata: TransferMetadata<'a>,
}

impl<'a> TransferRecord<'a> {
    /// Composes a persistence payload from its borrowed parts.
    pub fn from_parts(
        request: &'a TransferRequest,
        receipt: &'a TransferReceipt,
        metadata: TransferMetadata<'a>,
    ) -> Self {
        Self {
            request,
            receipt,
            metadata,
        }
    }
}

/// Owned snapshot of one persisted transfer row, as returned by
/// [`DbBackend::recent_transfers`] (newest sequence first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredTransfer {
    /// Deterministic hexadecimal transfer identifier.
    pub transfer_id: String,
    /// Monotonic commit sequence, unique per committed transfer.
    pub sequence: u64,
    /// `true` when this row was recorded from an idempotent replay receipt.
    pub idempotent_replay: bool,
    /// Debit leg account id.
    pub debit_account_id: String,
    /// Credit leg account id.
    pub credit_account_id: String,
    /// Signed integer minor units.
    pub amount_minor: i64,
    /// Canonical ISO-4217 alphabetic code (`USD` / `PKR`).
    pub currency: String,
    /// Idempotency key persisted with the transfer.
    pub idempotency_key: String,
    /// Optional correlation id persisted with the transfer.
    pub correlation_id: Option<String>,
}

/// Durable account/transfer persistence, implemented by [`PostgresBackend`]
/// (cloud) and [`SqliteBackend`] (mandatory local fallback).
#[async_trait]
pub trait DbBackend: Send + Sync {
    /// Stable lowercase backend identity, used by [`db_label`] for `/health`.
    fn label(&self) -> &'static str;

    /// Creates tables if missing. Idempotent; safe to call repeatedly.
    async fn init(&self) -> Result<(), StorageError>;

    /// Inserts or replaces the full account snapshot, keyed by account id.
    async fn upsert_account(&self, account: &Account) -> Result<(), StorageError>;

    /// Loads one account snapshot, or `None` when the id is unknown.
    async fn get_account(&self, account_id: &str) -> Result<Option<Account>, StorageError>;

    /// Lists every stored account sorted by account id (API listing).
    async fn list_accounts(&self) -> Result<Vec<Account>, StorageError>;

    /// Loads every stored account sorted by account id (engine hydration).
    async fn load_all_accounts(&self) -> Result<Vec<Account>, StorageError>;

    /// Persists a committed transfer (or idempotent replay) together with
    /// its caller metadata.
    async fn record_transfer(&self, record: &TransferRecord<'_>) -> Result<(), StorageError>;

    /// Most recent transfers, newest sequence first, capped at `limit`.
    async fn recent_transfers(&self, limit: usize) -> Result<Vec<StoredTransfer>, StorageError>;
}

/// Hot-path cache, implemented by [`UpstashCache`] (cloud) and
/// [`InMemoryCache`] (mandatory local fallback).
#[async_trait]
pub trait CacheBackend: Send + Sync {
    /// Stable lowercase backend identity, used by [`cache_label`] for
    /// `/health`.
    fn label(&self) -> &'static str;

    /// Returns the cached value, or `None` on miss or expiry.
    async fn get(&self, key: &str) -> Result<Option<String>, StorageError>;

    /// Stores a value with an optional TTL in whole seconds.
    async fn set(
        &self,
        key: &str,
        value: &str,
        ttl_seconds: Option<u64>,
    ) -> Result<(), StorageError>;

    /// `true` when the key currently holds a live (non-expired) value.
    async fn exists(&self, key: &str) -> Result<bool, StorageError>;
}

/// SQLite mirror of the ledger state at `<wal_path>.db`. The mandatory local
/// durable fallback: zero network dependencies.
pub struct SqliteBackend {
    pool: SqlitePool,
}

impl SqliteBackend {
    /// Opens (creating if missing) the SQLite database at `path`, creating
    /// its parent directory when needed.
    pub async fn open(path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await?;
        Ok(Self { pool })
    }
}

const SQLITE_CREATE_ACCOUNTS: &str = r#"
    CREATE TABLE IF NOT EXISTS accounts (
        account_id    TEXT PRIMARY KEY,
        currency      TEXT NOT NULL,
        kind          TEXT NOT NULL,
        balance_minor INTEGER NOT NULL,
        version       INTEGER NOT NULL
    )
"#;

const SQLITE_CREATE_TRANSFERS: &str = r#"
    CREATE TABLE IF NOT EXISTS transfers (
        sequence          INTEGER PRIMARY KEY,
        transfer_id       TEXT NOT NULL,
        idempotent_replay INTEGER NOT NULL,
        debit_account_id  TEXT NOT NULL,
        credit_account_id TEXT NOT NULL,
        amount_minor      INTEGER NOT NULL,
        currency          TEXT NOT NULL,
        idempotency_key   TEXT NOT NULL,
        correlation_id    TEXT
    )
"#;

const SQLITE_UPSERT_ACCOUNT: &str = r#"
    INSERT INTO accounts (account_id, currency, kind, balance_minor, version)
    VALUES (?, ?, ?, ?, ?)
    ON CONFLICT(account_id) DO UPDATE SET
        currency = excluded.currency,
        kind = excluded.kind,
        balance_minor = excluded.balance_minor,
        version = excluded.version
"#;

const SQLITE_SELECT_ACCOUNT: &str = r#"
    SELECT account_id, currency, kind, balance_minor, version
    FROM accounts
    WHERE account_id = ?
"#;

const SQLITE_SELECT_ALL_ACCOUNTS: &str = r#"
    SELECT account_id, currency, kind, balance_minor, version
    FROM accounts
    ORDER BY account_id
"#;

const SQLITE_INSERT_TRANSFER: &str = r#"
    INSERT INTO transfers (
        sequence, transfer_id, idempotent_replay,
        debit_account_id, credit_account_id, amount_minor, currency,
        idempotency_key, correlation_id
    )
    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
    ON CONFLICT(sequence) DO UPDATE SET
        transfer_id = excluded.transfer_id,
        idempotent_replay = excluded.idempotent_replay,
        debit_account_id = excluded.debit_account_id,
        credit_account_id = excluded.credit_account_id,
        amount_minor = excluded.amount_minor,
        currency = excluded.currency,
        idempotency_key = excluded.idempotency_key,
        correlation_id = excluded.correlation_id
"#;

const SQLITE_SELECT_RECENT_TRANSFERS: &str = r#"
    SELECT sequence, transfer_id, idempotent_replay,
           debit_account_id, credit_account_id, amount_minor, currency,
           idempotency_key, correlation_id
    FROM transfers
    ORDER BY sequence DESC
    LIMIT ?
"#;

#[async_trait]
impl DbBackend for SqliteBackend {
    fn label(&self) -> &'static str {
        "sqlite"
    }

    async fn init(&self) -> Result<(), StorageError> {
        sqlx::query(SQLITE_CREATE_ACCOUNTS)
            .execute(&self.pool)
            .await?;
        sqlx::query(SQLITE_CREATE_TRANSFERS)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn upsert_account(&self, account: &Account) -> Result<(), StorageError> {
        sqlx::query(SQLITE_UPSERT_ACCOUNT)
            .bind(&account.account_id)
            .bind(account.currency.as_str())
            .bind(kind_to_str(account.kind))
            .bind(account.balance_minor)
            // Versions are non-negative counters that fit i64 by construction.
            .bind(account.version as i64)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn get_account(&self, account_id: &str) -> Result<Option<Account>, StorageError> {
        let row: Option<(String, String, String, i64, i64)> = sqlx::query_as(SQLITE_SELECT_ACCOUNT)
            .bind(account_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(account_from_row).transpose()
    }

    async fn list_accounts(&self) -> Result<Vec<Account>, StorageError> {
        let rows: Vec<(String, String, String, i64, i64)> =
            sqlx::query_as(SQLITE_SELECT_ALL_ACCOUNTS)
                .fetch_all(&self.pool)
                .await?;
        rows.into_iter().map(account_from_row).collect()
    }

    async fn load_all_accounts(&self) -> Result<Vec<Account>, StorageError> {
        // Hydration and listing share the same deterministic sorted snapshot.
        self.list_accounts().await
    }

    async fn record_transfer(&self, record: &TransferRecord<'_>) -> Result<(), StorageError> {
        sqlx::query(SQLITE_INSERT_TRANSFER)
            .bind(record.receipt.sequence as i64)
            .bind(&record.receipt.transfer_id)
            .bind(i64::from(record.receipt.idempotent_replay))
            .bind(&record.request.debit_account_id)
            .bind(&record.request.credit_account_id)
            .bind(record.request.amount_minor)
            .bind(record.request.currency.as_str())
            .bind(record.metadata.idempotency_key)
            .bind(record.metadata.correlation_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn recent_transfers(&self, limit: usize) -> Result<Vec<StoredTransfer>, StorageError> {
        let rows: Vec<(
            i64,
            String,
            i64,
            String,
            String,
            i64,
            String,
            String,
            Option<String>,
        )> = sqlx::query_as(SQLITE_SELECT_RECENT_TRANSFERS)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.into_iter().map(transfer_from_row).collect())
    }
}

/// Postgres mirror of the ledger state for cloud deployments. Selected only
/// when the eager connect in [`PostgresBackend::connect`] succeeds.
pub struct PostgresBackend {
    pool: PgPool,
}

impl PostgresBackend {
    /// Bound for the eager initial connection so an unreachable
    /// `DATABASE_URL` cannot stall startup; [`create_backends`] falls back
    /// to SQLite on any error.
    const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

    /// Connects to `database_url`. The URL is never logged by this module.
    pub async fn connect(database_url: &str) -> Result<Self, StorageError> {
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(Self::CONNECT_TIMEOUT)
            .connect(database_url)
            .await?;
        Ok(Self { pool })
    }
}

const PG_CREATE_ACCOUNTS: &str = r#"
    CREATE TABLE IF NOT EXISTS accounts (
        account_id    TEXT PRIMARY KEY,
        currency      TEXT NOT NULL,
        kind          TEXT NOT NULL,
        balance_minor BIGINT NOT NULL,
        version       BIGINT NOT NULL
    )
"#;

const PG_CREATE_TRANSFERS: &str = r#"
    CREATE TABLE IF NOT EXISTS transfers (
        sequence          BIGINT PRIMARY KEY,
        transfer_id       TEXT NOT NULL,
        idempotent_replay BOOLEAN NOT NULL,
        debit_account_id  TEXT NOT NULL,
        credit_account_id TEXT NOT NULL,
        amount_minor      BIGINT NOT NULL,
        currency          TEXT NOT NULL,
        idempotency_key   TEXT NOT NULL,
        correlation_id    TEXT
    )
"#;

const PG_UPSERT_ACCOUNT: &str = r#"
    INSERT INTO accounts (account_id, currency, kind, balance_minor, version)
    VALUES ($1, $2, $3, $4, $5)
    ON CONFLICT (account_id) DO UPDATE SET
        currency = excluded.currency,
        kind = excluded.kind,
        balance_minor = excluded.balance_minor,
        version = excluded.version
"#;

const PG_SELECT_ACCOUNT: &str = r#"
    SELECT account_id, currency, kind, balance_minor, version
    FROM accounts
    WHERE account_id = $1
"#;

/// `COLLATE "C"` pins byte-order sorting so hydration order matches the
/// engine's canonical (Rust string) ordering regardless of database locale.
const PG_SELECT_ALL_ACCOUNTS: &str = r#"
    SELECT account_id, currency, kind, balance_minor, version
    FROM accounts
    ORDER BY account_id COLLATE "C"
"#;

const PG_INSERT_TRANSFER: &str = r#"
    INSERT INTO transfers (
        sequence, transfer_id, idempotent_replay,
        debit_account_id, credit_account_id, amount_minor, currency,
        idempotency_key, correlation_id
    )
    VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
    ON CONFLICT (sequence) DO UPDATE SET
        transfer_id = excluded.transfer_id,
        idempotent_replay = excluded.idempotent_replay,
        debit_account_id = excluded.debit_account_id,
        credit_account_id = excluded.credit_account_id,
        amount_minor = excluded.amount_minor,
        currency = excluded.currency,
        idempotency_key = excluded.idempotency_key,
        correlation_id = excluded.correlation_id
"#;

/// `idempotent_replay` is cast to `BIGINT` so the row tuple matches the
/// shared [`transfer_from_row`] decoder, which takes the SQLite `0/1`
/// encoding for both backends.
const PG_SELECT_RECENT_TRANSFERS: &str = r#"
    SELECT sequence, transfer_id, idempotent_replay::BIGINT,
           debit_account_id, credit_account_id, amount_minor, currency,
           idempotency_key, correlation_id
    FROM transfers
    ORDER BY sequence DESC
    LIMIT $1
"#;

#[async_trait]
impl DbBackend for PostgresBackend {
    fn label(&self) -> &'static str {
        "postgres"
    }

    async fn init(&self) -> Result<(), StorageError> {
        sqlx::query(PG_CREATE_ACCOUNTS).execute(&self.pool).await?;
        sqlx::query(PG_CREATE_TRANSFERS).execute(&self.pool).await?;
        Ok(())
    }

    async fn upsert_account(&self, account: &Account) -> Result<(), StorageError> {
        sqlx::query(PG_UPSERT_ACCOUNT)
            .bind(&account.account_id)
            .bind(account.currency.as_str())
            .bind(kind_to_str(account.kind))
            .bind(account.balance_minor)
            // Versions are non-negative counters that fit i64 by construction.
            .bind(account.version as i64)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn get_account(&self, account_id: &str) -> Result<Option<Account>, StorageError> {
        let row: Option<(String, String, String, i64, i64)> = sqlx::query_as(PG_SELECT_ACCOUNT)
            .bind(account_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(account_from_row).transpose()
    }

    async fn list_accounts(&self) -> Result<Vec<Account>, StorageError> {
        let rows: Vec<(String, String, String, i64, i64)> = sqlx::query_as(PG_SELECT_ALL_ACCOUNTS)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(account_from_row).collect()
    }

    async fn load_all_accounts(&self) -> Result<Vec<Account>, StorageError> {
        // Hydration and listing share the same deterministic sorted snapshot.
        self.list_accounts().await
    }

    async fn record_transfer(&self, record: &TransferRecord<'_>) -> Result<(), StorageError> {
        sqlx::query(PG_INSERT_TRANSFER)
            .bind(record.receipt.sequence as i64)
            .bind(&record.receipt.transfer_id)
            .bind(record.receipt.idempotent_replay)
            .bind(&record.request.debit_account_id)
            .bind(&record.request.credit_account_id)
            .bind(record.request.amount_minor)
            .bind(record.request.currency.as_str())
            .bind(record.metadata.idempotency_key)
            .bind(record.metadata.correlation_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn recent_transfers(&self, limit: usize) -> Result<Vec<StoredTransfer>, StorageError> {
        // `idempotent_replay` arrives as `BIGINT` (see the query comment),
        // matching the shared decoder's SQLite row shape.
        let rows: Vec<(
            i64,
            String,
            i64,
            String,
            String,
            i64,
            String,
            String,
            Option<String>,
        )> = sqlx::query_as(PG_SELECT_RECENT_TRANSFERS)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.into_iter().map(transfer_from_row).collect())
    }
}

/// In-process DashMap cache. The mandatory local cache fallback: zero
/// network dependencies, no shared state across processes.
#[derive(Debug, Default)]
pub struct InMemoryCache {
    entries: DashMap<String, CacheEntry>,
}

#[derive(Debug)]
struct CacheEntry {
    value: String,
    expires_at: Option<Instant>,
}

impl InMemoryCache {
    /// Reads a live value, lazily evicting expired entries. The read guard
    /// is released before any removal so a shared shard is never locked
    /// twice by this thread.
    fn lookup(&self, key: &str) -> Option<String> {
        let (value, expired) = {
            let entry = self.entries.get(key)?;
            let expired = entry.expires_at.is_some_and(|at| Instant::now() >= at);
            (entry.value.clone(), expired)
        };
        if expired {
            self.entries.remove(key);
            None
        } else {
            Some(value)
        }
    }
}

#[async_trait]
impl CacheBackend for InMemoryCache {
    fn label(&self) -> &'static str {
        "in_memory"
    }

    async fn get(&self, key: &str) -> Result<Option<String>, StorageError> {
        Ok(self.lookup(key))
    }

    async fn set(
        &self,
        key: &str,
        value: &str,
        ttl_seconds: Option<u64>,
    ) -> Result<(), StorageError> {
        let expires_at = ttl_seconds.map(|secs| Instant::now() + Duration::from_secs(secs));
        self.entries.insert(
            key.to_string(),
            CacheEntry {
                value: value.to_string(),
                expires_at,
            },
        );
        Ok(())
    }

    async fn exists(&self, key: &str) -> Result<bool, StorageError> {
        Ok(self.lookup(key).is_some())
    }
}

/// Redis/Upstash cache on a reconnecting [`redis::aio::ConnectionManager`].
pub struct UpstashCache {
    connection: redis::aio::ConnectionManager,
}

impl UpstashCache {
    /// Bound for the connection attempt so an unreachable `REDIS_URL`
    /// cannot stall startup; [`create_backends`] falls back to the
    /// in-memory cache on any error.
    const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

    /// Connects to `redis_url` (plain `redis://` or TLS `rediss://`). The
    /// URL is never logged by this module.
    pub async fn connect(redis_url: &str) -> Result<Self, StorageError> {
        let client = redis::Client::open(redis_url)?;
        let connection = tokio::time::timeout(
            Self::CONNECT_TIMEOUT,
            redis::aio::ConnectionManager::new(client),
        )
        .await
        .map_err(|_| StorageError::Timeout("redis connect".to_string()))??;
        Ok(Self { connection })
    }
}

#[async_trait]
impl CacheBackend for UpstashCache {
    fn label(&self) -> &'static str {
        "upstash"
    }

    async fn get(&self, key: &str) -> Result<Option<String>, StorageError> {
        // ConnectionManager clones are cheap handles into a shared
        // multiplexed connection.
        let mut connection = self.connection.clone();
        let mut command = redis::cmd("GET");
        command.arg(key);
        let value: Option<String> = command.query_async(&mut connection).await?;
        Ok(value)
    }

    async fn set(
        &self,
        key: &str,
        value: &str,
        ttl_seconds: Option<u64>,
    ) -> Result<(), StorageError> {
        let mut connection = self.connection.clone();
        let mut command = redis::cmd("SET");
        command.arg(key).arg(value);
        if let Some(seconds) = ttl_seconds {
            command.arg("EX").arg(seconds);
        }
        let _ok: String = command.query_async(&mut connection).await?;
        Ok(())
    }

    async fn exists(&self, key: &str) -> Result<bool, StorageError> {
        let mut connection = self.connection.clone();
        let mut command = redis::cmd("EXISTS");
        command.arg(key);
        let count: i64 = command.query_async(&mut connection).await?;
        Ok(count > 0)
    }
}

/// Maps a stored `kind` code back to [`AccountKind`].
fn kind_from_str(raw: &str) -> Result<AccountKind, StorageError> {
    match raw {
        "USER" => Ok(AccountKind::User),
        "MERCHANT" => Ok(AccountKind::Merchant),
        "TREASURY" => Ok(AccountKind::Treasury),
        "ISSUANCE" => Ok(AccountKind::Issuance),
        other => Err(StorageError::Corrupt(format!("unknown kind {other:?}"))),
    }
}

/// Canonical stored code for an [`AccountKind`].
fn kind_to_str(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::User => "USER",
        AccountKind::Merchant => "MERCHANT",
        AccountKind::Treasury => "TREASURY",
        AccountKind::Issuance => "ISSUANCE",
    }
}

/// Hydrates an [`Account`] from one storage row
/// `(account_id, currency, kind, balance_minor, version)`.
fn account_from_row(
    (account_id, currency, kind, balance_minor, version): (String, String, String, i64, i64),
) -> Result<Account, StorageError> {
    let currency = Currency::parse(&currency)
        .map_err(|_| StorageError::Corrupt(format!("unknown currency code {currency:?}")))?;
    Ok(Account {
        account_id,
        currency,
        kind: kind_from_str(&kind)?,
        balance_minor,
        // Stored versions are non-negative counters by construction.
        version: version as u64,
    })
}

/// Hydrates a [`StoredTransfer`] from one storage row.
fn transfer_from_row(
    (
        sequence,
        transfer_id,
        idempotent_replay,
        debit_account_id,
        credit_account_id,
        amount_minor,
        currency,
        idempotency_key,
        correlation_id,
    ): (
        i64,
        String,
        i64,
        String,
        String,
        i64,
        String,
        String,
        Option<String>,
    ),
) -> StoredTransfer {
    StoredTransfer {
        transfer_id,
        // Stored sequences are non-negative counters by construction.
        sequence: sequence as u64,
        idempotent_replay: idempotent_replay != 0,
        debit_account_id,
        credit_account_id,
        amount_minor,
        currency,
        idempotency_key,
        correlation_id,
    }
}

/// Redacts connection strings from an error message before logging, so
/// credentials embedded in URLs never reach the logs. Everything from the
/// scheme separator to the next whitespace (the whole `scheme://user:
/// password@host:port/path` span, userinfo included) is dropped; only the
/// trailing error detail, if any, is kept.
fn sanitize_for_log(message: &str) -> String {
    match message.split_once("://") {
        Some((_, tail)) => match tail.find(char::is_whitespace) {
            Some(rest_start) => {
                format!(
                    "<redacted connection string> {}",
                    tail[rest_start..].trim_start()
                )
            }
            None => "<redacted connection string>".to_string(),
        },
        None => message.to_string(),
    }
}

/// Builds the database and cache backends for `settings`, applying the
/// mandatory fallbacks. Only an unusable local SQLite file is a hard error:
/// every cloud endpoint failure degrades with a warning instead.
pub async fn create_backends(
    settings: &Settings,
) -> Result<(Box<dyn DbBackend>, Box<dyn CacheBackend>), StorageError> {
    let db = create_db_backend(settings).await?;
    let cache = create_cache_backend(settings).await;
    Ok((db, cache))
}

/// Selects Postgres when eligible (URL present, mode allows it, connection
/// succeeds) and always falls back to SQLite otherwise.
async fn create_db_backend(settings: &Settings) -> Result<Box<dyn DbBackend>, StorageError> {
    if settings.db_mode == DbMode::Postgres && settings.database_url.is_none() {
        tracing::warn!(
            "storage: CHRONOS_DB_MODE=postgres without DATABASE_URL; falling back to sqlite"
        );
    }
    let postgres_selected = settings.database_url.is_some() && settings.db_mode != DbMode::Sqlite;
    if postgres_selected {
        let database_url = settings
            .database_url
            .as_deref()
            .expect("postgres_selected implies database_url is set");
        match PostgresBackend::connect(database_url).await {
            Ok(backend) => {
                tracing::info!("storage: using postgres backend");
                return Ok(Box::new(backend));
            }
            Err(error) => tracing::warn!(
                "storage: postgres connection failed ({}); falling back to sqlite",
                sanitize_for_log(&error.to_string())
            ),
        }
    }
    let sqlite_path = sqlite_path_from_wal(&settings.wal_path);
    let backend = SqliteBackend::open(&sqlite_path).await?;
    Ok(Box::new(backend))
}

/// Selects Redis/Upstash when the connection succeeds and always falls back
/// to the in-memory cache otherwise.
async fn create_cache_backend(settings: &Settings) -> Box<dyn CacheBackend> {
    if let Some(redis_url) = settings.redis_url.as_deref() {
        match UpstashCache::connect(redis_url).await {
            Ok(cache) => {
                tracing::info!("cache: using upstash/redis backend");
                return Box::new(cache);
            }
            Err(error) => tracing::warn!(
                "cache: redis connection failed ({}); falling back to in-memory cache",
                sanitize_for_log(&error.to_string())
            ),
        }
    }
    Box::new(InMemoryCache::default())
}

/// `/health` label for a database backend: a connected Postgres keeps its
/// name, anything else (the SQLite fallback) reports `sqlite_fallback`.
pub fn db_label(label: &str) -> &'static str {
    if label == "postgres" {
        "postgres"
    } else {
        "sqlite_fallback"
    }
}

/// `/health` label for a cache backend: a connected Upstash keeps its name,
/// anything else (the in-memory fallback) reports `in_memory`.
pub fn cache_label(label: &str) -> &'static str {
    if label == "upstash" {
        "upstash"
    } else {
        "in_memory"
    }
}

/// Local durable mirror path for a WAL path: `<wal_path>.db`.
pub fn sqlite_path_from_wal(wal_path: &Path) -> PathBuf {
    let mut path = wal_path.as_os_str().to_os_string();
    path.push(".db");
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::sync::{Mutex, MutexGuard, OnceLock};
    use std::time::Duration;

    use tempfile::TempDir;

    use super::*;
    use crate::config::{DbMode, Settings};
    use crate::domain::{Account, AccountKind, Currency, TransferReceipt, TransferRequest};

    // ------------------------------------------------------------------
    // Environment helpers (mirrors tests/config_env.rs, but for the unit
    // test binary). Rust runs unit tests on several threads inside one
    // process, so environment mutation is serialized through a global
    // mutex and every snapshot is restored on drop.
    // ------------------------------------------------------------------

    /// Every environment key that influences `Settings::load()`.
    const CONFIG_KEYS: [&str; 8] = [
        "CHRONOS_DB_MODE",
        "DATABASE_URL",
        "REDIS_URL",
        "CHRONOS_WAL_PATH",
        "LEDGER_PORT",
        "CHRONOS_ENABLE_BENCH",
        "CHRONOS_WAL_BATCH_MAX",
        "CHRONOS_WAL_BATCH_WINDOW_US",
    ];

    static ENV_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

    fn env_lock() -> MutexGuard<'static, ()> {
        ENV_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Removes every config key, applies `overrides`, and restores the
    /// previous process environment on drop (panic-safe).
    struct EnvRestore {
        saved: Vec<(String, Option<String>)>,
        _lock: MutexGuard<'static, ()>,
    }

    impl EnvRestore {
        fn apply(overrides: &[(&str, &str)]) -> Self {
            let lock = env_lock();
            let saved = CONFIG_KEYS
                .iter()
                .map(|key| ((*key).to_string(), env::var(key).ok()))
                .collect();
            for key in CONFIG_KEYS {
                env::remove_var(key);
            }
            for (key, value) in overrides {
                env::set_var(key, value);
            }
            Self { saved, _lock: lock }
        }
    }

    impl Drop for EnvRestore {
        fn drop(&mut self) {
            for (key, previous) in &self.saved {
                match previous {
                    Some(value) => env::set_var(key, value),
                    None => env::remove_var(key),
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Fixtures
    // ------------------------------------------------------------------

    /// Settings with no cloud endpoints: the storage layer must answer
    /// with the local SQLite and in-memory fallbacks.
    fn fallback_settings(wal_path: &std::path::Path) -> Settings {
        Settings {
            db_mode: DbMode::Auto,
            database_url: None,
            redis_url: None,
            wal_path: wal_path.to_path_buf(),
            ledger_port: 8080,
            enable_bench: false,
            wal_batch_max: 256,
            wal_batch_window_us: 100,
        }
    }

    fn account(
        id: &str,
        currency: Currency,
        kind: AccountKind,
        balance_minor: i64,
        version: u64,
    ) -> Account {
        Account {
            account_id: id.to_string(),
            currency,
            kind,
            balance_minor,
            version,
        }
    }

    /// Creates and initializes the fallback backends inside `dir`.
    async fn sqlite_backends(dir: &TempDir) -> (Box<dyn DbBackend>, Box<dyn CacheBackend>) {
        let settings = fallback_settings(&dir.path().join("chronos.wal"));
        let (db, cache) = create_backends(&settings)
            .await
            .expect("fallback backends must initialize without cloud endpoints");
        db.init().await.expect("sqlite init must succeed");
        (db, cache)
    }

    // ------------------------------------------------------------------
    // Required tests
    // ------------------------------------------------------------------

    #[tokio::test]
    async fn sqlite_fallback_initializes_without_database_url() {
        let dir = TempDir::new().expect("temp dir");
        let (db, cache) = sqlite_backends(&dir).await;

        assert_eq!(db.label(), "sqlite");
        assert_eq!(db_label(db.label()), "sqlite_fallback");
        assert_eq!(cache.label(), "in_memory");
        assert_eq!(cache_label(cache.label()), "in_memory");

        // The SQLite file materializes next to the WAL path: <wal_path>.db.
        let db_file = dir.path().join("chronos.wal.db");
        assert!(
            db_file.exists(),
            "sqlite file expected at {}",
            db_file.display()
        );

        // Storage is operational end to end.
        db.upsert_account(&account("acct-a", Currency::Usd, AccountKind::User, 100, 1))
            .await
            .expect("upsert must succeed");
        let stored = db
            .get_account("acct-a")
            .await
            .expect("get must succeed")
            .expect("row must exist");
        assert_eq!(stored.balance_minor, 100);
    }

    #[tokio::test]
    async fn sqlite_fallback_upserts_and_lists_accounts() {
        let dir = TempDir::new().expect("temp dir");
        let (db, _cache) = sqlite_backends(&dir).await;

        let alice = account("acct-alice", Currency::Usd, AccountKind::User, 10_000, 1);
        let bob = account("acct-bob", Currency::Pkr, AccountKind::Merchant, 0, 1);
        db.upsert_account(&alice).await.expect("upsert alice");
        db.upsert_account(&bob).await.expect("upsert bob");

        let loaded = db
            .get_account("acct-alice")
            .await
            .expect("get alice")
            .expect("alice row");
        assert_eq!(loaded, alice);

        let listed = db.list_accounts().await.expect("list");
        assert_eq!(listed.len(), 2);
        assert!(listed.contains(&alice));
        assert!(listed.contains(&bob));

        // Upsert replaces the stored snapshot.
        let alice_v2 = account("acct-alice", Currency::Usd, AccountKind::User, 9_500, 2);
        db.upsert_account(&alice_v2).await.expect("upsert alice v2");
        assert_eq!(
            db.get_account("acct-alice")
                .await
                .expect("get")
                .expect("row"),
            alice_v2
        );
        assert_eq!(db.list_accounts().await.expect("list").len(), 2);

        // Unknown ids read back as None.
        assert_eq!(db.get_account("acct-ghost").await.expect("get"), None);
    }

    #[tokio::test]
    async fn load_all_accounts_returns_hydrated_accounts() {
        let dir = TempDir::new().expect("temp dir");
        let (db, _cache) = sqlite_backends(&dir).await;

        let seed = [
            account("acct-carol", Currency::Usd, AccountKind::User, 250, 3),
            account("acct-dave", Currency::Pkr, AccountKind::Treasury, -500, 7),
            account(
                "acct-issuance",
                Currency::Usd,
                AccountKind::Issuance,
                1_000_000,
                11,
            ),
        ];
        for acct in &seed {
            db.upsert_account(acct).await.expect("upsert seed account");
        }

        let hydrated = db.load_all_accounts().await.expect("load all");
        let mut expected = seed.to_vec();
        expected.sort_by(|left, right| left.account_id.cmp(&right.account_id));
        assert_eq!(
            hydrated, expected,
            "load_all_accounts must hydrate every stored field"
        );
    }

    #[tokio::test]
    async fn in_memory_cache_falls_back_without_redis_url() {
        let dir = TempDir::new().expect("temp dir");
        let settings = fallback_settings(&dir.path().join("chronos.wal"));
        assert_eq!(settings.redis_url, None);

        let (_db, cache) = create_backends(&settings)
            .await
            .expect("backends must initialize without redis");
        assert_eq!(cache.label(), "in_memory");
        assert_eq!(cache_label(cache.label()), "in_memory");

        // The fallback is fully functional through the trait object.
        cache.set("health", "ok", None).await.expect("cache set");
        assert_eq!(
            cache.get("health").await.expect("cache get").as_deref(),
            Some("ok")
        );
        assert!(cache.exists("health").await.expect("cache exists"));
    }

    #[tokio::test]
    async fn sqlite_backend_reports_fallback_label() {
        let dir = TempDir::new().expect("temp dir");
        let wal_path = dir.path().join("chronos.wal");
        let backend = SqliteBackend::open(&sqlite_path_from_wal(&wal_path))
            .await
            .expect("sqlite open");
        assert_eq!(backend.label(), "sqlite");
        assert_eq!(db_label(backend.label()), "sqlite_fallback");

        // Explicit Postgres selection and Upstash keep their own labels.
        assert_eq!(db_label("postgres"), "postgres");
        assert_eq!(cache_label("upstash"), "upstash");

        // Unknown strings are conservative: they surface as the fallbacks.
        assert_eq!(db_label("unknown"), "sqlite_fallback");
        assert_eq!(cache_label("unknown"), "in_memory");
    }

    #[tokio::test]
    async fn cache_backend_set_get_exists_round_trips() {
        let cache = InMemoryCache::default();

        // Miss before write.
        assert_eq!(cache.get("session:1").await.expect("get"), None);
        assert!(!cache.exists("session:1").await.expect("exists"));

        cache.set("session:1", "alice", None).await.expect("set");
        assert_eq!(
            cache.get("session:1").await.expect("get").as_deref(),
            Some("alice")
        );
        assert!(cache.exists("session:1").await.expect("exists"));

        // Overwrite.
        cache.set("session:1", "bob", None).await.expect("set");
        assert_eq!(
            cache.get("session:1").await.expect("get").as_deref(),
            Some("bob")
        );

        // TTL expiry.
        cache
            .set("session:ttl", "ephemeral", Some(1))
            .await
            .expect("set ttl");
        assert!(cache.exists("session:ttl").await.expect("exists"));
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert_eq!(cache.get("session:ttl").await.expect("get"), None);
        assert!(!cache.exists("session:ttl").await.expect("exists"));

        // Round trip through the dyn trait object, as the API layer will.
        let cache: Box<dyn CacheBackend> = Box::new(InMemoryCache::default());
        cache.set("k", "v", None).await.expect("set");
        assert_eq!(cache.get("k").await.expect("get").as_deref(), Some("v"));
        assert!(cache.exists("k").await.expect("exists"));
    }

    #[tokio::test]
    async fn postgres_invalid_url_falls_back_to_sqlite() {
        let dir = TempDir::new().expect("temp dir");
        let wal_path = dir.path().join("chronos.wal");

        // Hermetic environment with the required overrides; the snapshot is
        // restored on drop, before the (slow) connection attempt runs.
        let settings = {
            let _env = EnvRestore::apply(&[
                ("DATABASE_URL", "postgres://invalid"),
                ("CHRONOS_DB_MODE", "auto"),
                ("CHRONOS_WAL_PATH", &wal_path.to_string_lossy()),
            ]);
            Settings::load().expect("settings must load with the test overrides")
        };
        assert_eq!(settings.database_url.as_deref(), Some("postgres://invalid"));
        assert_eq!(settings.db_mode, DbMode::Auto);

        let (db, _cache) = create_backends(&settings)
            .await
            .expect("create_backends must fall back to sqlite, not fail");

        // The unreachable Postgres URL must NOT surface as a postgres
        // backend: the actual backend is SQLite.
        assert_eq!(db.label(), "sqlite");
        assert_eq!(db_label(db.label()), "sqlite_fallback");

        // The fallback must be fully functional, not a stub.
        db.init().await.expect("sqlite init");
        db.upsert_account(&account(
            "acct-fallback",
            Currency::Usd,
            AccountKind::User,
            42,
            1,
        ))
        .await
        .expect("upsert");
        let stored = db
            .get_account("acct-fallback")
            .await
            .expect("get")
            .expect("row");
        assert_eq!(stored.balance_minor, 42);
    }

    #[tokio::test]
    async fn record_transfer_persists_metadata() {
        let dir = TempDir::new().expect("temp dir");
        let wal_path = dir.path().join("chronos.wal");
        let (db, _cache) = sqlite_backends(&dir).await;

        let request = TransferRequest {
            debit_account_id: "acct-alice".to_string(),
            credit_account_id: "acct-bob".to_string(),
            amount_minor: 500,
            currency: Currency::Usd,
        };
        let receipt = TransferReceipt {
            transfer_id: "abc123".to_string(),
            sequence: 1,
            idempotent_replay: false,
        };
        let metadata = TransferMetadata {
            idempotency_key: "idem-001",
            correlation_id: Some("corr-777"),
        };
        db.record_transfer(&TransferRecord::from_parts(&request, &receipt, metadata))
            .await
            .expect("record transfer");

        let stored = db.recent_transfers(10).await.expect("recent transfers");
        assert_eq!(stored.len(), 1);
        let tx = &stored[0];
        assert_eq!(tx.transfer_id, "abc123");
        assert_eq!(tx.sequence, 1);
        assert!(!tx.idempotent_replay);
        assert_eq!(tx.debit_account_id, "acct-alice");
        assert_eq!(tx.credit_account_id, "acct-bob");
        assert_eq!(tx.amount_minor, 500);
        assert_eq!(tx.currency, "USD");
        // Metadata round-trips separately from the domain request.
        assert_eq!(tx.idempotency_key, "idem-001");
        assert_eq!(tx.correlation_id.as_deref(), Some("corr-777"));

        // Persistence survives reopening the same SQLite file.
        drop(db);
        let reopened = SqliteBackend::open(&sqlite_path_from_wal(&wal_path))
            .await
            .expect("reopen sqlite");
        reopened.init().await.expect("re-init is a no-op");
        let reread = reopened
            .recent_transfers(10)
            .await
            .expect("recent transfers");
        assert_eq!(reread, stored);

        // A second transfer (idempotent replay) sorts newest-first, and the
        // limit is honored.
        let receipt2 = TransferReceipt {
            transfer_id: "def456".to_string(),
            sequence: 2,
            idempotent_replay: true,
        };
        let metadata2 = TransferMetadata {
            idempotency_key: "idem-002",
            correlation_id: None,
        };
        reopened
            .record_transfer(&TransferRecord::from_parts(&request, &receipt2, metadata2))
            .await
            .expect("record second transfer");

        let recent_first = reopened
            .recent_transfers(10)
            .await
            .expect("recent transfers");
        assert_eq!(recent_first.len(), 2);
        assert_eq!(recent_first[0].transfer_id, "def456");
        assert!(recent_first[0].idempotent_replay);
        assert_eq!(recent_first[0].correlation_id, None);
        assert_eq!(recent_first[1].transfer_id, "abc123");

        let limited = reopened
            .recent_transfers(1)
            .await
            .expect("recent transfers");
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0].transfer_id, "def456");
    }

    #[tokio::test]
    async fn redis_invalid_url_falls_back_to_in_memory() {
        let dir = TempDir::new().expect("temp dir");
        let settings = Settings {
            redis_url: Some("redis://invalid".to_string()),
            ..fallback_settings(&dir.path().join("chronos.wal"))
        };
        let (_db, cache) = create_backends(&settings)
            .await
            .expect("cache fallback must not fail create_backends");
        assert_eq!(cache.label(), "in_memory");
        assert_eq!(cache_label(cache.label()), "in_memory");
        cache.set("k", "v", None).await.expect("cache set");
        assert_eq!(
            cache.get("k").await.expect("cache get").as_deref(),
            Some("v")
        );
    }

    #[test]
    fn sanitize_for_log_redacts_connection_strings() {
        // Userinfo credentials and the host inside an embedded URL never
        // reach the log line: only the trailing error detail survives.
        assert_eq!(
            sanitize_for_log(
                "error connecting to server postgres://alice:s3cret@db.internal:5432/ledger: connection refused"
            ),
            "<redacted connection string> connection refused"
        );
        assert_eq!(
            sanitize_for_log("failed: rediss://default:token@upstash.io:6379"),
            "<redacted connection string>"
        );
        // Plain error text without a URL passes through unchanged.
        assert_eq!(
            sanitize_for_log("pool timed out while waiting for an open connection"),
            "pool timed out while waiting for an open connection"
        );
    }
}
