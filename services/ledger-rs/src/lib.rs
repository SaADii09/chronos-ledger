//! ChronosLedger core: deterministic double-entry ledger domain and engine.
//!
//! Arithmetic rules enforced across this crate:
//! - Balances and transfer amounts are signed integer minor units (`i64`).
//! - Floating point types are forbidden in ledger arithmetic.
//! - Global conservation sums use checked `i128` arithmetic.

#![forbid(unsafe_code)]

pub mod domain;
pub mod engine;
