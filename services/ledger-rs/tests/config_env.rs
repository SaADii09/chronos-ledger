//! Integration tests: environment-driven configuration loading
//! (`ledger_rs::config`).
//!
//! `Settings::load()` reads direct environment keys, so these tests mutate
//! process environment variables. Rust runs integration tests on several
//! threads inside one process, therefore every scenario is serialized
//! through a global mutex and each scenario:
//!
//! 1. snapshots every config key,
//! 2. removes all config keys (hermetic baseline, immune to host env),
//! 3. applies its own overrides,
//! 4. restores the snapshot afterwards.

use std::env;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};

use ledger_rs::config::{ConfigError, DbMode, Settings};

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

/// Runs `scenario` with a hermetic environment: every config key removed
/// first, the given overrides applied, and the prior state restored after.
fn with_env(overrides: &[(&str, &str)], scenario: impl FnOnce()) {
    let _guard = env_lock();

    let saved: Vec<(&str, Option<String>)> = CONFIG_KEYS
        .iter()
        .map(|key| (*key, env::var(key).ok()))
        .collect();

    for key in CONFIG_KEYS {
        env::remove_var(key);
    }
    for (key, value) in overrides {
        env::set_var(key, value);
    }

    scenario();

    for (key, previous) in saved {
        match previous {
            Some(value) => env::set_var(key, value),
            None => env::remove_var(key),
        }
    }
}

#[test]
fn defaults_when_env_unset() {
    with_env(&[], || {
        let settings = Settings::load().expect("defaults must always load");
        assert_eq!(settings.db_mode, DbMode::Auto);
        assert_eq!(settings.wal_path, PathBuf::from("./chronos.wal"));
        assert_eq!(settings.ledger_port, 8080);
        assert!(!settings.enable_bench);
        assert_eq!(settings.wal_batch_max, 256);
        assert_eq!(settings.wal_batch_window_us, 100);
        assert_eq!(settings.database_url, None);
        assert_eq!(settings.redis_url, None);
    });
}

#[test]
fn explicit_db_mode_postgres() {
    with_env(&[("CHRONOS_DB_MODE", "postgres")], || {
        let settings = Settings::load().expect("postgres mode must load");
        assert_eq!(settings.db_mode, DbMode::Postgres);
    });
}

#[test]
fn explicit_db_mode_sqlite() {
    with_env(&[("CHRONOS_DB_MODE", "sqlite")], || {
        let settings = Settings::load().expect("sqlite mode must load");
        assert_eq!(settings.db_mode, DbMode::Sqlite);
    });
}

#[test]
fn custom_wal_path() {
    with_env(
        &[("CHRONOS_WAL_PATH", "C:/ledger-data/chronos.wal")],
        || {
            let settings = Settings::load().expect("custom WAL path must load");
            assert_eq!(
                settings.wal_path,
                PathBuf::from("C:/ledger-data/chronos.wal")
            );
        },
    );
}

#[test]
fn custom_ledger_port() {
    with_env(&[("LEDGER_PORT", "9090")], || {
        let settings = Settings::load().expect("custom port must load");
        assert_eq!(settings.ledger_port, 9090);
    });
}

#[test]
fn enable_bench_true() {
    with_env(&[("CHRONOS_ENABLE_BENCH", "true")], || {
        let settings = Settings::load().expect("bench=true must load");
        assert!(settings.enable_bench);
    });
}

#[test]
fn enable_bench_false() {
    with_env(&[("CHRONOS_ENABLE_BENCH", "false")], || {
        let settings = Settings::load().expect("bench=false must load");
        assert!(!settings.enable_bench);
    });
}

#[test]
fn wal_batch_max_override() {
    with_env(&[("CHRONOS_WAL_BATCH_MAX", "512")], || {
        let settings = Settings::load().expect("batch max=512 must load");
        assert_eq!(settings.wal_batch_max, 512);
    });
}

#[test]
fn wal_batch_window_us_override() {
    with_env(&[("CHRONOS_WAL_BATCH_WINDOW_US", "250")], || {
        let settings = Settings::load().expect("batch window=250us must load");
        assert_eq!(settings.wal_batch_window_us, 250);
    });
}

#[test]
fn missing_optional_urls_remain_none() {
    with_env(&[], || {
        let settings = Settings::load().expect("unset optional URLs must load");
        assert_eq!(settings.database_url, None);
        assert_eq!(settings.redis_url, None);
    });
}

#[test]
fn optional_urls_are_read_when_set() {
    with_env(
        &[
            ("DATABASE_URL", "postgres://ledger:secret@db:5432/chronos"),
            ("REDIS_URL", "redis://cache:6379/0"),
        ],
        || {
            let settings = Settings::load().expect("set URLs must load");
            assert_eq!(
                settings.database_url.as_deref(),
                Some("postgres://ledger:secret@db:5432/chronos")
            );
            assert_eq!(settings.redis_url.as_deref(), Some("redis://cache:6379/0"));
        },
    );
}

#[test]
fn invalid_db_mode_returns_invalid_db_mode_error() {
    with_env(&[("CHRONOS_DB_MODE", "oracle")], || {
        let err = Settings::load().expect_err("unknown db mode must be rejected");
        assert!(
            matches!(err, ConfigError::InvalidDbMode(_)),
            "expected ConfigError::InvalidDbMode, got {err:?}"
        );
        assert!(err.to_string().contains("oracle"));
    });
}

#[test]
fn invalid_port_returns_parse_error() {
    with_env(&[("LEDGER_PORT", "not-a-port")], || {
        let err = Settings::load().expect_err("non-numeric port must be rejected");
        assert!(
            matches!(err, ConfigError::ParseError { ref key, .. } if key == "LEDGER_PORT"),
            "expected ConfigError::ParseError for LEDGER_PORT, got {err:?}"
        );
    });
}

#[test]
fn port_zero_rejected() {
    with_env(&[("LEDGER_PORT", "0")], || {
        let err = Settings::load().expect_err("port 0 is unbindable and must be rejected");
        assert!(
            matches!(err, ConfigError::ParseError { ref key, ref value }
                if key == "LEDGER_PORT" && value == "0"),
            "expected ParseError {{ LEDGER_PORT, \"0\" }}, got {err:?}"
        );
    });
}

#[test]
fn port_overflow_rejected() {
    with_env(&[("LEDGER_PORT", "70000")], || {
        let err = Settings::load().expect_err("ports above u16::MAX must be rejected");
        assert!(
            matches!(err, ConfigError::ParseError { ref key, .. } if key == "LEDGER_PORT"),
            "expected ConfigError::ParseError for LEDGER_PORT, got {err:?}"
        );
    });
}

#[test]
fn wal_batch_max_zero_rejected() {
    with_env(&[("CHRONOS_WAL_BATCH_MAX", "0")], || {
        let err = Settings::load().expect_err("zero batch max must be rejected");
        assert!(
            matches!(err, ConfigError::ParseError { ref key, .. }
                if key == "CHRONOS_WAL_BATCH_MAX"),
            "expected ConfigError::ParseError for CHRONOS_WAL_BATCH_MAX, got {err:?}"
        );
    });
}

#[test]
fn wal_batch_window_us_zero_rejected() {
    with_env(&[("CHRONOS_WAL_BATCH_WINDOW_US", "0")], || {
        let err = Settings::load().expect_err("zero batch window must be rejected");
        assert!(
            matches!(err, ConfigError::ParseError { ref key, .. }
                if key == "CHRONOS_WAL_BATCH_WINDOW_US"),
            "expected ConfigError::ParseError for CHRONOS_WAL_BATCH_WINDOW_US, got {err:?}"
        );
    });
}

#[test]
fn db_mode_surrounding_whitespace_is_trimmed() {
    with_env(&[("CHRONOS_DB_MODE", " postgres ")], || {
        let settings = Settings::load().expect("trimmed db mode must load");
        assert_eq!(settings.db_mode, DbMode::Postgres);
    });
}

#[test]
fn empty_wal_path_falls_back_to_default() {
    with_env(&[("CHRONOS_WAL_PATH", "")], || {
        let settings = Settings::load().expect("empty WAL path must fall back to default");
        assert_eq!(settings.wal_path, PathBuf::from("./chronos.wal"));
    });
}

#[test]
fn empty_database_url_is_none() {
    with_env(&[("DATABASE_URL", "")], || {
        let settings = Settings::load().expect("empty DATABASE_URL must load as None");
        assert_eq!(settings.database_url, None);
    });
}

#[test]
fn whitespace_only_values_fall_back_to_defaults() {
    with_env(
        &[
            ("CHRONOS_DB_MODE", "   "),
            ("LEDGER_PORT", "\t"),
            ("CHRONOS_WAL_BATCH_MAX", " "),
        ],
        || {
            let settings = Settings::load().expect("whitespace-only values must use defaults");
            assert_eq!(settings.db_mode, DbMode::Auto);
            assert_eq!(settings.ledger_port, 8080);
            assert_eq!(settings.wal_batch_max, 256);
        },
    );
}

#[test]
fn numeric_values_are_trimmed_before_parsing() {
    with_env(&[("LEDGER_PORT", " 9090 ")], || {
        let settings = Settings::load().expect("trimmed port must load");
        assert_eq!(settings.ledger_port, 9090);
    });
}

#[test]
fn bench_flag_is_trimmed_and_case_insensitive() {
    with_env(&[("CHRONOS_ENABLE_BENCH", " TRUE ")], || {
        let settings = Settings::load().expect("trimmed bench flag must load");
        assert!(settings.enable_bench);
    });
}

#[test]
fn parse_error_payload_keeps_original_untrimmed_value() {
    with_env(&[("LEDGER_PORT", " 0 ")], || {
        let err = Settings::load().expect_err("padded zero port must be rejected");
        assert!(
            matches!(err, ConfigError::ParseError { ref value, .. } if value == " 0 "),
            "error payload must keep the original untrimmed value, got {err:?}"
        );
    });
}

#[test]
fn url_values_are_trimmed() {
    with_env(&[("REDIS_URL", " redis://cache:6379/0 ")], || {
        let settings = Settings::load().expect("trimmed redis url must load");
        assert_eq!(settings.redis_url.as_deref(), Some("redis://cache:6379/0"));
    });
}
