//! Benchmark statistics: per-run percentiles and multi-run aggregation.
//!
//! Everything here is **floating-point statistics about measured
//! wall-clock behavior** (`f64`): throughput and tail latencies. These
//! numbers never feed ledger arithmetic — the ledger stays integer-only
//! (see the crate-level docs in `lib.rs`); `bench` only *observes* it.

use std::time::Duration;

/// A percentile request could not be answered because no sample exists.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StatsError {
    /// Percentiles require at least one sample; an empty run has no tail
    /// latency to report.
    #[error("percentiles require at least one latency sample (empty run has no tail latency)")]
    EmptySamples,
}

/// Summary of a single measured benchmark run.
///
/// All latency and throughput values are milliseconds / transfers per
/// second as `f64` statistics; `count`, `errors`, and `retries` are plain
/// operation counters.
#[derive(Debug, Clone, PartialEq)]
pub struct StatsSummary {
    /// Number of recorded observations (one per attempted transfer).
    pub count: u64,
    /// Throughput: `count` divided by the measured wall-clock seconds.
    pub tps: f64,
    /// Median per-transfer latency in milliseconds (50th percentile).
    pub p50_ms: f64,
    /// 95th percentile latency in milliseconds.
    pub p95_ms: f64,
    /// 99th percentile latency in milliseconds.
    pub p99_ms: f64,
    /// Failed transfers (rejected by the engine, e.g. overdrafts).
    pub errors: u64,
    /// Retried transfers (idempotent replays or group-commit retries).
    pub retries: u64,
}

impl StatsSummary {
    /// Summarizes one run from per-transfer latencies (milliseconds, any
    /// order), the measured wall-clock `elapsed`, and the error/retry
    /// counters.
    ///
    /// Documented conventions:
    /// * percentiles interpolate linearly between closest ranks
    ///   (numpy `linear` semantics): `p50` of `1..=100` is `50.5`, and a
    ///   single sample answers every percentile with itself;
    /// * a zero-length sample set is [`StatsError::EmptySamples`] — an
    ///   empty run has no tail latency to report, and callers must handle
    ///   it instead of reading fabricated zeros;
    /// * a zero `elapsed` yields `tps == 0.0` (no division by zero, no
    ///   NaN ever enters the results file).
    pub fn from_latencies(
        latencies_ms: &[f64],
        elapsed: Duration,
        errors: u64,
        retries: u64,
    ) -> Result<Self, StatsError> {
        if latencies_ms.is_empty() {
            return Err(StatsError::EmptySamples);
        }
        let seconds = elapsed.as_secs_f64();
        // A zero/negative elapsed would divide by zero: report 0.0 TPS
        // instead of poisoning the results file with NaN/Inf.
        let tps = if seconds > 0.0 {
            latencies_ms.len() as f64 / seconds
        } else {
            0.0
        };
        Ok(StatsSummary {
            count: latencies_ms.len() as u64,
            tps,
            p50_ms: percentile(latencies_ms, 50.0)?,
            p95_ms: percentile(latencies_ms, 95.0)?,
            p99_ms: percentile(latencies_ms, 99.0)?,
            errors,
            retries,
        })
    }
}

/// Linear-interpolation percentile of `samples` (unsorted input allowed).
///
/// `p` is a percentage in `0.0..=100.0` and is clamped at both ends. The
/// index is `(n - 1) * p / 100` over the ascending samples, so the result
/// interpolates between the two closest ranks — this is what makes `p50`
/// the true median: `p50` of `1..=100` is `50.5`, `p99` of a single sample
/// is that sample, and `p0`/`p100` are the min/max.
///
/// [`StatsError::EmptySamples`] when there is nothing to rank.
pub fn percentile(samples: &[f64], p: f64) -> Result<f64, StatsError> {
    if samples.is_empty() {
        return Err(StatsError::EmptySamples);
    }
    // `total_cmp` gives a total order even in the presence of NaN (sorted
    // last), so the sort never panics the way `partial_cmp().unwrap()` would.
    let mut sorted = samples.to_vec();
    sorted.sort_unstable_by(|a, b| a.total_cmp(b));
    Ok(percentile_sorted(&sorted, p))
}

/// Percentile of an ascending, non-empty slice (see [`percentile`] for the
/// index convention).
fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.len() == 1 {
        return sorted[0];
    }
    let p = p.clamp(0.0, 100.0);
    let rank = (sorted.len() - 1) as f64 * (p / 100.0);
    let lower = rank.floor() as usize;
    let upper = rank.ceil() as usize;
    let fraction = rank - lower as f64;
    sorted[lower] + (sorted[upper] - sorted[lower]) * fraction
}

/// Aggregation of the repeated measured runs of one benchmark cell
/// (the plan runs every cell 3 times and reports mean/median/stdev/best).
#[derive(Debug, Clone, PartialEq)]
pub struct RunsSummary {
    /// Number of measured runs aggregated.
    pub runs: usize,
    /// Arithmetic mean of the per-run TPS values.
    pub mean_tps: f64,
    /// Median of the per-run TPS values (same interpolation convention as
    /// [`percentile`]).
    pub median_tps: f64,
    /// Population standard deviation of the per-run TPS values (divide by
    /// `runs`, not `runs - 1`).
    pub stdev_tps: f64,
    /// Best (maximum) per-run TPS.
    pub best_tps: f64,
    /// The individual run summaries, in measured order.
    pub samples: Vec<StatsSummary>,
}

impl RunsSummary {
    /// Aggregates per-run TPS summaries.
    ///
    /// An empty input is defined as all zeros with `runs == 0` — a cell
    /// with no measured runs has nothing to report, and an error here would
    /// only complicate callers that legitimately aggregate zero runs.
    pub fn from_samples(samples: Vec<StatsSummary>) -> Self {
        if samples.is_empty() {
            return RunsSummary {
                runs: 0,
                mean_tps: 0.0,
                median_tps: 0.0,
                stdev_tps: 0.0,
                best_tps: 0.0,
                samples,
            };
        }
        let tps: Vec<f64> = samples.iter().map(|run| run.tps).collect();
        let runs = tps.len();
        let mean_tps = tps.iter().sum::<f64>() / runs as f64;
        let mut ascending = tps.clone();
        ascending.sort_unstable_by(|a, b| a.total_cmp(b));
        let median_tps = percentile_sorted(&ascending, 50.0);
        // Population stdev (divide by `runs`): the three runs per cell are
        // the whole population of that cell's measurements, not a sample.
        let variance = tps
            .iter()
            .map(|tps| (tps - mean_tps) * (tps - mean_tps))
            .sum::<f64>()
            / runs as f64;
        RunsSummary {
            runs,
            mean_tps,
            median_tps,
            stdev_tps: variance.sqrt(),
            best_tps: tps.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            samples,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Asserts two f64 values agree within 1e-9 (statistics are f64; exact
    /// equality would be brittle for interpolation results).
    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    fn sample(tps: f64) -> StatsSummary {
        StatsSummary {
            count: 100,
            tps,
            p50_ms: 1.0,
            p95_ms: 2.0,
            p99_ms: 3.0,
            errors: 0,
            retries: 0,
        }
    }

    #[test]
    fn p50_of_one_to_one_hundred_is_the_interpolated_median() {
        let samples: Vec<f64> = (1..=100).map(|value| value as f64).collect();
        assert_close(percentile(&samples, 50.0).expect("non-empty"), 50.5);
        assert_close(percentile(&samples, 95.0).expect("non-empty"), 95.05);
        assert_close(percentile(&samples, 99.0).expect("non-empty"), 99.01);
    }

    #[test]
    fn a_single_sample_answers_every_percentile_with_itself() {
        let samples = [7.5];
        for p in [0.0, 25.0, 50.0, 95.0, 99.0, 100.0] {
            assert_close(percentile(&samples, p).expect("non-empty"), 7.5);
        }
    }

    #[test]
    fn percentile_of_an_empty_run_is_an_error() {
        assert_eq!(percentile(&[], 50.0), Err(StatsError::EmptySamples));
        assert!(StatsSummary::from_latencies(&[], Duration::from_secs(1), 0, 0).is_err());
    }

    #[test]
    fn percentile_sorts_unsorted_input() {
        let samples = [9.0, 1.0, 5.0];
        assert_close(percentile(&samples, 50.0).expect("non-empty"), 5.0);
    }

    #[test]
    fn percentile_clamps_at_the_extremes() {
        let samples = [4.0, 1.0, 3.0, 2.0];
        assert_close(percentile(&samples, -5.0).expect("non-empty"), 1.0);
        assert_close(percentile(&samples, 500.0).expect("non-empty"), 4.0);
    }

    #[test]
    fn summary_computes_tps_and_tail_latencies() {
        let latencies: Vec<f64> = (1..=100).map(|value| value as f64).collect();
        let summary = StatsSummary::from_latencies(&latencies, Duration::from_secs(2), 1, 2)
            .expect("non-empty");
        assert_eq!(summary.count, 100);
        assert_close(summary.tps, 50.0);
        assert_eq!(summary.errors, 1);
        assert_eq!(summary.retries, 2);
        assert_close(summary.p50_ms, 50.5);
        assert_close(summary.p95_ms, 95.05);
        assert_close(summary.p99_ms, 99.01);
    }

    #[test]
    fn zero_elapsed_reports_zero_tps_without_nan() {
        let summary =
            StatsSummary::from_latencies(&[1.0, 2.0], Duration::ZERO, 0, 0).expect("non-empty");
        assert_eq!(summary.tps, 0.0);
        assert!(summary.tps.is_finite());
    }

    #[test]
    fn runs_summary_aggregates_mean_median_stdev_and_best() {
        let summary = RunsSummary::from_samples(vec![sample(10.0), sample(20.0), sample(30.0)]);
        assert_eq!(summary.runs, 3);
        assert_eq!(summary.samples.len(), 3);
        assert_close(summary.mean_tps, 20.0);
        assert_close(summary.median_tps, 20.0);
        assert_close(summary.stdev_tps, (200.0f64 / 3.0).sqrt());
        assert_close(summary.best_tps, 30.0);
    }

    #[test]
    fn runs_summary_of_no_runs_is_all_zeros() {
        let summary = RunsSummary::from_samples(Vec::new());
        assert_eq!(summary.runs, 0);
        assert_eq!(summary.mean_tps, 0.0);
        assert_eq!(summary.median_tps, 0.0);
        assert_eq!(summary.stdev_tps, 0.0);
        assert_eq!(summary.best_tps, 0.0);
        assert!(summary.samples.is_empty());
    }
}
