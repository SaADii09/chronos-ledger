//! Crash-replay integration suite: the full durability round trip of the
//! Step-3 write-ahead log.
//!
//! These tests drive the real public stack end to end —
//! [`WalWriter`]/[`ledger_rs::wal::replay_wal`], the engine's
//! `commit_transfer_with_wal` / `apply_for_replay` hooks, and the
//! `Settings`-based group-commit knobs — against temporary WAL files only.
//!
//! Covered scenarios:
//! - 5,000 committed transfers with a corrupted trailing frame: replay must
//!   recover every committed record, stop exactly at the corruption, and
//!   rebuild a state whose canonical SHA-256 hash equals the live hash.
//! - A clean-EOF log: full replay with no truncation reported.
//! - A partial (torn) frame at EOF: header-cut and payload-cut variants are
//!   discarded on replay, never "recovered".
//! - Group commit under concurrent appends: order preserved on disk and each
//!   committer answered with its own distinct sequence — never a coalesced
//!   batch's whole sequence vector.
//!
//! All arithmetic is integer minor units; no floating point is used anywhere.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

use tempfile::tempdir;

use ledger_rs::config::{DbMode, Settings};
use ledger_rs::domain::{Account, AccountKind, Currency, TransferRequest};
use ledger_rs::engine::LedgerEngine;
use ledger_rs::wal::{
    compute_state_hash, replay_wal, WalFrame, WalFramePayload, WalWriter, FRAME_HEADER_LEN,
};

// ---- fixtures -----------------------------------------------------------

/// Number of funded user accounts in every scenario.
const USER_COUNT: usize = 8;
/// Opening balance of every user account, in minor units.
const USER_FUNDING: i64 = 1_000_000;

fn user_account(index: usize) -> Account {
    Account {
        account_id: acct_id(index),
        currency: Currency::Usd,
        kind: AccountKind::User,
        balance_minor: USER_FUNDING,
        version: 0,
    }
}

fn acct_id(index: usize) -> String {
    format!("acct-user-{index:02}")
}

/// Seeds an engine whose global sum is exactly zero: `USER_COUNT` funded
/// users plus one issuance account carrying the offsetting negative float.
fn seed_engine() -> LedgerEngine {
    let engine = LedgerEngine::new();
    for index in 0..USER_COUNT {
        engine.create_account(user_account(index)).unwrap();
    }
    engine
        .create_account(Account {
            account_id: "acct-issuance-float".to_string(),
            currency: Currency::Usd,
            kind: AccountKind::Issuance,
            balance_minor: -(USER_COUNT as i64) * USER_FUNDING,
            version: 0,
        })
        .unwrap();
    engine
}

/// Settings mirroring the documented `config.rs` defaults, pointed at a
/// temporary WAL path. `batch_max` / `window_us` are parameterized so the
/// 5,000-transfer test can use a wide group-commit window (true 256-frame
/// coalesced batches) while the smaller scenarios use tight knobs.
fn settings(wal_path: &Path, batch_max: usize, window_us: u64) -> Settings {
    Settings {
        db_mode: DbMode::Auto,
        database_url: None,
        redis_url: None,
        wal_path: wal_path.to_path_buf(),
        ledger_port: 8080,
        enable_bench: false,
        wal_batch_max: batch_max,
        wal_batch_window_us: window_us,
    }
}

/// Idempotency key for transfer `index` (16 chars, within the engine's
/// 8..=128 limit, unique per index).
fn key(index: usize) -> String {
    format!("crash5k-{index:08}")
}

/// Deterministic transfer plan for `index`: round-robin user pairs with a
/// small varying amount. Worst-case drain per user stays far below
/// `USER_FUNDING`, so every commit is guaranteed to be funded.
fn transfer_targets(index: usize) -> (usize, usize, i64) {
    let debit = index % USER_COUNT;
    let credit = (index + 1) % USER_COUNT;
    let amount = 100 + (index % 5) as i64;
    (debit, credit, amount)
}

/// Analytic oracle: the balance of every user account after `count`
/// deterministic transfers of [`transfer_targets`], starting each user at
/// `USER_FUNDING`. Integer-only.
fn expected_balances(count: usize) -> Vec<i64> {
    let mut balances = vec![USER_FUNDING; USER_COUNT];
    for index in 0..count {
        let (debit, credit, amount) = transfer_targets(index);
        balances[debit] -= amount;
        balances[credit] += amount;
    }
    balances
}

fn frame_payload(key: &str, debit: &str, credit: &str, amount: i64) -> WalFramePayload {
    WalFramePayload {
        idempotency_key: key.to_string(),
        debit_account_id: debit.to_string(),
        credit_account_id: credit.to_string(),
        amount_minor: amount,
        currency: Currency::Usd,
        metadata: None,
    }
}

/// Encodes `payload` as a complete on-disk frame for `seq`.
fn encoded_frame(seq: u64, payload: &WalFramePayload) -> Vec<u8> {
    let bytes = serde_json::to_vec(payload).expect("frame payload serializes");
    WalFrame::new(seq, bytes).encode()
}

/// Appends raw bytes to the WAL file (or creates it).
fn write_bytes(path: &Path, bytes: &[u8]) {
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .expect("wal file opens for append");
    file.write_all(bytes).expect("wal bytes written");
}

/// Parses every frame of a **clean** log (no corruption): returns
/// `(seq, payload)` in file order. Panics on trailing garbage so tests
/// notice unexpected bytes.
fn read_frames(path: &Path) -> Vec<(u64, WalFramePayload)> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .expect("wal opens for reading")
        .read_to_end(&mut bytes)
        .expect("wal read");
    let mut frames = Vec::new();
    let mut offset = 0usize;
    while offset + FRAME_HEADER_LEN <= bytes.len() {
        let seq = u64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("8-byte slice"));
        let payload_len = u32::from_le_bytes(
            bytes[offset + 12..offset + 16]
                .try_into()
                .expect("4-byte slice"),
        );
        let payload_start = offset + FRAME_HEADER_LEN;
        let payload_end = payload_start + payload_len as usize;
        assert!(payload_end <= bytes.len(), "frame payload out of bounds");
        let payload: WalFramePayload =
            serde_json::from_slice(&bytes[payload_start..payload_end]).expect("frame decodes");
        frames.push((seq, payload));
        offset = payload_end;
    }
    assert_eq!(offset, bytes.len(), "unexpected trailing bytes in log");
    frames
}

// ---- required crash-replay tests ----------------------------------------

/// The flagship scenario: 5,000 transfers committed through the WAL writer,
/// a corrupted trailing frame appended afterwards, then a full replay into a
/// fresh engine. Every committed record must be recovered; the shadow state
/// hash must equal the live hash exactly.
#[tokio::test]
async fn crash_replay_5000_transfers_corrupt_trailing_bytes() {
    const TRANSFERS: usize = 5_000;

    let dir = tempdir().unwrap();
    let wal_path = dir.path().join("crash-5k.wal");

    // Group-commit defaults (256 frames per synced batch) with a wide window
    // so the sequential appends genuinely coalesce into full batches.
    let settings = settings(&wal_path, 256, 30_000_000);
    let writer = WalWriter::open_from_settings(&wal_path, &settings).unwrap();
    let engine = seed_engine();

    let mut spot_ids: Vec<(usize, String)> = Vec::new();
    let mut last_sequence = 0u64;
    for index in 0..TRANSFERS {
        let (debit, credit, amount) = transfer_targets(index);
        let receipt = engine
            .commit_transfer_with_wal(
                &key(index),
                &acct_id(debit),
                &acct_id(credit),
                amount,
                Currency::Usd,
                None,
                &writer,
            )
            .await
            .unwrap();
        // Each commit is answered with its own record's sequence.
        assert_eq!(receipt.sequence, (index + 1) as u64);
        assert!(!receipt.idempotent_replay);
        if index == 0 || index == TRANSFERS - 1 {
            spot_ids.push((index, receipt.transfer_id.clone()));
        }
        last_sequence = receipt.sequence;
    }
    assert_eq!(last_sequence, TRANSFERS as u64);

    writer.flush().await.unwrap();
    drop(writer);

    // Live state snapshot before the corruption is injected.
    let live_hash = compute_state_hash(&engine.accounts());
    let live_issuance = engine.account("acct-issuance-float").unwrap().balance_minor;
    let log_len = std::fs::metadata(&wal_path).unwrap().len();

    // Append a corrupted trailing frame: a fully written frame whose payload
    // no longer matches its stored CRC (a torn/garbage tail write).
    let (debit, credit, amount) = transfer_targets(TRANSFERS);
    let mut corrupt = encoded_frame(
        TRANSFERS as u64 + 1,
        &frame_payload(&key(TRANSFERS), &acct_id(debit), &acct_id(credit), amount),
    );
    let last = corrupt.len() - 1;
    corrupt[last] ^= 0xAA;
    write_bytes(&wal_path, &corrupt);

    // Replay into a fresh engine seeded with the same opening accounts.
    let fresh = seed_engine();
    let summary = replay_wal(&wal_path, &fresh).unwrap();

    // Recovered sequence equals the committed sequence...
    assert_eq!(summary.recovered_seq, last_sequence);
    // ...and zero committed records were lost.
    assert_eq!(summary.valid_frames, TRANSFERS as u64);
    // Replay stopped exactly at the corrupted frame and left the log alone.
    assert_eq!(summary.truncate_to_offset, Some(log_len));

    // Analytic balance oracle: every user's replayed balance matches the
    // deterministic plan exactly.
    for (index, balance) in expected_balances(TRANSFERS).iter().enumerate() {
        assert_eq!(
            fresh.account(&acct_id(index)).unwrap().balance_minor,
            *balance
        );
    }
    assert_eq!(
        fresh.account("acct-issuance-float").unwrap().balance_minor,
        live_issuance
    );

    // Shadow SHA-256 hash equals the live hash exactly.
    assert_eq!(compute_state_hash(&fresh.accounts()), live_hash);

    // Global conservation invariants hold.
    assert_eq!(fresh.net_sum_minor().unwrap(), 0);
    assert!(fresh.invariant_ok().unwrap());

    // Idempotency state was rebuilt from the log: the first and last
    // committed keys resolve to their original receipts, never new ones.
    for (index, transfer_id) in &spot_ids {
        let (debit, credit, amount) = transfer_targets(*index);
        let replayed = fresh
            .execute_transfer(
                &key(*index),
                TransferRequest {
                    debit_account_id: acct_id(debit),
                    credit_account_id: acct_id(credit),
                    amount_minor: amount,
                    currency: Currency::Usd,
                },
            )
            .unwrap();
        assert!(replayed.idempotent_replay);
        assert_eq!(replayed.sequence, (*index + 1) as u64);
        assert_eq!(&replayed.transfer_id, transfer_id);
    }
}

/// A log with no corruption ends at a clean EOF: replay applies every frame,
/// reports no truncation offset, and rebuilds the exact live state.
#[tokio::test]
async fn crash_replay_clean_eof_no_corruption() {
    const TRANSFERS: usize = 50;

    let dir = tempdir().unwrap();
    let wal_path = dir.path().join("clean-eof.wal");

    let settings = settings(&wal_path, 16, 1_000_000);
    let writer = WalWriter::open_from_settings(&wal_path, &settings).unwrap();
    let engine = seed_engine();
    for index in 0..TRANSFERS {
        let (debit, credit, amount) = transfer_targets(index);
        let receipt = engine
            .commit_transfer_with_wal(
                &key(index),
                &acct_id(debit),
                &acct_id(credit),
                amount,
                Currency::Usd,
                None,
                &writer,
            )
            .await
            .unwrap();
        assert_eq!(receipt.sequence, (index + 1) as u64);
    }
    writer.flush().await.unwrap();
    drop(writer);

    let live_hash = compute_state_hash(&engine.accounts());

    // The clean log parses frame by frame with sequences ascending 1..=N.
    let frames = read_frames(&wal_path);
    assert_eq!(frames.len(), TRANSFERS);
    let seqs: Vec<u64> = frames.iter().map(|(seq, _)| *seq).collect();
    let expected: Vec<u64> = (1..=TRANSFERS as u64).collect();
    assert_eq!(seqs, expected);

    let fresh = seed_engine();
    let summary = replay_wal(&wal_path, &fresh).unwrap();
    assert_eq!(summary.valid_frames, TRANSFERS as u64);
    assert_eq!(summary.recovered_seq, TRANSFERS as u64);
    assert_eq!(
        summary.truncate_to_offset, None,
        "a clean EOF must not report a truncation offset"
    );

    for (index, balance) in expected_balances(TRANSFERS).iter().enumerate() {
        assert_eq!(
            fresh.account(&acct_id(index)).unwrap().balance_minor,
            *balance
        );
    }
    assert_eq!(compute_state_hash(&fresh.accounts()), live_hash);
    assert_eq!(fresh.net_sum_minor().unwrap(), 0);
    assert!(fresh.invariant_ok().unwrap());

    // Replaying the same clean log a second time yields the same summary.
    let again = seed_engine();
    let second = replay_wal(&wal_path, &again).unwrap();
    assert_eq!(second, summary);
}

/// A partial (torn) frame at EOF is never "recovered": replay discards it
/// and reports the byte offset the caller should truncate to, while every
/// valid prefix frame still rebuilds the exact live state.
#[tokio::test]
async fn crash_replay_partial_frame_at_eof() {
    // Case 1: header cut off mid-way.
    {
        const TRANSFERS: usize = 5;
        let dir = tempdir().unwrap();
        let wal_path = dir.path().join("partial-header.wal");

        let writer = WalWriter::open(&wal_path, 4, 1_000_000).unwrap();
        let engine = seed_engine();
        for index in 0..TRANSFERS {
            let (debit, credit, amount) = transfer_targets(index);
            engine
                .commit_transfer_with_wal(
                    &key(index),
                    &acct_id(debit),
                    &acct_id(credit),
                    amount,
                    Currency::Usd,
                    None,
                    &writer,
                )
                .await
                .unwrap();
        }
        writer.flush().await.unwrap();
        drop(writer);

        let live_hash = compute_state_hash(&engine.accounts());
        let log_len = std::fs::metadata(&wal_path).unwrap().len();

        let (debit, credit, amount) = transfer_targets(TRANSFERS);
        let frame = encoded_frame(
            TRANSFERS as u64 + 1,
            &frame_payload(&key(TRANSFERS), &acct_id(debit), &acct_id(credit), amount),
        );
        write_bytes(&wal_path, &frame[..10]);

        let fresh = seed_engine();
        let summary = replay_wal(&wal_path, &fresh).unwrap();
        assert_eq!(summary.valid_frames, TRANSFERS as u64);
        assert_eq!(summary.recovered_seq, TRANSFERS as u64);
        assert_eq!(summary.truncate_to_offset, Some(log_len));
        assert_eq!(compute_state_hash(&fresh.accounts()), live_hash);
        assert!(fresh.invariant_ok().unwrap());
    }

    // Case 2: complete header, payload truncated.
    {
        const TRANSFERS: usize = 5;
        let dir = tempdir().unwrap();
        let wal_path = dir.path().join("partial-payload.wal");

        let writer = WalWriter::open(&wal_path, 4, 1_000_000).unwrap();
        let engine = seed_engine();
        for index in 0..TRANSFERS {
            let (debit, credit, amount) = transfer_targets(index);
            engine
                .commit_transfer_with_wal(
                    &key(index),
                    &acct_id(debit),
                    &acct_id(credit),
                    amount,
                    Currency::Usd,
                    None,
                    &writer,
                )
                .await
                .unwrap();
        }
        writer.flush().await.unwrap();
        drop(writer);

        let log_len = std::fs::metadata(&wal_path).unwrap().len();

        let (debit, credit, amount) = transfer_targets(TRANSFERS);
        let frame = encoded_frame(
            TRANSFERS as u64 + 1,
            &frame_payload(&key(TRANSFERS), &acct_id(debit), &acct_id(credit), amount),
        );
        write_bytes(&wal_path, &frame[..FRAME_HEADER_LEN + 4]);

        // Replay discards the partial frame entirely: nothing was "recovered"
        // from the torn tail, and the valid prefix rebuilt the exact state.
        let fresh = seed_engine();
        let summary = replay_wal(&wal_path, &fresh).unwrap();
        assert_eq!(summary.valid_frames, TRANSFERS as u64);
        assert_eq!(summary.recovered_seq, TRANSFERS as u64);
        assert_eq!(summary.truncate_to_offset, Some(log_len));
        assert_eq!(
            compute_state_hash(&fresh.accounts()),
            compute_state_hash(&engine.accounts())
        );
        assert_eq!(fresh.net_sum_minor().unwrap(), 0);
        assert!(fresh.invariant_ok().unwrap());
    }
}

/// Group commit under concurrent appends: order is preserved on disk and
/// every committer is answered with its own distinct sequence — a coalesced
/// batch must never hand each waiter the whole batch's sequence vector.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn group_commit_batch_preserves_order_and_atomicity() {
    const COMMITS: usize = 64;

    let dir = tempdir().unwrap();
    let wal_path = dir.path().join("group-commit.wal");

    // Small batch_max forces several synced batches; the wide window keeps
    // each batch open long enough for concurrent appends to coalesce.
    let writer = Arc::new(WalWriter::open(&wal_path, 16, 1_000_000_000).unwrap());
    let engine = Arc::new(seed_engine());

    let mut handles = Vec::new();
    for index in 0..COMMITS {
        let engine = Arc::clone(&engine);
        let writer = Arc::clone(&writer);
        handles.push(tokio::spawn(async move {
            let (debit, credit, amount) = transfer_targets(index);
            let receipt = engine
                .commit_transfer_with_wal(
                    &key(index),
                    &acct_id(debit),
                    &acct_id(credit),
                    amount,
                    Currency::Usd,
                    None,
                    &writer,
                )
                .await
                .unwrap();
            (index, receipt)
        }));
    }
    let mut receipts = Vec::new();
    for handle in handles {
        receipts.push(handle.await.unwrap());
    }
    drop(writer);

    // Every commit succeeded and each received a distinct sequence; the
    // sequences form exactly 1..=COMMITS with no duplicates and no gaps.
    let mut sequences: Vec<u64> = receipts
        .iter()
        .map(|(_, receipt)| receipt.sequence)
        .collect();
    sequences.sort_unstable();
    let expected: Vec<u64> = (1..=COMMITS as u64).collect();
    assert_eq!(sequences, expected);
    let transfer_ids: HashSet<String> = receipts
        .iter()
        .map(|(_, receipt)| receipt.transfer_id.clone())
        .collect();
    assert_eq!(transfer_ids.len(), COMMITS);
    assert!(receipts
        .iter()
        .all(|(_, receipt)| !receipt.idempotent_replay));

    // Order preserved on disk: frame sequences ascend 1..=COMMITS in file
    // order, and each key's frame carries exactly the sequence its receipt
    // reported.
    let frames = read_frames(&wal_path);
    assert_eq!(frames.len(), COMMITS);
    let seqs: Vec<u64> = frames.iter().map(|(seq, _)| *seq).collect();
    assert_eq!(seqs, expected);
    for (index, receipt) in &receipts {
        let wanted = key(*index);
        let (frame_seq, _) = frames
            .iter()
            .find(|(_, frame)| frame.idempotency_key == wanted)
            .unwrap_or_else(|| panic!("log is missing the frame for key {wanted}"));
        assert_eq!(*frame_seq, receipt.sequence);
    }

    // Atomic commit: replaying the log rebuilds the exact live state.
    let live_hash = compute_state_hash(&engine.accounts());
    let fresh = seed_engine();
    let summary = replay_wal(&wal_path, &fresh).unwrap();
    assert_eq!(summary.valid_frames, COMMITS as u64);
    assert_eq!(summary.recovered_seq, COMMITS as u64);
    assert_eq!(summary.truncate_to_offset, None);
    assert_eq!(compute_state_hash(&fresh.accounts()), live_hash);
    assert_eq!(fresh.net_sum_minor().unwrap(), 0);
    assert!(fresh.invariant_ok().unwrap());
}
