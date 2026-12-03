//! Output schema for `benchmarks/results.json`, mirroring
//! `BENCHMARKS.md` §4 field-for-field (names and types).
//!
//! The arrays under `measured` are held as [`serde_json::Value`] on purpose:
//! the concrete per-cell entry shapes are produced by the workload tasks
//! (Tasks 4 and 5), while this module stays the single source of truth for
//! the §4 envelope. `run_id` is an exact RFC3339 UTC timestamp with seconds
//! precision (`2026-12-03T12:00:00Z`), formatted by hand from
//! [`std::time::SystemTime`] — no `chrono` dependency is added.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Contents of `benchmarks/results.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchResult {
    /// RFC3339 UTC timestamp with seconds precision (e.g. `2026-12-03T12:00:00Z`).
    pub run_id: String,
    /// Machine and toolchain the run executed on.
    pub environment: EnvironmentInfo,
    /// Published reference bands — citations, never measurements.
    pub baselines_reference: BaselinesReference,
    /// Measured results for the benchmark matrix.
    pub measured: MeasuredResults,
}

impl BenchResult {
    /// Builds a fresh result file: published references prefilled, `measured`
    /// empty (nothing has run yet), `run_id` as given.
    pub fn new(run_id: impl Into<String>, environment: EnvironmentInfo) -> Self {
        BenchResult {
            run_id: run_id.into(),
            environment,
            baselines_reference: BaselinesReference::published(),
            measured: MeasuredResults::empty(),
        }
    }
}

/// Machine and toolchain description of the benchmark host
/// (`BENCHMARKS.md` §4 `environment`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnvironmentInfo {
    /// OS + architecture label from [`std::env::consts`], e.g. `windows (x86_64)`.
    pub os: String,
    /// CPU brand string, or `"unknown"` when no detection path worked.
    pub cpu_model: String,
    /// Logical cores from [`std::thread::available_parallelism`] (`0` only
    /// if the OS refused to report, effectively never).
    pub cpu_cores: usize,
    /// Total RAM in GB as a label, or `"unknown"` (no new dependency is
    /// added just to read it — a fabricated number would be dishonest).
    pub ram_gb: String,
    /// Storage label, or `"unknown"`; set via `CHRONOS_BENCH_STORAGE_LABEL`
    /// (bench-local read — deliberately not part of `Settings`).
    pub storage_type: String,
    /// `rustc --version` output, or `"unknown"`.
    pub rust_version: String,
    /// Canonical backend label (`postgres_local | neon | sqlite_fallback`);
    /// [`EnvironmentInfo::capture`] leaves this `"unknown"` for callers,
    /// which know the real backend they drove.
    pub db_backend: String,
}

impl EnvironmentInfo {
    /// Best-effort capture of the current machine. Never panics and never
    /// blocks on a missing tool: every probe degrades to `"unknown"`.
    pub fn capture() -> Self {
        EnvironmentInfo {
            os: format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
            cpu_model: detect_cpu_model(),
            cpu_cores: std::thread::available_parallelism()
                .map(std::num::NonZeroUsize::get)
                .unwrap_or(0),
            // RAM detection needs a new dependency (sysinfo) on every
            // platform we target — "unknown" is the honest answer instead.
            ram_gb: "unknown".to_string(),
            storage_type: storage_label(),
            rust_version: detect_rust_version(),
            // Callers overwrite this with the canonical backend label of
            // the mode they actually drove (Tasks 2/3/5).
            db_backend: "unknown".to_string(),
        }
    }
}

/// Published reference bands cited in `BENCHMARKS.md` §1 and §4.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselinesReference {
    /// Where the reference numbers come from.
    pub source: String,
    /// Published PostgreSQL OLTP throughput band.
    pub postgres_oltp_tps_range: String,
    /// Published TigerBeetle single-node throughput band.
    pub tigerbeetle_local_tps_range: String,
    /// Published TigerBeetle-over-Postgres multiplier under skew.
    pub tigerbeetle_skew_multiplier: String,
}

impl BaselinesReference {
    /// The canonical citation strings from `BENCHMARKS.md` §4 — reference
    /// bands only, never presented as measurements.
    pub fn published() -> Self {
        BaselinesReference {
            source: "Published PostgreSQL vs TigerBeetle OLTP benchmarks".to_string(),
            postgres_oltp_tps_range: "3300-15000".to_string(),
            tigerbeetle_local_tps_range: "42000-48000+".to_string(),
            tigerbeetle_skew_multiplier: "4.6x".to_string(),
        }
    }
}

/// Measured section of the results file (`BENCHMARKS.md` §4 `measured`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeasuredResults {
    /// Per-cell entries for the uniform-random workload.
    pub uniform: Vec<serde_json::Value>,
    /// Per-cell entries for the Zipfian hot-account workload.
    pub zipfian_skew: Vec<serde_json::Value>,
    /// Crash-replay recovery summary object.
    pub wal_replay: serde_json::Value,
}

impl MeasuredResults {
    /// The shape a fresh (unmeasured) results file starts from.
    pub fn empty() -> Self {
        MeasuredResults {
            uniform: Vec::new(),
            zipfian_skew: Vec::new(),
            wal_replay: serde_json::Value::Object(serde_json::Map::new()),
        }
    }
}

/// Environment variable carrying a human storage label (`nvme`, `ci-runner`, ...).
/// Bench-local: deliberately not part of `Settings` / `.env.example`.
pub const STORAGE_LABEL_ENV: &str = "CHRONOS_BENCH_STORAGE_LABEL";

/// Formats `unix_seconds` as an exact RFC3339 UTC timestamp with seconds
/// precision: `YYYY-MM-DDTHH:MM:SSZ`.
pub fn rfc3339_utc(unix_seconds: i64) -> String {
    let days = unix_seconds.div_euclid(86_400);
    let seconds_of_day = unix_seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        seconds_of_day / 3_600,
        (seconds_of_day % 3_600) / 60,
        seconds_of_day % 60
    )
}

/// Wall-clock now as an RFC3339 UTC seconds-precision string — the `run_id`
/// of a results file. Instants before the UNIX epoch (impossible here)
/// degrade to the epoch rather than panicking.
pub fn run_id_now() -> String {
    let unix_seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0);
    rfc3339_utc(unix_seconds)
}

/// Converts days since 1970-01-01 to a proleptic-Gregorian `(year, month, day)`.
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    // Howard Hinnant's days->civil algorithm: era arithmetic over 400-year
    // cycles keeps every intermediate in i64 and handles negative days
    // (pre-1970 inputs) correctly, though benchmarks never see them.
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097; // [0, 146096]
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365; // [0, 399]
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100); // [0, 365]
    let month_index = (5 * day_of_year + 2) / 153; // [0, 11] -> March-based month
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32; // [1, 31]
    let month = (if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    }) as u32; // [1, 12]
    (year + i64::from(month <= 2), month, day)
}

/// Runs `program` and returns its trimmed stdout (`None` when the program is
/// missing or cannot be spawned — never panics).
fn command_stdout(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}

/// First meaningful line of command output: blank lines skipped, and a
/// leading header line equal (case-insensitively) to `header` dropped
/// (`wmic cpu get name` prints a `Name` header row first).
fn first_value_line(stdout: &str, header: &str) -> Option<String> {
    for (index, line) in stdout.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if index == 0 && trimmed.eq_ignore_ascii_case(header) {
            continue;
        }
        return Some(trimmed.to_string());
    }
    None
}

/// `wmic cpu get name` → the CPU brand string (Windows probe; returns `None`
/// wherever `wmic` is absent).
fn wmic_cpu_model() -> Option<String> {
    first_value_line(&command_stdout("wmic", &["cpu", "get", "name"])?, "Name")
}

/// First `model name` value in `/proc/cpuinfo` (Linux probe; `None` elsewhere).
fn proc_cpuinfo_model() -> Option<String> {
    cpuinfo_model_name(&std::fs::read_to_string("/proc/cpuinfo").ok()?)
}

/// Extracts the `model name` value from `/proc/cpuinfo` contents.
fn cpuinfo_model_name(contents: &str) -> Option<String> {
    contents.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if key.trim() != "model name" {
            return None;
        }
        let value = value.trim();
        if value.is_empty() {
            None
        } else {
            Some(value.to_string())
        }
    })
}

/// The platform-native CPU probe first; the other probe is a harmless
/// fallback (a doomed `wmic` / missing `/proc/cpuinfo` simply returns
/// `None`). Everything degrades to `"unknown"` — never a panic.
fn detect_cpu_model() -> String {
    let native = if cfg!(windows) {
        wmic_cpu_model()
    } else {
        proc_cpuinfo_model()
    };
    let fallback = if cfg!(windows) {
        proc_cpuinfo_model()
    } else {
        wmic_cpu_model()
    };
    native.or(fallback).unwrap_or_else(|| "unknown".to_string())
}

/// `rustc --version`, or `"unknown"` when the compiler is not on PATH.
fn detect_rust_version() -> String {
    command_stdout("rustc", &["--version"])
        .as_deref()
        .and_then(|stdout| first_value_line(stdout, ""))
        .unwrap_or_else(|| "unknown".to_string())
}

/// The benchmark storage label: `CHRONOS_BENCH_STORAGE_LABEL` (trimmed) or
/// `"unknown"`. Bench-local only — `Settings` stays untouched.
fn storage_label() -> String {
    match std::env::var(STORAGE_LABEL_ENV) {
        Ok(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => "unknown".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fully-populated result, exercised by the round-trip and field-name
    /// tests below.
    fn populated_result() -> BenchResult {
        BenchResult {
            run_id: "2026-12-03T12:00:00Z".to_string(),
            environment: EnvironmentInfo {
                os: "windows (x86_64)".to_string(),
                cpu_model: "Test CPU".to_string(),
                cpu_cores: 8,
                ram_gb: "16".to_string(),
                storage_type: "NVMe SSD".to_string(),
                rust_version: "rustc 1.84.0".to_string(),
                db_backend: "sqlite_fallback".to_string(),
            },
            baselines_reference: BaselinesReference::published(),
            measured: MeasuredResults::empty(),
        }
    }

    /// Structural RFC3339-UTC-seconds check (no regex crate): fixed length,
    /// fixed separators, digits everywhere else, and in-range fields.
    fn assert_rfc3339_utc_seconds(value: &str) {
        assert_eq!(
            value.len(),
            20,
            "run_id must be YYYY-MM-DDTHH:MM:SSZ: {value}"
        );
        let bytes = value.as_bytes();
        assert_eq!(bytes[19], b'Z', "must end with the UTC designator: {value}");
        for separator in [4usize, 7] {
            assert_eq!(bytes[separator], b'-', "date separator: {value}");
        }
        assert_eq!(bytes[10], b'T', "date/time separator: {value}");
        for separator in [13usize, 16] {
            assert_eq!(bytes[separator], b':', "time separator: {value}");
        }
        for position in [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18] {
            assert!(
                bytes[position].is_ascii_digit(),
                "position {position} not a digit: {value}"
            );
        }
        let year: i64 = value[0..4].parse().expect("year");
        let month: u32 = value[5..7].parse().expect("month");
        let day: u32 = value[8..10].parse().expect("day");
        let hour: u32 = value[11..13].parse().expect("hour");
        let minute: u32 = value[14..16].parse().expect("minute");
        let second: u32 = value[17..19].parse().expect("second");
        assert!((1970..=9999).contains(&year), "year out of range: {year}");
        assert!((1..=12).contains(&month), "month out of range: {month}");
        assert!((1..=31).contains(&day), "day out of range: {day}");
        assert!(hour < 24, "hour out of range: {hour}");
        assert!(minute < 60, "minute out of range: {minute}");
        assert!(second < 60, "second out of range: {second}");
    }

    #[test]
    fn bench_result_round_trips_through_json() {
        let result = populated_result();
        let json = serde_json::to_string_pretty(&result).expect("serialize");
        let parsed: BenchResult = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, result);
    }

    #[test]
    fn json_field_names_match_benchmarks_section_4() {
        let value = serde_json::to_value(populated_result()).expect("serialize");
        let object = value.as_object().expect("top-level object");

        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["baselines_reference", "environment", "measured", "run_id"]
        );

        let environment = object["environment"]
            .as_object()
            .expect("environment object");
        let mut keys: Vec<&str> = environment.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "cpu_cores",
                "cpu_model",
                "db_backend",
                "os",
                "ram_gb",
                "rust_version",
                "storage_type"
            ]
        );

        let baselines = object["baselines_reference"]
            .as_object()
            .expect("baselines object");
        let mut keys: Vec<&str> = baselines.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "postgres_oltp_tps_range",
                "source",
                "tigerbeetle_local_tps_range",
                "tigerbeetle_skew_multiplier"
            ]
        );

        let measured = object["measured"].as_object().expect("measured object");
        let mut keys: Vec<&str> = measured.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["uniform", "wal_replay", "zipfian_skew"]);
        assert!(measured["uniform"].as_array().expect("array").is_empty());
        assert!(measured["zipfian_skew"]
            .as_array()
            .expect("array")
            .is_empty());
        assert!(measured["wal_replay"]
            .as_object()
            .expect("object")
            .is_empty());
    }

    #[test]
    fn run_id_now_is_rfc3339_utc_with_seconds_precision() {
        assert_rfc3339_utc_seconds(&run_id_now());
    }

    #[test]
    fn rfc3339_conversion_matches_known_epoch_seconds() {
        assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_utc(1_700_000_000), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn capture_never_panics_and_fills_every_field() {
        // No assertion on specific values: this machine's real probes (or
        // their "unknown" fallbacks) are all acceptable; only the contract
        // "non-empty, never panics" is checked here.
        let environment = EnvironmentInfo::capture();
        assert!(!environment.os.is_empty());
        assert!(!environment.cpu_model.is_empty());
        assert!(!environment.ram_gb.is_empty());
        assert!(!environment.storage_type.is_empty());
        assert!(!environment.rust_version.is_empty());
        assert!(!environment.db_backend.is_empty());
        assert!(environment.cpu_cores <= 65_536);
    }

    #[test]
    fn capture_reads_storage_label_from_the_bench_local_env_var() {
        // std::env::set_var is process-wide, so this is the ONLY test that
        // mutates or asserts the storage label: other capture() callers run
        // concurrently but only assert non-emptiness.
        let previous = std::env::var(STORAGE_LABEL_ENV).ok();

        std::env::set_var(STORAGE_LABEL_ENV, "nvme-ssd");
        assert_eq!(EnvironmentInfo::capture().storage_type, "nvme-ssd");

        std::env::set_var(STORAGE_LABEL_ENV, "   ");
        assert_eq!(EnvironmentInfo::capture().storage_type, "unknown");

        std::env::remove_var(STORAGE_LABEL_ENV);
        assert_eq!(EnvironmentInfo::capture().storage_type, "unknown");

        match previous {
            Some(value) => std::env::set_var(STORAGE_LABEL_ENV, value),
            None => std::env::remove_var(STORAGE_LABEL_ENV),
        }
    }

    #[test]
    fn cpu_detection_degrades_to_unknown_without_panicking() {
        // Simulates the no-`wmic` fallback path: only a header and blank
        // lines are available, so the probe finds no value at all.
        assert_eq!(first_value_line("Name\r\n\r\n", "Name"), None);
        // Whatever this machine can detect (wmic, /proc/cpuinfo, or the
        // documented "unknown" fallback), the probes must not panic.
        assert!(!detect_cpu_model().is_empty());
        assert!(!detect_rust_version().is_empty());
    }

    #[test]
    fn cpuinfo_parser_extracts_model_name() {
        let contents = "processor\t: 0\nvendor_id\t: GenuineIntel\n\
             model name\t: Intel(R) Xeon(R) Platinum 8259CL\nflags\t\t: fpu vme\n";
        assert_eq!(
            cpuinfo_model_name(contents).as_deref(),
            Some("Intel(R) Xeon(R) Platinum 8259CL")
        );
        assert_eq!(cpuinfo_model_name("processor\t: 0\n"), None);
    }

    #[test]
    fn first_value_line_skips_the_header_and_blank_lines() {
        assert_eq!(
            first_value_line(
                "Name  \nIntel(R) Core(TM) i7-9750H CPU @ 2.60GHz  \n\n",
                "Name"
            )
            .as_deref(),
            Some("Intel(R) Core(TM) i7-9750H CPU @ 2.60GHz")
        );
        assert_eq!(first_value_line("", "Name"), None);
    }
}
