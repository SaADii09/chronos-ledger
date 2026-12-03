//! Integration tests: deterministic randomized properties and concurrency
//! stress for the in-memory ledger engine (`ledger_rs::engine`).
//!
//! Every test is fully deterministic: randomness comes from a seeded
//! SplitMix64 PRNG, and the funding bounds guarantee no unexpected transfer
//! failures during the stress runs.

use std::collections::HashSet;
use std::sync::{Arc, Barrier};
use std::thread;

use ledger_rs::domain::{Account, AccountKind, Currency, LedgerError, TransferRequest};
use ledger_rs::engine::LedgerEngine;

/// Deterministic SplitMix64 PRNG (no external rand dependency).
struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next_u64() % bound
    }
}

fn usd_account(id: &str, kind: AccountKind, balance: i64) -> Account {
    Account {
        account_id: id.to_string(),
        currency: Currency::Usd,
        kind,
        balance_minor: balance,
        version: 0,
    }
}

fn user_ids(count: usize) -> Vec<String> {
    (0..count)
        .map(|idx| format!("acct-user-{idx:02}"))
        .collect()
}

/// 10,000 randomized concurrent transfers across 8 std threads. Every account
/// starts funded such that the initial global sum is exactly zero and the
/// worst-case drain (all 10,000 transfers debiting one user at max amount)
/// still leaves every debit funded. Final checked `net_sum_minor()` must be 0.
#[test]
fn ten_thousand_concurrent_transfers_preserve_global_invariant() {
    const WORKERS: usize = 8;
    const TRANSFERS_PER_WORKER: usize = 1_250; // 8 * 1_250 = 10_000
    const TOTAL_TRANSFERS: usize = WORKERS * TRANSFERS_PER_WORKER;
    const START_BALANCE: i64 = 100_000_000;
    const MAX_AMOUNT: i64 = 1_000; // worst-case drain 10_000 * 1_000 < START_BALANCE

    let engine = Arc::new(LedgerEngine::new());
    let users = user_ids(WORKERS);

    for id in &users {
        engine
            .create_account(usd_account(id, AccountKind::User, START_BALANCE))
            .unwrap();
    }
    // Offsetting issuance float keeps the initial global sum at exactly zero.
    let float_total = (WORKERS as i64) * START_BALANCE;
    engine
        .create_account(usd_account(
            "acct-issuance-float",
            AccountKind::Issuance,
            -float_total,
        ))
        .unwrap();
    assert_eq!(engine.net_sum_minor().unwrap(), 0);

    let handles: Vec<_> =
        (0..WORKERS)
            .map(|worker| {
                let engine = Arc::clone(&engine);
                let users = users.clone();
                thread::spawn(move || {
                    let mut rng = SplitMix64(0x5EED_0000_0000_0000 ^ (worker as u64));
                    let mut sequences = Vec::with_capacity(TRANSFERS_PER_WORKER);
                    let mut moved = 0i64;
                    for step in 0..TRANSFERS_PER_WORKER {
                        let debit_idx = rng.below(users.len() as u64) as usize;
                        let mut credit_idx = rng.below(users.len() as u64) as usize;
                        if credit_idx == debit_idx {
                            credit_idx = (credit_idx + 1) % users.len();
                        }
                        let amount = 1 + rng.below(MAX_AMOUNT as u64) as i64;
                        let key = format!("stress-{worker:02}-{step:05}");
                        let request = TransferRequest {
                            debit_account_id: users[debit_idx].clone(),
                            credit_account_id: users[credit_idx].clone(),
                            amount_minor: amount,
                            currency: Currency::Usd,
                        };
                        let receipt = engine.execute_transfer(&key, request).unwrap_or_else(|err| {
                        panic!("worker {worker} step {step} transfer failed unexpectedly: {err:?}")
                    });
                        assert!(!receipt.idempotent_replay, "stress keys must be unique");
                        sequences.push(receipt.sequence);
                        moved += amount;
                    }
                    assert!(moved > 0, "worker {worker} must move funds");
                    sequences
                })
            })
            .collect();

    let per_worker: Vec<Vec<u64>> = handles
        .into_iter()
        .map(|handle| handle.join().expect("stress worker thread"))
        .collect();

    // Sequence integrity: exactly the numbers 1..=10_000, no duplicates or gaps.
    let mut all_sequences: Vec<u64> = per_worker.into_iter().flatten().collect();
    all_sequences.sort_unstable();
    let expected: Vec<u64> = (1..=(TOTAL_TRANSFERS as u64)).collect();
    assert_eq!(
        all_sequences, expected,
        "sequences must be gap-free 1..=10_000"
    );

    // Final conservation: checked i128 sum and direct snapshot sum both zero.
    assert_eq!(engine.net_sum_minor().unwrap(), 0);
    assert!(engine.invariant_ok().unwrap());
    let snapshot = engine.accounts();
    assert_eq!(snapshot.len(), WORKERS + 1);
    let direct_sum: i128 = snapshot.iter().map(|a| i128::from(a.balance_minor)).sum();
    assert_eq!(direct_sum, 0);
}

/// 400 concurrent debits and 400 concurrent credits hammering the same two
/// accounts. Exact final balances and versions prove no update was lost.
#[test]
fn concurrent_same_account_transfers_never_lose_updates() {
    const WORKERS: usize = 8;
    const TRANSFERS_PER_WORKER: usize = 50;
    const AMOUNT: i64 = 100;
    const TOTAL: i64 = (WORKERS * TRANSFERS_PER_WORKER) as i64 * AMOUNT; // 40_000
    const EXPECTED_VERSION: u64 = (WORKERS * TRANSFERS_PER_WORKER) as u64;

    let engine = Arc::new(LedgerEngine::new());
    engine
        .create_account(usd_account("acct-hot", AccountKind::User, TOTAL))
        .unwrap();
    engine
        .create_account(usd_account("acct-sink", AccountKind::User, 0))
        .unwrap();
    engine
        .create_account(usd_account("acct-issuance", AccountKind::Issuance, -TOTAL))
        .unwrap();
    assert_eq!(engine.net_sum_minor().unwrap(), 0);

    let handles: Vec<_> = (0..WORKERS)
        .map(|worker| {
            let engine = Arc::clone(&engine);
            thread::spawn(move || {
                for step in 0..TRANSFERS_PER_WORKER {
                    let key = format!("hot-{worker:02}-{step:03}");
                    let request = TransferRequest {
                        debit_account_id: "acct-hot".to_string(),
                        credit_account_id: "acct-sink".to_string(),
                        amount_minor: AMOUNT,
                        currency: Currency::Usd,
                    };
                    let receipt = engine
                        .execute_transfer(&key, request)
                        .expect("contended transfer must succeed");
                    assert!(!receipt.idempotent_replay);
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().expect("contention worker thread");
    }

    let hot = engine.account("acct-hot").unwrap();
    let sink = engine.account("acct-sink").unwrap();
    assert_eq!(
        hot.balance_minor, 0,
        "hot account drained exactly once per transfer"
    );
    assert_eq!(
        sink.balance_minor, TOTAL,
        "sink credited exactly once per transfer"
    );
    assert_eq!(hot.version, EXPECTED_VERSION, "no lost debit updates");
    assert_eq!(sink.version, EXPECTED_VERSION, "no lost credit updates");
    assert_eq!(engine.net_sum_minor().unwrap(), 0);
    assert!(engine.invariant_ok().unwrap());
}

/// Eight threads race the same idempotency key with the same payload behind a
/// barrier. Exactly one commit applies; every caller observes the original
/// receipt; the balance changes exactly once (no double debit).
#[test]
fn concurrent_replays_of_same_key_apply_exactly_once() {
    const RACING_THREADS: usize = 8;

    let engine = Arc::new(LedgerEngine::new());
    engine
        .create_account(usd_account("acct-issuer", AccountKind::Issuance, 0))
        .unwrap();
    engine
        .create_account(usd_account("acct-user", AccountKind::User, 0))
        .unwrap();
    assert_eq!(engine.net_sum_minor().unwrap(), 0);

    let barrier = Arc::new(Barrier::new(RACING_THREADS));
    let handles: Vec<_> = (0..RACING_THREADS)
        .map(|_| {
            let engine = Arc::clone(&engine);
            let barrier = Arc::clone(&barrier);
            let request = TransferRequest {
                debit_account_id: "acct-issuer".to_string(),
                credit_account_id: "acct-user".to_string(),
                amount_minor: 5_000,
                currency: Currency::Usd,
            };
            thread::spawn(move || {
                barrier.wait();
                engine
                    .execute_transfer("race-key-0001", request)
                    .expect("racing replay must succeed")
            })
        })
        .collect();

    let receipts: Vec<_> = handles
        .into_iter()
        .map(|handle| handle.join().expect("racing thread"))
        .collect();

    let transfer_ids: HashSet<&str> = receipts.iter().map(|r| r.transfer_id.as_str()).collect();
    assert_eq!(
        transfer_ids.len(),
        1,
        "all racing callers observe one transfer id"
    );
    let sequences: HashSet<u64> = receipts.iter().map(|r| r.sequence).collect();
    assert_eq!(
        sequences.len(),
        1,
        "all racing callers observe one sequence"
    );
    assert_eq!(
        receipts.iter().filter(|r| !r.idempotent_replay).count(),
        1,
        "exactly one original commit among racing replays"
    );

    // The money moved exactly once.
    assert_eq!(engine.account("acct-user").unwrap().balance_minor, 5_000);
    assert_eq!(engine.account("acct-issuer").unwrap().balance_minor, -5_000);
    assert_eq!(engine.net_sum_minor().unwrap(), 0);
    assert!(engine.invariant_ok().unwrap());
}

/// Deterministic single-threaded randomized property: 2,000 mixed valid and
/// invalid transfers. The invariant must hold after every commit, and rejected
/// transfers must leave state completely untouched.
#[test]
fn randomized_valid_and_invalid_transfers_keep_invariant() {
    let engine = LedgerEngine::new();
    engine
        .create_account(usd_account("acct-issuer", AccountKind::Issuance, 0))
        .unwrap();
    let users = vec![
        "acct-alice".to_string(),
        "acct-bob".to_string(),
        "acct-carol".to_string(),
    ];
    for id in &users {
        engine
            .create_account(usd_account(id, AccountKind::User, 1_000))
            .unwrap();
    }
    engine
        .create_account(usd_account(
            "acct-issuance-float",
            AccountKind::Issuance,
            -3_000,
        ))
        .unwrap();
    assert_eq!(engine.net_sum_minor().unwrap(), 0);

    let mut rng = SplitMix64(0xC0FF_EE42);
    let mut applied = 0u64;
    for step in 0..2_000u64 {
        let pick = rng.below(users.len() as u64) as usize;
        let mut other = rng.below(users.len() as u64) as usize;
        if other == pick {
            other = (other + 1) % users.len();
        }
        let amount = 1 + rng.below(2_000) as i64;
        let debit_id = if rng.below(4) == 0 {
            "acct-issuer".to_string()
        } else {
            users[pick].clone()
        };
        let credit_id = users[other].clone();
        let key = format!("prop-{step:06}");
        let request = TransferRequest {
            debit_account_id: debit_id.clone(),
            credit_account_id: credit_id,
            amount_minor: amount,
            currency: Currency::Usd,
        };
        let before = engine
            .account(&debit_id)
            .map(|a| (a.balance_minor, a.version));

        match engine.execute_transfer(&key, request) {
            Ok(receipt) => {
                assert!(!receipt.idempotent_replay);
                applied += 1;
                assert!(
                    engine.invariant_ok().unwrap(),
                    "global sum broke after step {step}"
                );
            }
            Err(LedgerError::InsufficientFunds) => {
                let after = engine
                    .account(&debit_id)
                    .map(|a| (a.balance_minor, a.version));
                assert_eq!(
                    before, after,
                    "rejected transfer mutated the debit account at step {step}"
                );
            }
            Err(error) => panic!("unexpected error at step {step}: {error}"),
        }
    }
    assert!(
        applied > 0,
        "property run must exercise successful transfers"
    );
    assert_eq!(engine.net_sum_minor().unwrap(), 0);
    assert!(engine.invariant_ok().unwrap());
}

/// The engine must be shareable across threads (`Arc<LedgerEngine>` compiles
/// and is exercised by the stress tests above).
#[test]
fn ledger_engine_is_sync_and_shareable_across_threads() {
    fn assert_send_sync<T: Send + Sync>(_: &T) {}
    let engine = LedgerEngine::new();
    assert_send_sync(&engine);
    let shared = Arc::new(engine);
    let handle = thread::spawn(move || shared.invariant_ok().unwrap());
    assert!(handle.join().unwrap());
}
