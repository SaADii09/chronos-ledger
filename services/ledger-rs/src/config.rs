//! Runtime configuration for the ChronosLedger service.
//!
//! [`Settings::load`] reads direct environment variables only (no config
//! files, no implicit `.env` loading). Recognized keys and defaults:
//!
//! | Key | Field | Default |
//! |---|---|---|
//! | `CHRONOS_DB_MODE` | [`Settings::db_mode`] | [`DbMode::Auto`] |
//! | `DATABASE_URL` | [`Settings::database_url`] | unset (`None`) |
//! | `REDIS_URL` | [`Settings::redis_url`] | unset (`None`) |
//! | `CHRONOS_WAL_PATH` | [`Settings::wal_path`] | `./chronos.wal` |
//! | `LEDGER_PORT` | [`Settings::ledger_port`] | `8080` |
//! | `CHRONOS_ENABLE_BENCH` | [`Settings::enable_bench`] | `false` |
//! | `CHRONOS_WAL_BATCH_MAX` | [`Settings::wal_batch_max`] | `256` |
//! | `CHRONOS_WAL_BATCH_WINDOW_US` | [`Settings::wal_batch_window_us`] | `100` |
//!
//! An unset variable always falls back to its default. A set-but-invalid
//! value is an error: unknown `CHRONOS_DB_MODE` values yield
//! [`ConfigError::InvalidDbMode`], and unparseable numeric or boolean values
//! yield [`ConfigError::ParseError`].

use std::env;
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

/// Database backend selection for the storage layer.
///
/// [`DbMode::Auto`] lets the storage layer pick a backend from the rest of
/// the configuration (e.g. Postgres when `DATABASE_URL` is set, SQLite
/// otherwise).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DbMode {
    Auto,
    Postgres,
    Sqlite,
}

impl DbMode {
    /// Canonical lowercase name of this mode (also accepted by
    /// `CHRONOS_DB_MODE`).
    pub fn as_str(self) -> &'static str {
        match self {
            DbMode::Auto => "auto",
            DbMode::Postgres => "postgres",
            DbMode::Sqlite => "sqlite",
        }
    }

    fn parse(value: &str) -> Result<Self, ConfigError> {
        let normalized = value.to_ascii_lowercase();
        match normalized.as_str() {
            "auto" => Ok(DbMode::Auto),
            "postgres" => Ok(DbMode::Postgres),
            "sqlite" => Ok(DbMode::Sqlite),
            _ => Err(ConfigError::InvalidDbMode(value.to_string())),
        }
    }
}

impl fmt::Display for DbMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Errors produced while loading [`Settings`].
#[derive(Debug)]
pub enum ConfigError {
    /// A required environment variable is missing.
    MissingEnv(String),
    /// An environment variable could not be parsed into its target type.
    ParseError {
        /// The offending environment key.
        key: String,
        /// The raw value that failed to parse.
        value: String,
    },
    /// `CHRONOS_DB_MODE` named an unknown database mode.
    InvalidDbMode(String),
    /// An I/O error occurred while applying the configuration.
    IoError(std::io::Error),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::MissingEnv(key) => {
                write!(f, "missing required environment variable: {key}")
            }
            ConfigError::ParseError { key, value } => {
                write!(f, "environment variable {key} has invalid value {value:?}")
            }
            ConfigError::InvalidDbMode(mode) => write!(
                f,
                "unknown CHRONOS_DB_MODE value {mode:?} (expected auto, postgres, or sqlite)"
            ),
            ConfigError::IoError(err) => write!(f, "configuration I/O error: {err}"),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConfigError::IoError(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ConfigError {
    fn from(err: std::io::Error) -> Self {
        ConfigError::IoError(err)
    }
}

/// Fully resolved service configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Which database backend the storage layer should use.
    pub db_mode: DbMode,
    /// Postgres connection string, when provided.
    pub database_url: Option<String>,
    /// Redis connection string (hot-path cache), when provided.
    pub redis_url: Option<String>,
    /// Filesystem path of the write-ahead log.
    pub wal_path: PathBuf,
    /// TCP port the HTTP API listens on.
    pub ledger_port: u16,
    /// Whether to run the benchmark workload on startup.
    pub enable_bench: bool,
    /// Maximum number of entries grouped into one WAL batch flush.
    pub wal_batch_max: usize,
    /// Maximum time (in microseconds) a WAL batch may wait before flushing.
    pub wal_batch_window_us: u64,
}

impl Settings {
    /// Loads settings from the process environment, applying the documented
    /// defaults for every unset variable.
    pub fn load() -> Result<Self, ConfigError> {
        let db_mode = read_env("CHRONOS_DB_MODE")?;
        let db_mode = match db_mode {
            Some(value) => DbMode::parse(&value)?,
            None => DbMode::Auto,
        };

        let database_url = read_env("DATABASE_URL")?;
        let redis_url = read_env("REDIS_URL")?;

        let wal_path = match read_env("CHRONOS_WAL_PATH")? {
            Some(value) => PathBuf::from(value),
            None => PathBuf::from("./chronos.wal"),
        };

        let ledger_port = parse_env("LEDGER_PORT", 8080)?;
        let enable_bench = parse_bench_flag("CHRONOS_ENABLE_BENCH")?;
        let wal_batch_max = parse_env("CHRONOS_WAL_BATCH_MAX", 256usize)?;
        let wal_batch_window_us = parse_env("CHRONOS_WAL_BATCH_WINDOW_US", 100u64)?;

        Ok(Settings {
            db_mode,
            database_url,
            redis_url,
            wal_path,
            ledger_port,
            enable_bench,
            wal_batch_max,
            wal_batch_window_us,
        })
    }
}

const NON_UNICODE_PLACEHOLDER: &str = "<not-unicode>";

/// Reads an optional string variable; `None` when unset.
fn read_env(key: &str) -> Result<Option<String>, ConfigError> {
    match env::var(key) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => Err(ConfigError::ParseError {
            key: key.to_string(),
            value: NON_UNICODE_PLACEHOLDER.to_string(),
        }),
    }
}

/// Reads an integer-like variable with a default for the unset case.
fn parse_env<T>(key: &str, default: T) -> Result<T, ConfigError>
where
    T: FromStr,
{
    match read_env(key)? {
        Some(value) => value.parse::<T>().map_err(|_| ConfigError::ParseError {
            key: key.to_string(),
            value: value.clone(),
        }),
        None => Ok(default),
    }
}

/// Reads the benchmark flag. Accepted values are `true`, `false`, `1`, and
/// `0`, case-insensitively; anything else is a [`ConfigError::ParseError`].
fn parse_bench_flag(key: &str) -> Result<bool, ConfigError> {
    match read_env(key)? {
        Some(value) => match value.to_ascii_lowercase().as_str() {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            _ => Err(ConfigError::ParseError {
                key: key.to_string(),
                value,
            }),
        },
        None => Ok(false),
    }
}
