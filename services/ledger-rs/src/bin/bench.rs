//! ChronosLedger benchmark CLI (Step 4, Task 6).
//!
//! Drives the canonical benchmark matrix ([`ledger_rs::bench::run_matrix`])
//! and the cold crash-replay benchmark
//! ([`ledger_rs::bench::run_replay_benchmark`]) against the REAL merged
//! engine/WAL/DB code paths, then writes `benchmarks/results.json` and
//! `benchmarks/REPORT.md` — with the published PostgreSQL/TigerBeetle bands
//! strictly separated as REFERENCE vs MEASURED.
//!
//! Honesty rules enforced by this binary:
//! * artifacts are written only after a fully successful run (a failure
//!   leaves the previous artifacts untouched);
//! * the exact scale that ran is printed into the report (`--transfers`,
//!   `--runs`, `--concurrency`) — never a claim of a scale that did not run;
//! * warm-up transfers are executed and discarded before measured runs.

#![forbid(unsafe_code)]

use std::{path::PathBuf, time::Instant};

use ledger_rs::bench::{
    report::{render_report, write_report, write_results},
    run_matrix, run_replay_benchmark, uniform_selector, zipfian_selector, BenchResult,
    EnvironmentInfo,
};

/// Usage text for the benchmark CLI.
const USAGE: &str = "\
bench — ChronosLedger benchmark harness (Step 4)

Usage:
    bench [--mode <all|replay>]     what to run (default: all)
                                    'all'   = warm-up + measured matrix + 100k x 3 cold replay
                                    'replay' = warm-up + 100k x 3 cold replay only
          [--transfers <n>]         measured transfers per cell (default: 100000)
          [--runs <n>]              measured runs per cell (default: 3)
          [--concurrency <a,b,c>]   concurrency levels (default: 16,64,128)
          [--warmup-transfers <n>]  discarded warm-up transfers per mode (default: 10000)
          [--out <path>]            results JSON output (default: benchmarks/results.json)
          [--report <path>]         report output (default: benchmarks/REPORT.md)
          [--help]                  print this message

Notes:
- The matrix population is fixed at the canonical 10,000 accounts
  (BENCHMARKS.md §2) and always covers Modes A/B/C and both workloads;
  per-mode 'a'/'b'/'c' filtering is intentionally not offered so the
  canonical comparison stays intact.
- Runs complete only when every accounting invariant held and the replay
  hashes matched byte-exact; otherwise the process exits non-zero and no
  artifacts are written.
";

/// Canonical matrix account population (`BENCHMARKS.md` §2).
const CANONICAL_ACCOUNTS: usize = 10_000;

/// Cold replay size required by `BENCHMARKS.md` §2 (always runs in full).
const REPLAY_TRANSFERS: usize = 100_000;

/// Cold replay runs required by `BENCHMARKS.md` §2 (100% hash match across 3).
const REPLAY_RUNS: usize = 3;

/// Parsed command line.
struct Cli {
    mode: String,
    transfers: usize,
    runs: usize,
    concurrency: Vec<usize>,
    warmup_transfers: usize,
    out: PathBuf,
    report: PathBuf,
}

/// A discarded warm-up pass over one mode, so page caches, allocators and
/// lazy statics are warm before measured runs.
///
/// The account population MUST be the canonical [`CANONICAL_ACCOUNTS`]: the
/// shared selectors draw over that fixed population, so seeding fewer
/// accounts would make the selector return out-of-range indexes.
async fn warm_up_modes(transfers: usize) -> Result<(), String> {
    let started = Instant::now();
    ledger_rs::bench::run_mode_a(CANONICAL_ACCOUNTS, transfers, 2, 0, uniform_selector)
        .await
        .map_err(|error| format!("warm-up mode A failed: {error}"))?;
    ledger_rs::bench::run_mode_b(CANONICAL_ACCOUNTS, transfers, 2, 0, zipfian_selector)
        .await
        .map_err(|error| format!("warm-up mode B failed: {error}"))?;
    ledger_rs::bench::run_mode_c(
        CANONICAL_ACCOUNTS,
        transfers,
        2,
        0,
        uniform_selector,
        &[(64, 100)],
    )
    .await
    .map_err(|error| format!("warm-up mode C failed: {error}"))?;
    println!(
        "warm-up: {} transfers per mode discarded ({:.1}s)",
        transfers,
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

/// A discarded warm-up cold-replay round.
async fn warm_up_replay(transfers: usize) -> Result<(), String> {
    let started = Instant::now();
    ledger_rs::bench::run_replay_benchmark(transfers, 1)
        .await
        .map_err(|error| format!("warm-up replay failed: {error}"))?;
    println!(
        "warm-up: cold replay of {transfers} transfers discarded ({:.1}s)",
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

fn parse_args() -> Result<Cli, String> {
    let mut cli = Cli {
        mode: "all".to_string(),
        transfers: 100_000,
        runs: 3,
        concurrency: vec![16, 64, 128],
        warmup_transfers: 10_000,
        out: PathBuf::from("benchmarks/results.json"),
        report: PathBuf::from("benchmarks/REPORT.md"),
    };
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--help" | "-h" => {
                print!("{USAGE}");
                std::process::exit(0);
            }
            "--mode" => cli.mode = value()?,
            "--transfers" => {
                cli.transfers = value()?.parse().map_err(|_| "--transfers needs a number")?
            }
            "--runs" => cli.runs = value()?.parse().map_err(|_| "--runs needs a number")?,
            "--concurrency" => {
                cli.concurrency = value()?
                    .split(',')
                    .map(|item| item.trim().parse::<usize>())
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| "--concurrency needs a comma-separated list of numbers")?;
            }
            "--warmup-transfers" => {
                cli.warmup_transfers = value()?
                    .parse()
                    .map_err(|_| "--warmup-transfers needs a number")?
            }
            "--out" => cli.out = PathBuf::from(value()?),
            "--report" => cli.report = PathBuf::from(value()?),
            other => return Err(format!("unknown flag {other}\n\n{USAGE}")),
        }
    }
    if !matches!(cli.mode.as_str(), "all" | "replay") {
        return Err(format!(
            "unsupported --mode '{}': the canonical runner always covers Modes A/B/C and both workloads; use 'all' or 'replay'\n\n{USAGE}",
            cli.mode
        ));
    }
    if cli.transfers == 0
        || cli.runs == 0
        || cli.concurrency.is_empty()
        || cli.concurrency.contains(&0)
    {
        return Err("transfers/runs must be positive and concurrency must be a non-empty list of positive numbers".to_string());
    }
    Ok(cli)
}

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("bench failed: {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let cli = parse_args()?;
    let matrix = cli.mode == "all";

    if matrix && cli.warmup_transfers > 0 {
        warm_up_modes(cli.warmup_transfers).await?;
    }
    if cli.warmup_transfers > 0 {
        warm_up_replay(cli.warmup_transfers.min(10_000)).await?;
    }

    let mut environment = EnvironmentInfo::capture();
    environment.db_backend = "sqlite_fallback".to_string();

    let mut result = BenchResult::new(ledger_rs::bench::run_id_now(), environment);

    if matrix {
        let started = Instant::now();
        println!(
            "matrix: {} transfers/cell x {} runs/cell, concurrency {:?} ...",
            cli.transfers, cli.runs, cli.concurrency
        );
        result.measured = run_matrix(cli.transfers, cli.runs, &cli.concurrency)
            .await
            .map_err(|error| format!("matrix run failed: {error}"))?;
        println!(
            "matrix: {} uniform + {} zipfian entries in {:.1}s",
            result.measured.uniform.len(),
            result.measured.zipfian_skew.len(),
            started.elapsed().as_secs_f64()
        );
    }

    let started = Instant::now();
    println!("replay: {REPLAY_TRANSFERS} transfers x {REPLAY_RUNS} cold runs ...");
    let replay = run_replay_benchmark(REPLAY_TRANSFERS, REPLAY_RUNS)
        .await
        .map_err(|error| format!("cold replay benchmark failed: {error}"))?;
    result.measured.wal_replay = serde_json::json!({
        "runs": replay.runs,
        "transfers_per_run": replay.transfers_per_run,
        "commit_ms_per_run": replay.commit_ms_per_run,
        "replay_ms_per_run": replay.replay_ms_per_run,
        "replay_tps": replay.replay_tps,
        "sha256_match": replay.sha256_match,
        "hashes": replay.hashes,
    });
    println!(
        "replay: sha256_match={} in {:.1}s",
        replay.sha256_match,
        started.elapsed().as_secs_f64()
    );

    let scale_note = if matrix {
        format!(
            "Parameters actually run: accounts={CANONICAL_ACCOUNTS}; transfers/cell={}; runs/cell={}; concurrency={:?}; modes A (naive SQLite row-lock baseline), B (single-transfer WAL), C (group-commit WAL, batch configs (1,0)/(64,100)/(256,100)/(1024,1000)); warm-up {} transfers/mode discarded first. The BENCHMARKS.md §2 full-scale matrix (100,000 transfers/cell) is a long-running job suited to CI (Step 8) and was NOT run here.",
            cli.transfers, cli.runs, cli.concurrency, cli.warmup_transfers
        )
    } else {
        let warmup = cli.warmup_transfers;
        format!(
            "Parameters actually run: cold crash-replay only — {REPLAY_TRANSFERS} transfers x {REPLAY_RUNS} runs; warm-up {warmup} transfers discarded first."
        )
    };

    write_results(&cli.out, &result)
        .map_err(|error| format!("writing {}: {error}", cli.out.display()))?;
    let report_text = render_report(&result, &scale_note);
    write_report(&cli.report, &report_text)
        .map_err(|error| format!("writing {}: {error}", cli.report.display()))?;
    println!(
        "artifacts: {} (schema round-trip verified) + {}",
        cli.out.display(),
        cli.report.display()
    );
    Ok(())
}
