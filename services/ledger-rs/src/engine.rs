//! Deterministic in-memory ledger engine.
//!
//! All state transitions happen under a single [`std::sync::Mutex`], so every
//! transfer is atomic: both legs (debit negative, credit positive) commit
//! together or not at all, and account versions increment under the same lock.
//! Money never enters or leaves the system through a transfer, so the checked
//! `i128` global balance sum must always remain exactly zero.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use sha2::{Digest, Sha256};
use tokio::sync::Mutex as AsyncMutex;

use crate::domain::{
    payload_hash, Account, AccountId, Currency, LedgerError, TransferReceipt, TransferRequest,
};
use crate::wal::{WalFramePayload, WalWriter};

/// Minimum accepted idempotency key length (characters).
pub const IDEMPOTENCY_KEY_MIN_CHARS: usize = 8;
/// Maximum accepted idempotency key length (characters).
pub const IDEMPOTENCY_KEY_MAX_CHARS: usize = 128;

/// Stored idempotency cache entry: payload hash plus the original receipt.
#[derive(Debug, Clone)]
struct IdempotencyRecord {
    payload_hash: [u8; 32],
    receipt: TransferReceipt,
}

/// All mutable ledger state; guarded by the engine mutex.
#[derive(Debug, Default)]
struct EngineState {
    /// BTreeMap keeps accounts deterministically sorted by `account_id`.
    accounts: BTreeMap<AccountId, Account>,
    idempotency: BTreeMap<String, IdempotencyRecord>,
    sequence: u64,
}

/// A validated, not-yet-committed transfer: the balances and versions the
/// commit will write, the sequence it will claim, and the receipt it will
/// return. Planned under the state lock, held while the WAL frame is
/// appended, and applied only once the append has succeeded.
#[derive(Debug)]
struct PlannedCommit {
    sequence: u64,
    debit_after: Account,
    credit_after: Account,
    transfer_id: String,
}

/// Thread-safe, deterministic double-entry ledger engine.
#[derive(Debug, Default)]
pub struct LedgerEngine {
    state: Mutex<EngineState>,
    /// Dedicated async lock serializing WAL-backed commits (see
    /// [`LedgerEngine::commit_transfer_with_wal`]). It keeps every commit's
    /// plan → append → commit sequence atomic with respect to other WAL
    /// commits, so a failed WAL append never mutates engine state.
    ///
    /// NOTE: the synchronous non-WAL path [`LedgerEngine::execute_transfer`]
    /// does NOT acquire this lock. Concurrently mixing both APIs can write a
    /// WAL frame while the engine commit is rejected, causing WAL/engine
    /// divergence on replay. The HTTP API exclusively uses the WAL path, so
    /// this limitation only affects callers who mix the two APIs.
    commit_lock: AsyncMutex<()>,
}

impl LedgerEngine {
    /// Creates an empty ledger.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an account. Duplicate ids are rejected as a conflicting
    /// duplicate registration (`IdempotencyConflict`, the conflict class of
    /// the shared error enum).
    pub fn create_account(&self, account: Account) -> Result<(), LedgerError> {
        let mut state = self.lock();
        if state.accounts.contains_key(&account.account_id) {
            return Err(LedgerError::IdempotencyConflict);
        }
        state.accounts.insert(account.account_id.clone(), account);
        Ok(())
    }

    /// Fetches a snapshot of one account by id.
    pub fn account(&self, account_id: &str) -> Option<Account> {
        self.lock().accounts.get(account_id).cloned()
    }

    /// All accounts, sorted deterministically by `account_id`.
    pub fn accounts(&self) -> Vec<Account> {
        self.lock().accounts.values().cloned().collect()
    }

    /// Executes an atomic double-entry transfer.
    ///
    /// Validation order: idempotency key bounds, amount positivity, self
    /// transfer, idempotency cache (replay/conflict), account existence,
    /// currency match, overdraft guard. All checks run before any mutation,
    /// so every rejection leaves state untouched and every commit applies
    /// both legs under the same lock.
    pub fn execute_transfer(
        &self,
        idempotency_key: &str,
        request: TransferRequest,
    ) -> Result<TransferReceipt, LedgerError> {
        // Stateless request validation first.
        let key_chars = idempotency_key.chars().count();
        if !(IDEMPOTENCY_KEY_MIN_CHARS..=IDEMPOTENCY_KEY_MAX_CHARS).contains(&key_chars) {
            return Err(LedgerError::InvalidAmount);
        }
        if request.amount_minor <= 0 {
            return Err(LedgerError::InvalidAmount);
        }
        if request.debit_account_id == request.credit_account_id {
            return Err(LedgerError::SelfTransfer);
        }

        let payload = payload_hash(&request);
        let mut state = self.lock();

        // Idempotency: replay returns the original receipt, a payload
        // collision under the same key is a conflict. Neither touches
        // balances.
        if let Some(record) = state.idempotency.get(idempotency_key) {
            if record.payload_hash == payload {
                let mut receipt = record.receipt.clone();
                receipt.idempotent_replay = true;
                return Ok(receipt);
            }
            return Err(LedgerError::IdempotencyConflict);
        }

        // Account-level validation (borrow immutably, then drop borrows).
        let debit = state
            .accounts
            .get(&request.debit_account_id)
            .ok_or_else(|| LedgerError::UnknownAccount(request.debit_account_id.clone()))?;
        let credit = state
            .accounts
            .get(&request.credit_account_id)
            .ok_or_else(|| LedgerError::UnknownAccount(request.credit_account_id.clone()))?;

        if debit.currency != request.currency || credit.currency != request.currency {
            return Err(LedgerError::CurrencyMismatch);
        }
        if !debit.kind.allows_overdraft() && debit.balance_minor < request.amount_minor {
            return Err(LedgerError::InsufficientFunds);
        }

        // Checked arithmetic before any mutation keeps failures atomic.
        let debit_balance = debit
            .balance_minor
            .checked_sub(request.amount_minor)
            .ok_or(LedgerError::InsufficientFunds)?;
        let credit_balance = credit
            .balance_minor
            .checked_add(request.amount_minor)
            .ok_or(LedgerError::InvalidAmount)?;

        // Commit: sequence, both legs, versions, idempotency record — all
        // under the same lock acquisition.
        state.sequence += 1;
        let sequence = state.sequence;
        let transfer_id = transfer_id_hex(idempotency_key, &payload, sequence);

        let debit = state
            .accounts
            .get_mut(&request.debit_account_id)
            .expect("debit account existence checked above");
        debit.balance_minor = debit_balance;
        debit.version += 1;

        let credit = state
            .accounts
            .get_mut(&request.credit_account_id)
            .expect("credit account existence checked above");
        credit.balance_minor = credit_balance;
        credit.version += 1;

        let receipt = TransferReceipt {
            transfer_id,
            sequence,
            idempotent_replay: false,
        };
        state.idempotency.insert(
            idempotency_key.to_string(),
            IdempotencyRecord {
                payload_hash: payload,
                receipt: receipt.clone(),
            },
        );
        Ok(receipt)
    }

    /// Applies one WAL frame during crash replay.
    ///
    /// Replay semantics (deliberately narrower than
    /// [`LedgerEngine::execute_transfer`]):
    /// - The frame must carry exactly the next sequence
    ///   (`seq == state.sequence + 1`); gaps or reordered sequences are
    ///   rejected as malformed records.
    /// - Normal idempotency replay checks do not run: the frame applies
    ///   directly. A key that is already recorded means the log contains a
    ///   duplicate record, rejected as a conflict.
    /// - Both legs apply atomically under the state lock, versions
    ///   increment, and the idempotency record is stored so later normal
    ///   transfers reusing the key resolve to this receipt.
    pub fn apply_for_replay(
        &self,
        seq: u64,
        idempotency_key: &str,
        debit_account_id: &str,
        credit_account_id: &str,
        amount_minor: i64,
        currency: Currency,
    ) -> Result<TransferReceipt, LedgerError> {
        let key_chars = idempotency_key.chars().count();
        if !(IDEMPOTENCY_KEY_MIN_CHARS..=IDEMPOTENCY_KEY_MAX_CHARS).contains(&key_chars) {
            return Err(LedgerError::InvalidAmount);
        }
        if amount_minor <= 0 {
            return Err(LedgerError::InvalidAmount);
        }
        if debit_account_id == credit_account_id {
            return Err(LedgerError::SelfTransfer);
        }

        let mut state = self.lock();
        if seq != state.sequence + 1 {
            return Err(LedgerError::InvalidAmount);
        }
        if state.idempotency.contains_key(idempotency_key) {
            return Err(LedgerError::IdempotencyConflict);
        }

        let request = TransferRequest {
            debit_account_id: debit_account_id.to_string(),
            credit_account_id: credit_account_id.to_string(),
            amount_minor,
            currency,
        };
        let payload = payload_hash(&request);

        let debit = state
            .accounts
            .get(debit_account_id)
            .ok_or_else(|| LedgerError::UnknownAccount(debit_account_id.to_string()))?;
        let credit = state
            .accounts
            .get(credit_account_id)
            .ok_or_else(|| LedgerError::UnknownAccount(credit_account_id.to_string()))?;
        if debit.currency != currency || credit.currency != currency {
            return Err(LedgerError::CurrencyMismatch);
        }
        if !debit.kind.allows_overdraft() && debit.balance_minor < amount_minor {
            return Err(LedgerError::InsufficientFunds);
        }
        let debit_balance = debit
            .balance_minor
            .checked_sub(amount_minor)
            .ok_or(LedgerError::InsufficientFunds)?;
        let credit_balance = credit
            .balance_minor
            .checked_add(amount_minor)
            .ok_or(LedgerError::InvalidAmount)?;

        // Commit: sequence, both legs, versions, idempotency record — all
        // under the same lock acquisition.
        state.sequence = seq;
        let debit = state
            .accounts
            .get_mut(debit_account_id)
            .expect("debit account existence checked above");
        debit.balance_minor = debit_balance;
        debit.version += 1;
        let credit = state
            .accounts
            .get_mut(credit_account_id)
            .expect("credit account existence checked above");
        credit.balance_minor = credit_balance;
        credit.version += 1;

        let receipt = TransferReceipt {
            transfer_id: transfer_id_hex(idempotency_key, &payload, seq),
            sequence: seq,
            idempotent_replay: false,
        };
        state.idempotency.insert(
            idempotency_key.to_string(),
            IdempotencyRecord {
                payload_hash: payload,
                receipt: receipt.clone(),
            },
        );
        Ok(receipt)
    }

    /// Commits a transfer durably: the WAL frame is appended (buffered into
    /// the writer's group-commit batch) BEFORE the in-memory state changes,
    /// so a crash between the two leaves the transfer recoverable by replay,
    /// and a failed append leaves the engine untouched.
    ///
    /// All WAL-backed commits serialize through a dedicated async lock, so
    /// validate → plan → append → commit runs as one critical section per
    /// commit. The engine's synchronous state mutex is only ever taken
    /// briefly — never across the WAL append — which keeps this future
    /// `Send` for async callers and the state lock uncontended during I/O.
    ///
    /// Idempotency mirrors [`LedgerEngine::execute_transfer`]: the same key
    /// with the same payload (metadata excluded, mirroring
    /// [`crate::domain::payload_hash`]) returns the original receipt flagged
    /// as a replay; the same key with a different payload is
    /// [`LedgerError::IdempotencyConflict`]. Replays return before any WAL
    /// append, so no duplicate frame is ever written.
    ///
    /// Error mapping notes: `LedgerError` has no I/O variant, so a WAL
    /// append failure reuses the malformed-request class (`InvalidAmount`),
    /// the same convention `domain.rs` documents for missing dedicated
    /// variants; the sequence-freshness guard below reuses the conflict
    /// class (`IdempotencyConflict`).
    #[allow(clippy::too_many_arguments)]
    pub async fn commit_transfer_with_wal(
        &self,
        idempotency_key: &str,
        debit_account_id: &str,
        credit_account_id: &str,
        amount_minor: i64,
        currency: Currency,
        metadata: Option<serde_json::Value>,
        writer: &WalWriter,
    ) -> Result<TransferReceipt, LedgerError> {
        // Stateless request validation first (no lock required).
        let key_chars = idempotency_key.chars().count();
        if !(IDEMPOTENCY_KEY_MIN_CHARS..=IDEMPOTENCY_KEY_MAX_CHARS).contains(&key_chars) {
            return Err(LedgerError::InvalidAmount);
        }
        if amount_minor <= 0 {
            return Err(LedgerError::InvalidAmount);
        }
        if debit_account_id == credit_account_id {
            return Err(LedgerError::SelfTransfer);
        }

        // Dedicated async lock: one commit's plan/append/commit sequence at
        // a time.
        let _commit_guard = self.commit_lock.lock().await;

        let request = TransferRequest {
            debit_account_id: debit_account_id.to_string(),
            credit_account_id: credit_account_id.to_string(),
            amount_minor,
            currency,
        };
        let payload = payload_hash(&request);

        // Phase 1 — validate and plan under the state lock, then release it
        // before the WAL append so the state mutex is never held across an
        // await point.
        let plan = {
            let state = self.lock();

            // Idempotency: replay returns the original receipt (no new WAL
            // frame), a payload collision under the same key is a conflict.
            if let Some(record) = state.idempotency.get(idempotency_key) {
                if record.payload_hash == payload {
                    let mut receipt = record.receipt.clone();
                    receipt.idempotent_replay = true;
                    return Ok(receipt);
                }
                return Err(LedgerError::IdempotencyConflict);
            }

            let debit = state
                .accounts
                .get(debit_account_id)
                .ok_or_else(|| LedgerError::UnknownAccount(debit_account_id.to_string()))?;
            let credit = state
                .accounts
                .get(credit_account_id)
                .ok_or_else(|| LedgerError::UnknownAccount(credit_account_id.to_string()))?;
            if debit.currency != currency || credit.currency != currency {
                return Err(LedgerError::CurrencyMismatch);
            }
            if !debit.kind.allows_overdraft() && debit.balance_minor < amount_minor {
                return Err(LedgerError::InsufficientFunds);
            }
            let debit_balance = debit
                .balance_minor
                .checked_sub(amount_minor)
                .ok_or(LedgerError::InsufficientFunds)?;
            let credit_balance = credit
                .balance_minor
                .checked_add(amount_minor)
                .ok_or(LedgerError::InvalidAmount)?;

            PlannedCommit {
                sequence: state.sequence + 1,
                debit_after: Account {
                    balance_minor: debit_balance,
                    version: debit.version + 1,
                    ..debit.clone()
                },
                credit_after: Account {
                    balance_minor: credit_balance,
                    version: credit.version + 1,
                    ..credit.clone()
                },
                transfer_id: transfer_id_hex(idempotency_key, &payload, state.sequence + 1),
            }
        };

        // Phase 2 — append the WAL frame BEFORE committing in-memory state.
        // On failure the plan is dropped and no engine state changes.
        let frame = WalFramePayload {
            idempotency_key: idempotency_key.to_string(),
            debit_account_id: debit_account_id.to_string(),
            credit_account_id: credit_account_id.to_string(),
            amount_minor,
            currency,
            metadata,
        };
        writer
            .append_transfer(plan.sequence, &frame)
            .await
            .map_err(|_| LedgerError::InvalidAmount)?;

        // Phase 3 — commit the planned mutation under the state lock. The
        // sequence guard detects a concurrent synchronous transfer (the only
        // mutation path that bypasses the commit lock): if it moved the
        // state between planning and commit, the planned balances are stale
        // and the commit is refused instead of clobbering the newer state.
        let mut state = self.lock();
        if state.sequence != plan.sequence - 1 {
            return Err(LedgerError::IdempotencyConflict);
        }
        state.sequence = plan.sequence;
        *state
            .accounts
            .get_mut(debit_account_id)
            .expect("debit account existence checked in phase 1") = plan.debit_after;
        *state
            .accounts
            .get_mut(credit_account_id)
            .expect("credit account existence checked in phase 1") = plan.credit_after;
        let receipt = TransferReceipt {
            transfer_id: plan.transfer_id,
            sequence: plan.sequence,
            idempotent_replay: false,
        };
        state.idempotency.insert(
            idempotency_key.to_string(),
            IdempotencyRecord {
                payload_hash: payload,
                receipt: receipt.clone(),
            },
        );
        Ok(receipt)
    }

    /// Checked `i128` sum of every account balance. The global conservation
    /// invariant requires this to be exactly zero at all times.
    pub fn net_sum_minor(&self) -> Result<i128, LedgerError> {
        let state = self.lock();
        let mut sum = 0i128;
        for account in state.accounts.values() {
            sum = sum
                .checked_add(i128::from(account.balance_minor))
                .ok_or(LedgerError::InvalidAmount)?;
        }
        Ok(sum)
    }

    /// `true` iff the checked global sum of balances is exactly zero.
    pub fn invariant_ok(&self) -> Result<bool, LedgerError> {
        Ok(self.net_sum_minor()? == 0)
    }

    fn lock(&self) -> MutexGuard<'_, EngineState> {
        self.state.lock().expect("ledger engine mutex poisoned")
    }
}

const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

/// Deterministic transfer id: SHA-256 over the idempotency key, the canonical
/// payload hash and the commit sequence, rendered as lowercase hex.
fn transfer_id_hex(idempotency_key: &str, payload: &[u8; 32], sequence: u64) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"chronos-ledger/transfer-id/v1");
    hasher.update((idempotency_key.len() as u64).to_le_bytes());
    hasher.update(idempotency_key.as_bytes());
    hasher.update(payload);
    hasher.update(sequence.to_le_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest.iter() {
        hex.push(HEX_LOWER[(byte >> 4) as usize] as char);
        hex.push(HEX_LOWER[(byte & 0x0f) as usize] as char);
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{AccountKind, Currency};

    fn account(id: &str, kind: AccountKind, balance: i64) -> Account {
        account_with_currency(id, Currency::Usd, kind, balance)
    }

    fn account_with_currency(
        id: &str,
        currency: Currency,
        kind: AccountKind,
        balance: i64,
    ) -> Account {
        Account {
            account_id: id.to_string(),
            currency,
            kind,
            balance_minor: balance,
            version: 0,
        }
    }

    fn user_request(debit: &str, credit: &str, amount: i64) -> TransferRequest {
        TransferRequest {
            debit_account_id: debit.to_string(),
            credit_account_id: credit.to_string(),
            amount_minor: amount,
            currency: Currency::Usd,
        }
    }

    /// Two funded user accounts plus an offsetting issuance float, so the
    /// global sum starts at exactly zero and the conservation invariant can be
    /// asserted after every (accepted or rejected) transfer.
    fn seeded_engine() -> LedgerEngine {
        let engine = LedgerEngine::new();
        engine
            .create_account(account("acct-alice", AccountKind::User, 1_000))
            .unwrap();
        engine
            .create_account(account("acct-bob", AccountKind::User, 500))
            .unwrap();
        engine
            .create_account(account(
                "acct-issuance-float",
                AccountKind::Issuance,
                -1_500,
            ))
            .unwrap();
        engine
    }

    #[test]
    fn create_account_persists_and_lists_sorted() {
        let engine = LedgerEngine::new();
        engine
            .create_account(account("acct-zed", AccountKind::Merchant, 10))
            .unwrap();
        engine
            .create_account(account("acct-ab", AccountKind::User, 20))
            .unwrap();
        engine
            .create_account(account("acct-mid", AccountKind::Treasury, 0))
            .unwrap();

        let accounts = engine.accounts();
        let ids: Vec<&str> = accounts.iter().map(|a| a.account_id.as_str()).collect();
        assert_eq!(ids, ["acct-ab", "acct-mid", "acct-zed"]);

        let fetched = engine.account("acct-mid").expect("account exists");
        assert_eq!(fetched.balance_minor, 0);
        assert_eq!(fetched.kind, AccountKind::Treasury);
        assert_eq!(fetched.version, 0);
    }

    #[test]
    fn create_account_rejects_duplicate_id() {
        let engine = seeded_engine();
        let duplicate = account("acct-alice", AccountKind::User, 999);
        assert!(engine.create_account(duplicate).is_err());
        // Original account must remain untouched.
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 1_000);
    }

    #[test]
    fn account_lookup_unknown_returns_none() {
        let engine = seeded_engine();
        assert!(engine.account("acct-ghost").is_none());
    }

    #[test]
    fn successful_transfer_moves_both_legs_and_versions() {
        let engine = seeded_engine();
        let receipt = engine
            .execute_transfer("key-0000001", user_request("acct-alice", "acct-bob", 250))
            .unwrap();
        assert_eq!(receipt.sequence, 1);
        assert!(!receipt.idempotent_replay);

        let alice = engine.account("acct-alice").unwrap();
        let bob = engine.account("acct-bob").unwrap();
        assert_eq!(alice.balance_minor, 750);
        assert_eq!(bob.balance_minor, 750);
        assert_eq!(alice.version, 1);
        assert_eq!(bob.version, 1);
    }

    #[test]
    fn transfer_rejects_non_positive_amounts() {
        let engine = seeded_engine();
        for amount in [0, -1, -1_000] {
            let error = engine
                .execute_transfer(
                    "key-zero-001",
                    user_request("acct-alice", "acct-bob", amount),
                )
                .unwrap_err();
            assert!(matches!(error, LedgerError::InvalidAmount), "{error:?}");
        }
        // Rejections leave balances and versions untouched.
        assert_eq!(engine.account("acct-alice").unwrap().version, 0);
        assert_eq!(engine.net_sum_minor().unwrap(), 0);
    }

    #[test]
    fn transfer_rejects_self_transfer() {
        let engine = seeded_engine();
        let error = engine
            .execute_transfer(
                "key-self-001",
                user_request("acct-alice", "acct-alice", 100),
            )
            .unwrap_err();
        assert!(matches!(error, LedgerError::SelfTransfer), "{error:?}");
    }

    #[test]
    fn transfer_rejects_currency_mismatch() {
        let engine = LedgerEngine::new();
        engine
            .create_account(account_with_currency(
                "acct-usd",
                Currency::Usd,
                AccountKind::User,
                1_000,
            ))
            .unwrap();
        engine
            .create_account(account_with_currency(
                "acct-pkr",
                Currency::Pkr,
                AccountKind::User,
                1_000,
            ))
            .unwrap();

        // Request currency matches only the debit leg.
        let error = engine
            .execute_transfer("key-fx-00001", user_request("acct-usd", "acct-pkr", 100))
            .unwrap_err();
        assert!(matches!(error, LedgerError::CurrencyMismatch), "{error:?}");

        // Request currency matches only the credit leg.
        let mut request = user_request("acct-usd", "acct-pkr", 100);
        request.currency = Currency::Pkr;
        let error = engine
            .execute_transfer("key-fx-00002", request)
            .unwrap_err();
        assert!(matches!(error, LedgerError::CurrencyMismatch), "{error:?}");

        assert_eq!(engine.account("acct-usd").unwrap().balance_minor, 1_000);
        assert_eq!(engine.account("acct-pkr").unwrap().balance_minor, 1_000);
    }

    #[test]
    fn transfer_rejects_unknown_accounts() {
        let engine = seeded_engine();

        let error = engine
            .execute_transfer("key-ghost01", user_request("acct-ghost", "acct-bob", 100))
            .unwrap_err();
        assert!(
            matches!(&error, LedgerError::UnknownAccount(id) if id == "acct-ghost"),
            "{error:?}"
        );

        let error = engine
            .execute_transfer("key-ghost02", user_request("acct-alice", "acct-ghost", 100))
            .unwrap_err();
        assert!(matches!(error, LedgerError::UnknownAccount(_)), "{error:?}");

        assert_eq!(engine.account("acct-bob").unwrap().version, 0);
    }

    #[test]
    fn user_merchant_and_treasury_cannot_overdraft() {
        let engine = LedgerEngine::new();
        engine
            .create_account(account("acct-user", AccountKind::User, 100))
            .unwrap();
        engine
            .create_account(account("acct-mrch", AccountKind::Merchant, 100))
            .unwrap();
        engine
            .create_account(account("acct-treas", AccountKind::Treasury, 0))
            .unwrap();
        // Offsetting issuance float keeps this fixture's global sum at zero.
        engine
            .create_account(account("acct-issuance-float", AccountKind::Issuance, -200))
            .unwrap();

        for debit in ["acct-user", "acct-mrch", "acct-treas"] {
            let credit = if debit == "acct-user" {
                "acct-mrch"
            } else {
                "acct-user"
            };
            let key = format!("overdraft-{debit}");
            let error = engine
                .execute_transfer(&key, user_request(debit, credit, 101))
                .unwrap_err();
            assert!(
                matches!(error, LedgerError::InsufficientFunds),
                "debit {debit}: {error:?}"
            );
        }

        // Every balance unchanged after rejections; global sum still zero.
        assert_eq!(engine.account("acct-user").unwrap().balance_minor, 100);
        assert_eq!(engine.account("acct-mrch").unwrap().balance_minor, 100);
        assert_eq!(engine.account("acct-treas").unwrap().balance_minor, 0);
        assert!(engine.invariant_ok().unwrap());
    }

    #[test]
    fn issuance_may_overdraft_and_global_sum_stays_zero() {
        let engine = LedgerEngine::new();
        engine
            .create_account(account("acct-issuer", AccountKind::Issuance, 0))
            .unwrap();
        engine
            .create_account(account("acct-user", AccountKind::User, 0))
            .unwrap();

        let receipt = engine
            .execute_transfer(
                "mint-key-0001",
                user_request("acct-issuer", "acct-user", 5_000),
            )
            .unwrap();
        assert_eq!(receipt.sequence, 1);
        assert_eq!(engine.account("acct-issuer").unwrap().balance_minor, -5_000);
        assert_eq!(engine.account("acct-user").unwrap().balance_minor, 5_000);
        assert_eq!(engine.net_sum_minor().unwrap(), 0);
        assert!(engine.invariant_ok().unwrap());

        // Minted funds can move onward between user accounts.
        engine
            .create_account(account("acct-bob", AccountKind::User, 0))
            .unwrap();
        engine
            .execute_transfer(
                "mint-key-0002",
                user_request("acct-user", "acct-bob", 2_500),
            )
            .unwrap();
        assert_eq!(engine.net_sum_minor().unwrap(), 0);
        assert!(engine.invariant_ok().unwrap());
    }

    #[test]
    fn idempotent_replay_returns_original_receipt_without_double_debit() {
        let engine = seeded_engine();
        let first = engine
            .execute_transfer("idem-key-0001", user_request("acct-alice", "acct-bob", 300))
            .unwrap();
        assert!(!first.idempotent_replay);

        let replay = engine
            .execute_transfer("idem-key-0001", user_request("acct-alice", "acct-bob", 300))
            .unwrap();
        assert!(replay.idempotent_replay);
        assert_eq!(replay.transfer_id, first.transfer_id);
        assert_eq!(replay.sequence, first.sequence);

        // Balance moved exactly once.
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 700);
        assert_eq!(engine.account("acct-bob").unwrap().balance_minor, 800);
        assert_eq!(engine.account("acct-alice").unwrap().version, 1);
        assert_eq!(engine.net_sum_minor().unwrap(), 0);
    }

    #[test]
    fn same_key_with_different_payload_is_a_conflict() {
        let engine = seeded_engine();
        engine
            .create_account(account("acct-carol", AccountKind::User, 0))
            .unwrap();
        engine
            .execute_transfer("conflict-0001", user_request("acct-alice", "acct-bob", 100))
            .unwrap();

        // Same key, different amount.
        let error = engine
            .execute_transfer("conflict-0001", user_request("acct-alice", "acct-bob", 200))
            .unwrap_err();
        assert!(
            matches!(error, LedgerError::IdempotencyConflict),
            "{error:?}"
        );

        // Same key, different credit account.
        let error = engine
            .execute_transfer(
                "conflict-0001",
                user_request("acct-alice", "acct-carol", 100),
            )
            .unwrap_err();
        assert!(
            matches!(error, LedgerError::IdempotencyConflict),
            "{error:?}"
        );

        // Conflicting attempts must not move money.
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 900);
        assert_eq!(engine.account("acct-carol").unwrap().balance_minor, 0);
        assert_eq!(engine.account("acct-carol").unwrap().version, 0);
    }

    #[test]
    fn idempotency_key_length_bounds_are_enforced() {
        let engine = seeded_engine();
        // 7 characters: rejected.
        assert!(engine
            .execute_transfer("1234567", user_request("acct-alice", "acct-bob", 100))
            .is_err());
        // 8 characters: accepted.
        assert!(engine
            .execute_transfer("12345678", user_request("acct-alice", "acct-bob", 100))
            .is_ok());
        // 129 characters: rejected; 128: accepted.
        let too_long = "k".repeat(129);
        let max_ok = "k".repeat(128);
        assert!(engine
            .execute_transfer(&too_long, user_request("acct-alice", "acct-bob", 100))
            .is_err());
        assert!(engine
            .execute_transfer(&max_ok, user_request("acct-alice", "acct-bob", 100))
            .is_ok());
    }

    #[test]
    fn sequences_increase_monotonically() {
        let engine = seeded_engine();
        let first = engine
            .execute_transfer("seq-key-0001", user_request("acct-alice", "acct-bob", 10))
            .unwrap();
        let second = engine
            .execute_transfer("seq-key-0002", user_request("acct-alice", "acct-bob", 10))
            .unwrap();
        assert_eq!((first.sequence, second.sequence), (1, 2));
        assert_ne!(first.transfer_id, second.transfer_id);
    }

    #[test]
    fn net_sum_minor_survives_values_that_overflow_i64() {
        let engine = LedgerEngine::new();
        let half = i64::MAX / 2;
        for idx in 0..3 {
            let pos = format!("acct-pos-{idx}");
            let neg = format!("acct-neg-{idx}");
            engine
                .create_account(account(&pos, AccountKind::Issuance, half))
                .unwrap();
            engine
                .create_account(account(&neg, AccountKind::Issuance, -half))
                .unwrap();
        }
        // A naive i64 sum would overflow here; the engine must use checked i128.
        assert_eq!(engine.net_sum_minor().unwrap(), 0);
        assert!(engine.invariant_ok().unwrap());
    }
}
