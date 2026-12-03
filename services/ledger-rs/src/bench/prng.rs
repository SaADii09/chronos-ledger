//! Deterministic, integer-only pseudo-random number generation for
//! benchmark workloads.
//!
//! [`BenchRng`] implements SplitMix64: no floating point anywhere, no
//! external crate, and bit-for-bit reproducible from a `u64` seed — a
//! benchmark cell can be replayed exactly (same account sequence, same
//! draw order), which is what makes runs comparable and CI-stable.
//!
//! The generator only drives *workload selection* (which accounts a
//! transfer touches); it never influences a measured latency, so it cannot
//! bias any reported number.

/// Deterministic PRNG over the full `u64` range (SplitMix64).
///
/// [`BenchRng::from_seed`] seeds the state; [`BenchRng::next_u64`] advances
/// it and finalizes the output with the SplitMix64 mix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BenchRng {
    state: u64,
}

impl BenchRng {
    /// SplitMix64 gamma: the odd constant `2^64 / phi`, rounded.
    const GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
    /// First mixing multiplier (odd, 64-bit).
    const MIX_1: u64 = 0xBF58_476D_1CE4_E5B9;
    /// Second mixing multiplier (odd, 64-bit).
    const MIX_2: u64 = 0x94D0_49BB_1331_11EB;

    /// Creates a generator seeded with `seed`. Identical seeds replay
    /// identical sequences; distinct seeds diverge from the first draw.
    pub fn from_seed(seed: u64) -> Self {
        BenchRng { state: seed }
    }

    /// Advances the state and returns the next 64-bit output: the classic
    /// SplitMix64 step (state += gamma, then two xorshift-multiply mixes).
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(Self::GAMMA);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(Self::MIX_1);
        z = (z ^ (z >> 27)).wrapping_mul(Self::MIX_2);
        z ^ (z >> 31)
    }

    /// Draws a uniform index in `0..max`.
    ///
    /// `max == 0` returns `0`: an empty range has no valid index, and
    /// panicking on it would crash an otherwise healthy benchmark run
    /// (documented convention; workload callers pass non-zero ranges).
    ///
    /// Modulo bias is at most `max / 2^64` — irrelevant for workload
    /// selection at benchmark scale.
    pub fn next_usize(&mut self, max: usize) -> usize {
        if max == 0 {
            return 0;
        }
        (self.next_u64() % max as u64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_replays_an_identical_sequence() {
        let mut first = BenchRng::from_seed(42);
        let mut second = BenchRng::from_seed(42);
        for _ in 0..128 {
            assert_eq!(first.next_u64(), second.next_u64());
        }
    }

    #[test]
    fn different_seeds_produce_different_sequences() {
        let mut first = BenchRng::from_seed(1);
        let mut second = BenchRng::from_seed(2);
        let first_sequence: Vec<u64> = (0..128).map(|_| first.next_u64()).collect();
        let second_sequence: Vec<u64> = (0..128).map(|_| second.next_u64()).collect();
        assert_ne!(first_sequence, second_sequence);
    }

    #[test]
    fn next_usize_is_always_below_max() {
        let mut rng = BenchRng::from_seed(0xDEAD_BEEF);
        for max in [1usize, 2, 3, 7, 64, 1000, 10_000, usize::MAX] {
            for _ in 0..1_000 {
                assert!(rng.next_usize(max) < max, "draw exceeded max {max}");
            }
        }
    }

    #[test]
    fn next_usize_of_an_empty_range_is_the_documented_zero() {
        let mut rng = BenchRng::from_seed(7);
        assert_eq!(rng.next_usize(0), 0);
    }

    #[test]
    fn draws_are_not_degenerate() {
        // Deterministic seed → deterministic outcome (never flaky): every
        // tenth of the range receives a plausible share of 100k draws, which
        // a constant/identity generator cannot achieve.
        let mut rng = BenchRng::from_seed(0x5EED_1234);
        let mut buckets = [0usize; 10];
        for _ in 0..100_000 {
            let bucket = rng.next_usize(10_000) / 1_000;
            buckets[bucket] += 1;
        }
        for (index, hits) in buckets.iter().enumerate() {
            assert!(
                *hits > 2_000,
                "bucket {index} drew only {hits}/100000 — distribution is degenerate"
            );
        }
    }
}
