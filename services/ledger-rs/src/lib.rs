//! ChronosLedger core: deterministic double-entry ledger domain, engine, and
//! service configuration.
//!
//! Arithmetic rules enforced across this crate:
//! - Balances and transfer amounts are signed integer minor units (`i64`).
//! - Floating point types are forbidden in ledger arithmetic.
//! - Global conservation sums use checked `i128` arithmetic.

#![forbid(unsafe_code)]

pub mod api;
pub mod bench;
pub mod config;
pub mod domain;
pub mod engine;
pub mod storage;
pub mod wal;
