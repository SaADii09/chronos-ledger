//! Core ledger domain types.
//!
//! Every monetary value in this module is a signed integer count of minor
//! units (`i64`). Floating point types are forbidden for ledger arithmetic;
//! aggregate conservation math uses checked `i128` arithmetic (see
//! [`crate::engine::LedgerEngine::net_sum_minor`]).

use sha2::{Digest, Sha256};

/// Canonical account identifier.
pub type AccountId = String;

/// Supported ISO-4217 style currencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Currency {
    Usd,
    Pkr,
}

impl Currency {
    /// Canonical ISO-4217 alphabetic code.
    pub fn as_str(self) -> &'static str {
        match self {
            Currency::Usd => "USD",
            Currency::Pkr => "PKR",
        }
    }

    /// Parses a canonical currency code. Unknown codes are surfaced as
    /// [`LedgerError::CurrencyMismatch`] because the shared error enum has no
    /// dedicated unknown-currency variant.
    pub fn parse(raw: &str) -> Result<Currency, LedgerError> {
        match raw {
            "USD" => Ok(Currency::Usd),
            "PKR" => Ok(Currency::Pkr),
            _ => Err(LedgerError::CurrencyMismatch),
        }
    }
}

/// Account classes. Only [`AccountKind::Issuance`] (mint/seed) accounts may
/// overdraw; `User`, `Merchant`, and `Treasury` accounts cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AccountKind {
    User,
    Merchant,
    Treasury,
    Issuance,
}

impl AccountKind {
    /// `true` only for issuance (mint/seed) accounts.
    pub fn allows_overdraft(self) -> bool {
        matches!(self, AccountKind::Issuance)
    }
}

/// A single ledger account snapshot.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Account {
    pub account_id: AccountId,
    pub currency: Currency,
    pub kind: AccountKind,
    /// Signed integer minor units (can be negative only for issuance kinds).
    pub balance_minor: i64,
    /// Optimistic-concurrency version, incremented on every committed change.
    pub version: u64,
}

/// A requested double-entry transfer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TransferRequest {
    pub debit_account_id: AccountId,
    pub credit_account_id: AccountId,
    /// Strictly positive signed integer minor units.
    pub amount_minor: i64,
    pub currency: Currency,
}

/// Receipt for a committed transfer (or its idempotent replay).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TransferReceipt {
    /// Deterministic hexadecimal transfer identifier.
    pub transfer_id: String,
    /// Monotonic commit sequence, unique per committed transfer.
    pub sequence: u64,
    /// `true` when this receipt is an idempotent replay of an earlier commit.
    pub idempotent_replay: bool,
}

/// Errors surfaced by the ledger domain and engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerError {
    /// Malformed ledger request: non-positive amount or idempotency key
    /// outside the 8-128 character bounds (the shared enum has no dedicated
    /// bad-key variant, so the "bad request" class is reused).
    InvalidAmount,
    /// Debit and credit account ids are identical.
    SelfTransfer,
    /// Transfer legs do not share the request currency.
    CurrencyMismatch,
    /// Referenced account does not exist.
    UnknownAccount(String),
    /// Debit account balance is too low and its kind disallows overdraft.
    InsufficientFunds,
    /// Idempotency key reused with a different payload, or a conflicting
    /// duplicate registration.
    IdempotencyConflict,
}

impl std::fmt::Display for LedgerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LedgerError::InvalidAmount => {
                write!(f, "invalid amount: amount_minor must be a positive integer")
            }
            LedgerError::SelfTransfer => {
                write!(f, "self transfer: debit and credit accounts must differ")
            }
            LedgerError::CurrencyMismatch => {
                write!(f, "currency mismatch across transfer legs")
            }
            LedgerError::UnknownAccount(id) => write!(f, "unknown account: {id}"),
            LedgerError::InsufficientFunds => write!(f, "insufficient funds for transfer"),
            LedgerError::IdempotencyConflict => write!(
                f,
                "idempotency conflict: key reused with a different payload"
            ),
        }
    }
}

impl std::error::Error for LedgerError {}

/// Domain-separation tag for canonical transfer payload hashing.
const PAYLOAD_HASH_TAG: &[u8] = b"chronos-ledger/transfer/v1";

/// Canonical, unambiguous SHA-256 hash over a transfer request.
///
/// Digest input is the framed byte string
/// `tag || len(debit) || debit || len(credit) || credit ||
/// amount_minor (i64 LE) || currency code`, so distinct field values can
/// never produce colliding concatenations.
pub fn payload_hash(request: &TransferRequest) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(PAYLOAD_HASH_TAG);
    hasher.update((request.debit_account_id.len() as u64).to_le_bytes());
    hasher.update(request.debit_account_id.as_bytes());
    hasher.update((request.credit_account_id.len() as u64).to_le_bytes());
    hasher.update(request.credit_account_id.as_bytes());
    hasher.update(request.amount_minor.to_le_bytes());
    hasher.update(request.currency.as_str().as_bytes());
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(amount: i64) -> TransferRequest {
        TransferRequest {
            debit_account_id: "acct-alice".to_string(),
            credit_account_id: "acct-bob".to_string(),
            amount_minor: amount,
            currency: Currency::Usd,
        }
    }

    #[test]
    fn currency_round_trips_through_str_and_parse() {
        assert_eq!(Currency::Usd.as_str(), "USD");
        assert_eq!(Currency::Pkr.as_str(), "PKR");
        assert_eq!(Currency::parse("USD"), Ok(Currency::Usd));
        assert_eq!(Currency::parse("PKR"), Ok(Currency::Pkr));
    }

    #[test]
    fn currency_parse_rejects_unknown_codes() {
        assert!(Currency::parse("EUR").is_err());
        assert!(Currency::parse("usd").is_err());
        assert!(Currency::parse("").is_err());
    }

    #[test]
    fn only_issuance_allows_overdraft() {
        assert!(!AccountKind::User.allows_overdraft());
        assert!(!AccountKind::Merchant.allows_overdraft());
        assert!(!AccountKind::Treasury.allows_overdraft());
        assert!(AccountKind::Issuance.allows_overdraft());
    }

    #[test]
    fn payload_hash_is_deterministic() {
        assert_eq!(payload_hash(&request(100)), payload_hash(&request(100)));
    }

    #[test]
    fn payload_hash_changes_when_any_field_changes() {
        let base = payload_hash(&request(100));

        let mut other = request(100);
        other.debit_account_id = "acct-carol".to_string();
        assert_ne!(base, payload_hash(&other));

        let mut other = request(100);
        other.credit_account_id = "acct-dave".to_string();
        assert_ne!(base, payload_hash(&other));

        assert_ne!(base, payload_hash(&request(101)));

        let mut other = request(100);
        other.currency = Currency::Pkr;
        assert_ne!(base, payload_hash(&other));
    }

    #[test]
    fn payload_hash_disambiguates_concatenated_fields() {
        let left = TransferRequest {
            debit_account_id: "ab".to_string(),
            credit_account_id: "c".to_string(),
            amount_minor: 1,
            currency: Currency::Usd,
        };
        let right = TransferRequest {
            debit_account_id: "a".to_string(),
            credit_account_id: "bc".to_string(),
            amount_minor: 1,
            currency: Currency::Usd,
        };
        assert_ne!(payload_hash(&left), payload_hash(&right));
    }

    #[test]
    fn ledger_error_display_is_descriptive() {
        let cases: [(LedgerError, &str); 6] = [
            (LedgerError::InvalidAmount, "amount"),
            (LedgerError::SelfTransfer, "debit"),
            (LedgerError::CurrencyMismatch, "currency"),
            (
                LedgerError::UnknownAccount("acct-ghost".to_string()),
                "acct-ghost",
            ),
            (LedgerError::InsufficientFunds, "funds"),
            (LedgerError::IdempotencyConflict, "idempotency"),
        ];
        for (error, needle) in cases {
            let rendered = error.to_string();
            assert!(!rendered.is_empty());
            assert!(rendered.contains(needle), "{rendered} missing {needle}");
        }
    }

    #[test]
    fn ledger_error_implements_std_error() {
        fn asserts_std_error<E: std::error::Error>(_: &E) {}
        asserts_std_error(&LedgerError::InsufficientFunds);
    }
}
