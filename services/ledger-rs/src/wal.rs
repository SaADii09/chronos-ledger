//! Crash-safe write-ahead log for the ledger engine.
//!
//! Frame layout (all integers little-endian):
//!
//! ```text
//! | seq: u64 | crc32: u32 | payload_len: u32 | payload: &[u8] |
//! ```
//!
//! The CRC-32 (IEEE, via `crc32fast`) covers the `seq` bytes, the
//! `payload_len` bytes, and the payload itself — never the stored CRC, which
//! would be circular. `payload` is the deterministic JSON encoding of a
//! [`WalFramePayload`], a dedicated log-record type (not
//! `domain::TransferRequest`) that additionally carries the idempotency key
//! and transfer metadata so a replay can rebuild the full engine state.
//!
//! Durability model: [`WalWriter`] buffers group-commit batches of up to
//! `batch_max` frames and syncs the file once per batch, so one `fsync`
//! amortizes across many commits. A batch older than `window_us` is flushed
//! as soon as the next append arrives (or by an explicit
//! [`WalWriter::flush`] / `Drop`), bounding how long a buffered batch may
//! wait. Appends and flushes serialize through a dedicated async lock.
//! [`replay_wal`] stops at the first invalid or partial trailing frame and
//! reports the byte offset the caller should truncate to; it never rewrites
//! the log itself.

use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::sync::Mutex as StdMutex;
use std::time::Instant;

use sha2::{Digest, Sha256};
use tokio::sync::Mutex as AsyncMutex;

use crate::config::Settings;
use crate::domain::{Account, Currency, LedgerError};
use crate::engine::LedgerEngine;

/// Byte length of a frame header: `seq:u64` + `crc32:u32` + `payload_len:u32`.
pub const FRAME_HEADER_LEN: usize = 16;

/// Upper bound for a single frame payload, guarding readers against absurd
/// (corrupted) `payload_len` headers without bounding legitimate metadata.
const MAX_FRAME_PAYLOAD_BYTES: usize = 64 * 1024 * 1024;

/// Domain-separation tag for the canonical account-state hash.
const STATE_HASH_TAG: &[u8] = b"chronos-ledger/state-hash/v1";

/// Errors surfaced by the WAL reader, writer, and replay.
#[derive(Debug)]
pub enum WalError {
    /// Underlying file I/O failed.
    Io(std::io::Error),
    /// A stored frame's CRC does not match its content.
    CrcMismatch {
        /// Byte offset of the frame start.
        offset: u64,
        /// CRC stored in the frame header.
        expected: u32,
        /// CRC computed over the frame content.
        computed: u32,
    },
    /// A frame payload exceeds the allowed maximum.
    FrameTooLarge {
        /// Byte offset of the frame start (the append sequence when raised
        /// while encoding a new frame).
        offset: u64,
        /// Offending payload length in bytes.
        payload_len: u64,
    },
    /// The log ends inside a frame (partial header or partial payload).
    Truncated {
        /// Byte offset of the incomplete frame start.
        offset: u64,
    },
    /// A frame payload is not a valid [`WalFramePayload`] encoding.
    Payload {
        /// Byte offset of the frame start (the append sequence when raised
        /// while encoding a new frame).
        offset: u64,
        /// Serialization error message.
        source: String,
    },
    /// An append sequence does not continue the log's sequence.
    SequenceGap {
        /// Next sequence the log expects.
        expected: u64,
        /// Sequence the caller attempted.
        found: u64,
    },
    /// A frame could not be applied to the engine during replay.
    Replay(LedgerError),
}

impl std::fmt::Display for WalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WalError::Io(err) => write!(f, "wal i/o error: {err}"),
            WalError::CrcMismatch {
                offset,
                expected,
                computed,
            } => write!(
                f,
                "wal crc mismatch at offset {offset}: stored {expected:#010x}, computed {computed:#010x}"
            ),
            WalError::FrameTooLarge { offset, payload_len } => write!(
                f,
                "wal frame at offset {offset} claims {payload_len} payload bytes (limit {MAX_FRAME_PAYLOAD_BYTES})"
            ),
            WalError::Truncated { offset } => {
                write!(f, "wal ends inside the frame starting at offset {offset}")
            }
            WalError::Payload { offset, source } => write!(
                f,
                "wal frame at offset {offset} has an undecodable payload: {source}"
            ),
            WalError::SequenceGap { expected, found } => {
                write!(f, "wal sequence gap: expected {expected}, found {found}")
            }
            WalError::Replay(err) => write!(f, "wal replay failed: {err}"),
        }
    }
}

impl std::error::Error for WalError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            WalError::Io(err) => Some(err),
            WalError::Replay(err) => Some(err),
            _ => None,
        }
    }
}

/// One on-disk WAL record. `crc32` covers `seq`, `payload_len`, and `payload`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalFrame {
    /// Monotonic commit sequence.
    pub seq: u64,
    /// CRC-32 over `seq` bytes + `payload_len` bytes + `payload`.
    pub crc32: u32,
    /// Payload length in bytes.
    pub payload_len: u32,
    /// Deterministic JSON encoding of a [`WalFramePayload`].
    pub payload: Vec<u8>,
}

impl WalFrame {
    /// Builds a frame, computing the CRC over the header fields and payload.
    pub fn new(seq: u64, payload: Vec<u8>) -> Self {
        let crc32 = frame_crc(seq, payload.len() as u32, &payload);
        WalFrame {
            seq,
            crc32,
            payload_len: payload.len() as u32,
            payload,
        }
    }

    /// Encodes the frame as `seq_le || crc_le || payload_len_le || payload`.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(FRAME_HEADER_LEN + self.payload.len());
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.crc32.to_le_bytes());
        out.extend_from_slice(&self.payload_len.to_le_bytes());
        out.extend_from_slice(&self.payload);
        out
    }
}

/// CRC-32 over `seq` bytes + `payload_len` bytes + `payload` (IEEE CRC-32).
fn frame_crc(seq: u64, payload_len: u32, payload: &[u8]) -> u32 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&seq.to_le_bytes());
    hasher.update(&payload_len.to_le_bytes());
    hasher.update(payload);
    hasher.finalize()
}

/// The dedicated log-record type for a transfer frame. This is intentionally
/// distinct from `domain::TransferRequest`: the log additionally carries the
/// idempotency key and free-form metadata so a replay can rebuild the full
/// engine state, including idempotency records. Metadata is excluded from
/// payload-hash identity (see `domain::payload_hash`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WalFramePayload {
    /// Idempotency key of the originating commit.
    pub idempotency_key: String,
    /// Debit leg account id.
    pub debit_account_id: String,
    /// Credit leg account id.
    pub credit_account_id: String,
    /// Strictly positive signed integer minor units.
    pub amount_minor: i64,
    /// Transfer currency.
    pub currency: Currency,
    /// Optional free-form metadata.
    pub metadata: Option<serde_json::Value>,
}

/// Reads one frame at `offset`. Returns `Ok(None)` on a clean EOF (zero bytes
/// at a frame boundary) and [`WalError::Truncated`] when the log ends inside
/// the header or payload.
fn read_frame<R: Read>(reader: &mut R, offset: u64) -> Result<Option<WalFrame>, WalError> {
    let mut header = [0u8; FRAME_HEADER_LEN];
    let mut header_read = 0usize;
    while header_read < FRAME_HEADER_LEN {
        let n = reader
            .read(&mut header[header_read..])
            .map_err(WalError::Io)?;
        if n == 0 {
            break;
        }
        header_read += n;
    }
    if header_read == 0 {
        return Ok(None); // clean EOF at a frame boundary
    }
    if header_read < FRAME_HEADER_LEN {
        return Err(WalError::Truncated { offset });
    }
    let seq = u64::from_le_bytes(header[0..8].try_into().expect("8-byte slice"));
    let crc_stored = u32::from_le_bytes(header[8..12].try_into().expect("4-byte slice"));
    let payload_len = u32::from_le_bytes(header[12..16].try_into().expect("4-byte slice"));
    if payload_len as usize > MAX_FRAME_PAYLOAD_BYTES {
        return Err(WalError::FrameTooLarge {
            offset,
            payload_len: u64::from(payload_len),
        });
    }
    let mut payload = vec![0u8; payload_len as usize];
    let mut payload_read = 0usize;
    while payload_read < payload.len() {
        let n = reader
            .read(&mut payload[payload_read..])
            .map_err(WalError::Io)?;
        if n == 0 {
            return Err(WalError::Truncated { offset });
        }
        payload_read += n;
    }
    let computed = frame_crc(seq, payload_len, &payload);
    if computed != crc_stored {
        return Err(WalError::CrcMismatch {
            offset,
            expected: crc_stored,
            computed,
        });
    }
    Ok(Some(WalFrame {
        seq,
        crc32: crc_stored,
        payload_len,
        payload,
    }))
}

/// Result of replaying a WAL file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplaySummary {
    /// Highest sequence successfully applied (0 for an empty log).
    pub recovered_seq: u64,
    /// Byte offset the caller should truncate the log to when replay stopped
    /// at an invalid or partial trailing frame; `None` when the log ended
    /// cleanly.
    pub truncate_to_offset: Option<u64>,
    /// Number of valid frames applied.
    pub valid_frames: u64,
}

/// Replays a WAL file into `engine`, applying every valid frame in order via
/// [`LedgerEngine::apply_for_replay`].
///
/// Replay stops at the first invalid (CRC mismatch, oversized) or partial
/// trailing frame and reports its start offset as
/// [`ReplaySummary::truncate_to_offset`] for the caller — the log itself is
/// never rewritten here. Mid-log failures that truncation cannot fix
/// (undecodable payloads, sequence gaps, engine rejections) are propagated.
pub fn replay_wal(path: &Path, engine: &LedgerEngine) -> Result<ReplaySummary, WalError> {
    let file = std::fs::File::open(path).map_err(WalError::Io)?;
    let mut reader = BufReader::new(file);
    let mut offset = 0u64;
    let mut summary = ReplaySummary {
        recovered_seq: 0,
        truncate_to_offset: None,
        valid_frames: 0,
    };
    loop {
        match read_frame(&mut reader, offset) {
            Ok(Some(frame)) => {
                let payload: WalFramePayload =
                    serde_json::from_slice(&frame.payload).map_err(|err| WalError::Payload {
                        offset,
                        source: err.to_string(),
                    })?;
                engine
                    .apply_for_replay(
                        frame.seq,
                        &payload.idempotency_key,
                        &payload.debit_account_id,
                        &payload.credit_account_id,
                        payload.amount_minor,
                        payload.currency,
                    )
                    .map_err(WalError::Replay)?;
                summary.valid_frames += 1;
                summary.recovered_seq = frame.seq;
                offset += FRAME_HEADER_LEN as u64 + u64::from(frame.payload_len);
            }
            Ok(None) => return Ok(summary),
            Err(WalError::CrcMismatch { offset, .. })
            | Err(WalError::Truncated { offset })
            | Err(WalError::FrameTooLarge { offset, .. }) => {
                summary.truncate_to_offset = Some(offset);
                return Ok(summary);
            }
            Err(err) => return Err(err),
        }
    }
}

/// Canonical SHA-256 over the full account state.
///
/// Accounts are processed in ascending `account_id` order, so the hash is
/// independent of input order. Each account contributes
/// `len(id) || id || len(currency) || currency || balance_minor (i64 LE) ||
/// version (u64 LE)` under a domain-separation tag and an account-count
/// prefix, so distinct field values can never produce colliding
/// concatenations. Arithmetic is integer-only.
pub fn compute_state_hash(accounts: &[Account]) -> [u8; 32] {
    let mut sorted: Vec<&Account> = accounts.iter().collect();
    sorted.sort_by(|left, right| left.account_id.cmp(&right.account_id));

    let mut hasher = Sha256::new();
    hasher.update(STATE_HASH_TAG);
    hasher.update((sorted.len() as u64).to_le_bytes());
    for account in sorted {
        hasher.update((account.account_id.len() as u64).to_le_bytes());
        hasher.update(account.account_id.as_bytes());
        hasher.update((account.currency.as_str().len() as u64).to_le_bytes());
        hasher.update(account.currency.as_str().as_bytes());
        hasher.update(account.balance_minor.to_le_bytes());
        hasher.update(account.version.to_le_bytes());
    }
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Group-committing WAL writer.
///
/// `append_transfer` validates sequence continuity, buffers the encoded
/// frame, and flushes+syncs the whole batch once it reaches `batch_max`
/// frames — or earlier when the buffered batch has already waited longer
/// than `window_us` by the time the next append arrives. Appends and flushes
/// serialize through a dedicated async lock; the file itself sits behind a
/// short-lived synchronous lock (never held across an await), which also
/// lets `Drop` flush the tail without an async context.
#[derive(Debug)]
pub struct WalWriter {
    /// Dedicated async lock serializing batch appends and flushes.
    lock: AsyncMutex<()>,
    /// File handle, batch buffer, and sequencing state.
    inner: StdMutex<WalWriterInner>,
}

#[derive(Debug)]
struct WalWriterInner {
    file: BufWriter<std::fs::File>,
    /// Encoded frames awaiting the next batch flush.
    buffer: Vec<Vec<u8>>,
    /// Sequence the next appended frame must carry.
    next_seq: u64,
    /// When the currently open batch started buffering; `None` when empty.
    batch_started: Option<Instant>,
    /// Flush once a batch reaches this many frames.
    batch_max: usize,
    /// Maximum age (µs) an open batch may reach before the next append
    /// flushes it first.
    window_us: u64,
}

impl WalWriter {
    /// Opens (creating if needed) the log at `path`.
    ///
    /// The existing log is scanned so the writer resumes after the last valid
    /// frame; a corrupt or partial trailing frame is truncated away (the
    /// writer owns the log from here on) and mid-log sequence gaps are
    /// rejected.
    pub fn open(path: &Path, batch_max: usize, window_us: u64) -> Result<Self, WalError> {
        // Create the file if missing so the scan always has a file to read.
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(WalError::Io)?;
        let (next_seq, valid_bytes) = scan_existing(path)?;
        let file = std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .map_err(WalError::Io)?;
        let file_len = file.metadata().map_err(WalError::Io)?.len();
        if file_len > valid_bytes {
            // Truncating the corrupt tail requires a handle opened for
            // *writing*. On Windows `File::set_len` maps to `SetEndOfFile`,
            // which needs `FILE_WRITE_DATA` access — an append-only handle
            // carries only `FILE_APPEND_DATA` (and Rust's std maps
            // `write(true).append(true)` to `FILE_APPEND_DATA` alone), so
            // `set_len` on it fails with `PermissionDenied` (os error 5).
            // Do the truncation through a short-lived write handle instead;
            // the append handle above stays the writer's file for appends.
            // On Unix this is behavior-identical (`ftruncate` never needed
            // more than write access; appends still go through `file`).
            let truncate = std::fs::OpenOptions::new()
                .write(true)
                .open(path)
                .map_err(WalError::Io)?;
            truncate.set_len(valid_bytes).map_err(WalError::Io)?;
            truncate.sync_all().map_err(WalError::Io)?;
        }
        Ok(WalWriter {
            lock: AsyncMutex::new(()),
            inner: StdMutex::new(WalWriterInner {
                file: BufWriter::new(file),
                buffer: Vec::new(),
                next_seq,
                batch_started: None,
                batch_max,
                window_us,
            }),
        })
    }

    /// Opens a writer with the group-commit knobs taken from [`Settings`]:
    /// `wal_batch_max` bounds the frames per synced batch and
    /// `wal_batch_window_us` bounds how long a batch may stay open.
    pub fn open_from_settings(path: &Path, settings: &Settings) -> Result<Self, WalError> {
        Self::open(path, settings.wal_batch_max, settings.wal_batch_window_us)
    }

    /// Appends one transfer frame, buffering it into the current group-commit
    /// batch. Fails with [`WalError::SequenceGap`] unless `seq` continues the
    /// log exactly; a rejected append leaves the log untouched.
    pub async fn append_transfer(
        &self,
        seq: u64,
        payload: &WalFramePayload,
    ) -> Result<(), WalError> {
        let _guard = self.lock.lock().await;
        let mut inner = self.inner.lock().expect("wal writer mutex poisoned");
        if inner
            .batch_started
            .is_some_and(|started| started.elapsed().as_micros() >= u128::from(inner.window_us))
        {
            flush_inner(&mut inner)?;
        }
        if seq != inner.next_seq {
            return Err(WalError::SequenceGap {
                expected: inner.next_seq,
                found: seq,
            });
        }
        let payload_bytes = serde_json::to_vec(payload).map_err(|err| WalError::Payload {
            offset: seq,
            source: err.to_string(),
        })?;
        if payload_bytes.len() > MAX_FRAME_PAYLOAD_BYTES {
            return Err(WalError::FrameTooLarge {
                offset: seq,
                payload_len: payload_bytes.len() as u64,
            });
        }
        if inner.buffer.is_empty() {
            inner.batch_started = Some(Instant::now());
        }
        inner
            .buffer
            .push(WalFrame::new(seq, payload_bytes).encode());
        inner.next_seq = seq + 1;
        if inner.buffer.len() >= inner.batch_max {
            flush_inner(&mut inner)?;
        }
        Ok(())
    }

    /// Writes and syncs every buffered frame — the per-batch sync point.
    /// Callers may invoke it to force durability of a partial batch.
    pub async fn flush(&self) -> Result<(), WalError> {
        let _guard = self.lock.lock().await;
        let mut inner = self.inner.lock().expect("wal writer mutex poisoned");
        flush_inner(&mut inner)
    }
}

/// Writes and syncs all buffered frames under the already-held locks: one
/// `sync_all` per batch. The buffer is cleared only after every frame has
/// been handed to the synced file.
fn flush_inner(inner: &mut WalWriterInner) -> Result<(), WalError> {
    if inner.buffer.is_empty() {
        return Ok(());
    }
    for frame in &inner.buffer {
        inner.file.write_all(frame).map_err(WalError::Io)?;
    }
    inner.file.flush().map_err(WalError::Io)?;
    inner.file.get_ref().sync_all().map_err(WalError::Io)?;
    inner.buffer.clear();
    inner.batch_started = None;
    Ok(())
}

impl Drop for WalWriter {
    fn drop(&mut self) {
        // Best-effort synchronous tail flush. The inner lock is never held
        // across an await, so this can only wait for an in-flight append to
        // finish, never deadlock.
        if let Ok(mut inner) = self.inner.lock() {
            let _ = flush_inner(&mut inner);
        }
    }
}

/// Scans an existing log, returning the next sequence to append and the byte
/// offset just past the last valid frame. Sequence gaps anywhere in the log
/// are rejected; a corrupt or partial trailing frame ends the scan so
/// [`WalWriter::open`] can truncate the file to the returned offset.
fn scan_existing(path: &Path) -> Result<(u64, u64), WalError> {
    let file = std::fs::File::open(path).map_err(WalError::Io)?;
    let mut reader = BufReader::new(file);
    let mut offset = 0u64;
    let mut next_seq = 1u64;
    loop {
        match read_frame(&mut reader, offset) {
            Ok(Some(frame)) => {
                if frame.seq != next_seq {
                    return Err(WalError::SequenceGap {
                        expected: next_seq,
                        found: frame.seq,
                    });
                }
                next_seq = frame.seq + 1;
                offset += FRAME_HEADER_LEN as u64 + u64::from(frame.payload_len);
            }
            Ok(None) => return Ok((next_seq, offset)),
            Err(WalError::CrcMismatch { .. })
            | Err(WalError::Truncated { .. })
            | Err(WalError::FrameTooLarge { .. }) => return Ok((next_seq, offset)),
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    use tempfile::tempdir;

    use crate::domain::{Account, AccountKind, Currency, LedgerError, TransferRequest};

    // ---- fixtures -------------------------------------------------------

    fn account(
        id: &str,
        currency: Currency,
        kind: AccountKind,
        balance: i64,
        version: u64,
    ) -> Account {
        Account {
            account_id: id.to_string(),
            currency,
            kind,
            balance_minor: balance,
            version,
        }
    }

    fn seed_engine() -> LedgerEngine {
        let engine = LedgerEngine::new();
        engine
            .create_account(account(
                "acct-alice",
                Currency::Usd,
                AccountKind::User,
                1_000,
                0,
            ))
            .unwrap();
        engine
            .create_account(account(
                "acct-bob",
                Currency::Usd,
                AccountKind::User,
                500,
                0,
            ))
            .unwrap();
        engine
            .create_account(account(
                "acct-issuance-float",
                Currency::Usd,
                AccountKind::Issuance,
                -1_500,
                0,
            ))
            .unwrap();
        engine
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

    fn encoded_payload(payload: &WalFramePayload) -> Vec<u8> {
        serde_json::to_vec(payload).expect("frame payload serializes")
    }

    fn write_raw(path: &Path, bytes: &[u8]) {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .unwrap();
        file.write_all(bytes).unwrap();
    }

    fn write_frames(path: &Path, frames: &[WalFrame]) {
        for frame in frames {
            write_raw(path, &frame.encode());
        }
    }

    /// Fixture payloads use same-shape keys/accounts/amounts so every frame
    /// has the same on-disk size; offsets are derived from the first payload.
    fn frame_size(payload: &WalFramePayload) -> u64 {
        FRAME_HEADER_LEN as u64 + encoded_payload(payload).len() as u64
    }

    // ---- required WAL tests ---------------------------------------------

    #[tokio::test]
    async fn wal_round_trips_valid_frames() {
        let dir = tempdir().unwrap();
        let wal_path = dir.path().join("round-trip.wal");
        let writer = WalWriter::open(&wal_path, 8, 60_000_000).unwrap();

        let payloads = [
            frame_payload("wal-round-01", "acct-alice", "acct-bob", 100),
            frame_payload("wal-round-02", "acct-alice", "acct-bob", 200),
            frame_payload("wal-round-03", "acct-alice", "acct-bob", 300),
        ];
        for (index, payload) in payloads.iter().enumerate() {
            writer
                .append_transfer(index as u64 + 1, payload)
                .await
                .unwrap();
        }
        writer.flush().await.unwrap();

        let engine = seed_engine();
        let summary = replay_wal(&wal_path, &engine).unwrap();
        assert_eq!(summary.valid_frames, 3);
        assert_eq!(summary.recovered_seq, 3);
        assert_eq!(summary.truncate_to_offset, None);

        // 600 minor units moved from alice to bob across three frames.
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 400);
        assert_eq!(engine.account("acct-bob").unwrap().balance_minor, 1_100);
        assert_eq!(engine.account("acct-alice").unwrap().version, 3);
        assert_eq!(engine.account("acct-bob").unwrap().version, 3);
        assert!(engine.invariant_ok().unwrap());
    }

    #[test]
    fn wal_rejects_crc_mismatch_and_truncates() {
        let dir = tempdir().unwrap();
        let wal_path = dir.path().join("crc.wal");

        let p1 = frame_payload("wal-crc-0001", "acct-alice", "acct-bob", 100);
        let p2 = frame_payload("wal-crc-0002", "acct-alice", "acct-bob", 200);
        let p3 = frame_payload("wal-crc-0003", "acct-alice", "acct-bob", 300);
        write_frames(
            &wal_path,
            &[
                WalFrame::new(1, encoded_payload(&p1)),
                WalFrame::new(2, encoded_payload(&p2)),
            ],
        );

        // Corrupt the third frame's payload after encoding: the stored CRC no
        // longer matches the frame content.
        let mut corrupt = WalFrame::new(3, encoded_payload(&p3)).encode();
        let last = corrupt.len() - 1;
        corrupt[last] ^= 0xaa;
        write_raw(&wal_path, &corrupt);

        let size = frame_size(&p1);
        let len_before = std::fs::metadata(&wal_path).unwrap().len();

        // The frame reader classifies the defect precisely.
        {
            let mut reader = std::io::BufReader::new(std::fs::File::open(&wal_path).unwrap());
            assert!(read_frame(&mut reader, 0).unwrap().is_some());
            assert!(read_frame(&mut reader, size).unwrap().is_some());
            let error = read_frame(&mut reader, 2 * size).unwrap_err();
            assert!(
                matches!(error, WalError::CrcMismatch { .. }),
                "unexpected error: {error:?}"
            );
        }

        let engine = seed_engine();
        let summary = replay_wal(&wal_path, &engine).unwrap();
        assert_eq!(summary.valid_frames, 2);
        assert_eq!(summary.recovered_seq, 2);
        assert_eq!(summary.truncate_to_offset, Some(2 * size));

        // Only the two valid frames were applied.
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 700);
        assert_eq!(engine.account("acct-bob").unwrap().balance_minor, 800);
        assert_eq!(engine.account("acct-alice").unwrap().version, 2);

        // Replay only reports the truncation offset; it never rewrites the
        // log file — the caller owns truncation.
        assert_eq!(std::fs::metadata(&wal_path).unwrap().len(), len_before);
    }

    #[test]
    fn wal_handles_clean_eof() {
        let dir = tempdir().unwrap();
        let wal_path = dir.path().join("empty.wal");
        std::fs::File::create(&wal_path).unwrap();

        let engine = seed_engine();
        let summary = replay_wal(&wal_path, &engine).unwrap();
        assert_eq!(summary.valid_frames, 0);
        assert_eq!(summary.recovered_seq, 0);
        assert_eq!(summary.truncate_to_offset, None);

        // Engine state is untouched by an empty log.
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 1_000);
        assert_eq!(engine.account("acct-bob").unwrap().balance_minor, 500);
        assert_eq!(engine.account("acct-alice").unwrap().version, 0);
        assert!(engine.invariant_ok().unwrap());
    }

    #[test]
    fn wal_handles_partial_frame_at_eof() {
        // Case 1: header cut off mid-way.
        let dir = tempdir().unwrap();
        let wal_path = dir.path().join("partial-header.wal");

        let p1 = frame_payload("wal-part-0001", "acct-alice", "acct-bob", 100);
        let p2 = frame_payload("wal-part-0002", "acct-alice", "acct-bob", 200);
        let p3 = frame_payload("wal-part-0003", "acct-alice", "acct-bob", 300);
        write_frames(
            &wal_path,
            &[
                WalFrame::new(1, encoded_payload(&p1)),
                WalFrame::new(2, encoded_payload(&p2)),
            ],
        );
        let third = WalFrame::new(3, encoded_payload(&p3)).encode();
        write_raw(&wal_path, &third[..10]);

        let size = frame_size(&p1);
        let engine = seed_engine();
        let summary = replay_wal(&wal_path, &engine).unwrap();
        assert_eq!(summary.valid_frames, 2);
        assert_eq!(summary.recovered_seq, 2);
        assert_eq!(summary.truncate_to_offset, Some(2 * size));
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 700);

        // Case 2: header complete, payload truncated.
        let dir = tempdir().unwrap();
        let wal_path = dir.path().join("partial-payload.wal");

        let q1 = frame_payload("wal-part-1001", "acct-alice", "acct-bob", 100);
        let q2 = frame_payload("wal-part-1002", "acct-alice", "acct-bob", 200);
        write_frames(&wal_path, &[WalFrame::new(1, encoded_payload(&q1))]);
        let second = WalFrame::new(2, encoded_payload(&q2)).encode();
        write_raw(&wal_path, &second[..FRAME_HEADER_LEN + 4]);

        let engine = seed_engine();
        let summary = replay_wal(&wal_path, &engine).unwrap();
        assert_eq!(summary.valid_frames, 1);
        assert_eq!(summary.recovered_seq, 1);
        assert_eq!(summary.truncate_to_offset, Some(size));
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 900);
        assert_eq!(engine.account("acct-bob").unwrap().balance_minor, 600);
    }

    // ---- writer-open tail truncation ------------------------------------

    #[tokio::test]
    async fn wal_reopen_truncates_partial_tail() {
        let dir = tempdir().unwrap();
        let wal_path = dir.path().join("reopen-truncate.wal");

        let p1 = frame_payload("wal-reopen-0001", "acct-alice", "acct-bob", 100);
        let p2 = frame_payload("wal-reopen-0002", "acct-alice", "acct-bob", 200);
        write_frames(
            &wal_path,
            &[
                WalFrame::new(1, encoded_payload(&p1)),
                WalFrame::new(2, encoded_payload(&p2)),
            ],
        );

        // A crash mid-append leaves a partial third frame behind.
        let p3 = frame_payload("wal-reopen-0003", "acct-alice", "acct-bob", 300);
        let third = WalFrame::new(3, encoded_payload(&p3)).encode();
        write_raw(&wal_path, &third[..10]);

        let size = frame_size(&p1);
        assert_eq!(
            std::fs::metadata(&wal_path).unwrap().len(),
            2 * size + 10,
            "fixture must end in a partial trailing frame"
        );

        // Reopening the writer is the recovery step: the corrupt tail must be
        // truncated to the valid prefix. This exercises the `set_len` path
        // that an append-only handle cannot perform on Windows (os error 5).
        let writer = WalWriter::open(&wal_path, 8, 60_000_000).unwrap();

        assert_eq!(
            std::fs::metadata(&wal_path).unwrap().len(),
            2 * size,
            "reopen must leave only the valid prefix"
        );

        // The reopened writer resumes at sequence 3, and its first append
        // lands exactly at the truncation point.
        writer.append_transfer(3, &p3).await.unwrap();
        writer.flush().await.unwrap();
        assert_eq!(std::fs::metadata(&wal_path).unwrap().len(), 3 * size);

        // Replay recovers exactly the surviving frames.
        let engine = seed_engine();
        let summary = replay_wal(&wal_path, &engine).unwrap();
        assert_eq!(summary.valid_frames, 3);
        assert_eq!(summary.recovered_seq, 3);
        assert_eq!(summary.truncate_to_offset, None);
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 400);
        assert_eq!(engine.account("acct-bob").unwrap().balance_minor, 1_100);
        assert_eq!(engine.account("acct-alice").unwrap().version, 3);
        assert!(engine.invariant_ok().unwrap());
    }

    #[tokio::test]
    async fn wal_sequence_is_monotonic() {
        let dir = tempdir().unwrap();
        let wal_path = dir.path().join("monotonic.wal");
        let writer = WalWriter::open(&wal_path, 8, 60_000_000).unwrap();

        let p1 = frame_payload("wal-seq-0001", "acct-alice", "acct-bob", 100);
        let p2 = frame_payload("wal-seq-0002", "acct-alice", "acct-bob", 200);
        let p3 = frame_payload("wal-seq-0003", "acct-alice", "acct-bob", 300);
        writer.append_transfer(1, &p1).await.unwrap();
        writer.append_transfer(2, &p2).await.unwrap();
        writer.append_transfer(3, &p3).await.unwrap();

        // Duplicate and out-of-order sequences are rejected.
        let error = writer.append_transfer(3, &p3).await.unwrap_err();
        assert!(
            matches!(
                error,
                WalError::SequenceGap {
                    expected: 4,
                    found: 3
                }
            ),
            "unexpected error: {error:?}"
        );
        let error = writer.append_transfer(6, &p3).await.unwrap_err();
        assert!(
            matches!(
                error,
                WalError::SequenceGap {
                    expected: 4,
                    found: 6
                }
            ),
            "unexpected error: {error:?}"
        );

        writer.flush().await.unwrap();

        // Rejected appends must not have leaked into the log.
        let engine = seed_engine();
        let summary = replay_wal(&wal_path, &engine).unwrap();
        assert_eq!(summary.valid_frames, 3);
        assert_eq!(summary.recovered_seq, 3);
        assert_eq!(summary.truncate_to_offset, None);
    }

    #[test]
    fn wal_frame_payload_round_trips_metadata() {
        let payload = WalFramePayload {
            idempotency_key: "meta-key-0001".to_string(),
            debit_account_id: "acct-alice".to_string(),
            credit_account_id: "acct-bob".to_string(),
            amount_minor: 1_500,
            currency: Currency::Pkr,
            metadata: Some(serde_json::json!({
                "order": "o-1",
                "zeta": true,
                "alpha": 7,
            })),
        };

        let bytes = serde_json::to_vec(&payload).unwrap();
        let decoded: WalFramePayload = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(decoded, payload);
        assert_eq!(decoded.currency, Currency::Pkr);

        // Encoding is deterministic: identical bytes on every serialization,
        // with map keys emitted in canonical (sorted) order.
        assert_eq!(bytes, serde_json::to_vec(&payload).unwrap());
        let text = String::from_utf8(bytes).unwrap();
        let alpha_pos = text.find("\"alpha\"").unwrap();
        let zeta_pos = text.find("\"zeta\"").unwrap();
        assert!(
            alpha_pos < zeta_pos,
            "metadata not canonically sorted: {text}"
        );

        // None metadata round-trips as well.
        let mut plain = payload;
        plain.metadata = None;
        plain.currency = Currency::Usd;
        let bytes = serde_json::to_vec(&plain).unwrap();
        assert_eq!(
            serde_json::from_slice::<WalFramePayload>(&bytes).unwrap(),
            plain
        );
    }

    #[test]
    fn state_hash_matches_across_sorted_accounts() {
        let a = account("acct-alice", Currency::Usd, AccountKind::User, 1_000, 3);
        let b = account("acct-bob", Currency::Pkr, AccountKind::Merchant, -250, 9);
        let c = account("acct-carol", Currency::Usd, AccountKind::Treasury, 0, 0);

        let sorted = vec![a.clone(), b.clone(), c.clone()];
        let scrambled = vec![c.clone(), a.clone(), b.clone()];
        let rotated = vec![b, c, a];

        assert_eq!(compute_state_hash(&scrambled), compute_state_hash(&sorted));
        assert_eq!(compute_state_hash(&rotated), compute_state_hash(&sorted));

        // The empty state is deterministic too.
        assert_eq!(compute_state_hash(&[]), compute_state_hash(&[]));
    }

    #[test]
    fn state_hash_changes_with_balance_or_version() {
        let base_accounts = vec![
            account("acct-a", Currency::Usd, AccountKind::User, 100, 1),
            account("acct-b", Currency::Usd, AccountKind::User, 50, 1),
        ];
        let base = compute_state_hash(&base_accounts);

        let mut balance_changed = base_accounts.clone();
        balance_changed[0].balance_minor = 101;
        assert_ne!(base, compute_state_hash(&balance_changed));

        let mut version_changed = base_accounts.clone();
        version_changed[1].version = 2;
        assert_ne!(base, compute_state_hash(&version_changed));

        let mut id_changed = base_accounts.clone();
        id_changed[1].account_id = "acct-c".to_string();
        assert_ne!(base, compute_state_hash(&id_changed));

        let mut currency_changed = base_accounts;
        currency_changed[0].currency = Currency::Pkr;
        assert_ne!(base, compute_state_hash(&currency_changed));
    }

    // ---- engine hook integration ----------------------------------------

    #[tokio::test]
    async fn commit_transfer_with_wal_appends_frame_and_replays() {
        let dir = tempdir().unwrap();
        let wal_path = dir.path().join("commit.wal");
        let writer = WalWriter::open(&wal_path, 4, 60_000_000).unwrap();

        let engine = seed_engine();
        let receipt = engine
            .commit_transfer_with_wal(
                "wal-key-0001",
                "acct-alice",
                "acct-bob",
                100,
                Currency::Usd,
                Some(serde_json::json!({ "reference": "tx-1" })),
                &writer,
            )
            .await
            .unwrap();
        assert_eq!(receipt.sequence, 1);
        assert!(!receipt.idempotent_replay);
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 900);
        assert_eq!(engine.account("acct-bob").unwrap().balance_minor, 600);

        // Same key + same payload replays the original receipt.
        let again = engine
            .commit_transfer_with_wal(
                "wal-key-0001",
                "acct-alice",
                "acct-bob",
                100,
                Currency::Usd,
                None,
                &writer,
            )
            .await
            .unwrap();
        assert!(again.idempotent_replay);
        assert_eq!(again.transfer_id, receipt.transfer_id);
        assert_eq!(again.sequence, receipt.sequence);

        // Same key + different payload is a conflict; no money moves.
        let error = engine
            .commit_transfer_with_wal(
                "wal-key-0001",
                "acct-alice",
                "acct-bob",
                200,
                Currency::Usd,
                None,
                &writer,
            )
            .await
            .unwrap_err();
        assert!(matches!(error, LedgerError::IdempotencyConflict));
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 900);
        assert_eq!(engine.account("acct-alice").unwrap().version, 1);

        writer.flush().await.unwrap();

        // A fresh engine reconstructs state from the log alone.
        let fresh = seed_engine();
        let summary = replay_wal(&wal_path, &fresh).unwrap();
        assert_eq!(summary.valid_frames, 1);
        assert_eq!(summary.recovered_seq, 1);
        assert_eq!(summary.truncate_to_offset, None);
        assert_eq!(fresh.account("acct-alice").unwrap().balance_minor, 900);
        assert_eq!(fresh.account("acct-bob").unwrap().balance_minor, 600);
        assert_eq!(fresh.account("acct-alice").unwrap().version, 1);
        assert!(fresh.invariant_ok().unwrap());

        // Idempotency state recorded by replay is visible to the normal path.
        let replay_receipt = fresh
            .execute_transfer(
                "wal-key-0001",
                TransferRequest {
                    debit_account_id: "acct-alice".to_string(),
                    credit_account_id: "acct-bob".to_string(),
                    amount_minor: 100,
                    currency: Currency::Usd,
                },
            )
            .unwrap();
        assert!(replay_receipt.idempotent_replay);
        assert_eq!(replay_receipt.transfer_id, receipt.transfer_id);
        assert_eq!(replay_receipt.sequence, 1);
    }

    #[tokio::test]
    async fn concurrent_commiters_receive_distinct_sequences() {
        let dir = tempdir().unwrap();
        let wal_path = dir.path().join("concurrent.wal");
        let writer = WalWriter::open(&wal_path, 8, 60_000_000).unwrap();
        let engine = seed_engine();

        // Two commits submitted concurrently are coalesced into one buffered
        // group-commit batch, yet each committer is answered with its OWN
        // record's receipt — its own sequence and transfer id — never a
        // shared or duplicated batch result.
        let (first, second) = tokio::join!(
            engine.commit_transfer_with_wal(
                "wal-conc-0001",
                "acct-alice",
                "acct-bob",
                100,
                Currency::Usd,
                None,
                &writer,
            ),
            engine.commit_transfer_with_wal(
                "wal-conc-0002",
                "acct-alice",
                "acct-bob",
                250,
                Currency::Usd,
                None,
                &writer,
            ),
        );
        let first = first.unwrap();
        let second = second.unwrap();

        let mut sequences = [first.sequence, second.sequence];
        sequences.sort_unstable();
        assert_eq!(sequences, [1, 2]);
        assert_ne!(first.transfer_id, second.transfer_id);
        assert!(!first.idempotent_replay);
        assert!(!second.idempotent_replay);

        // Each leg moved exactly once: 350 minor units in total.
        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 650);
        assert_eq!(engine.account("acct-bob").unwrap().balance_minor, 850);
        assert_eq!(engine.account("acct-alice").unwrap().version, 2);
        assert_eq!(engine.account("acct-bob").unwrap().version, 2);

        writer.flush().await.unwrap();

        // The log holds exactly the two frames, sequences 1 and 2, and a
        // fresh engine rebuilds the same state from them alone.
        let fresh = seed_engine();
        let summary = replay_wal(&wal_path, &fresh).unwrap();
        assert_eq!(summary.valid_frames, 2);
        assert_eq!(summary.recovered_seq, 2);
        assert_eq!(summary.truncate_to_offset, None);
        assert_eq!(fresh.account("acct-alice").unwrap().balance_minor, 650);
        assert_eq!(fresh.account("acct-bob").unwrap().balance_minor, 850);
        assert!(fresh.invariant_ok().unwrap());
    }

    #[test]
    fn apply_for_replay_rejects_gaps_and_duplicates() {
        let engine = seed_engine();

        // First frame must be sequence 1: anything else is a gap or reorder.
        let error = engine
            .apply_for_replay(
                2,
                "key-replay-1",
                "acct-alice",
                "acct-bob",
                10,
                Currency::Usd,
            )
            .unwrap_err();
        assert!(matches!(error, LedgerError::InvalidAmount), "{error:?}");

        let first = engine
            .apply_for_replay(
                1,
                "key-replay-1",
                "acct-alice",
                "acct-bob",
                10,
                Currency::Usd,
            )
            .unwrap();
        assert_eq!(first.sequence, 1);
        assert!(!first.idempotent_replay);

        // An already-applied key is never double-applied.
        let error = engine
            .apply_for_replay(
                2,
                "key-replay-1",
                "acct-alice",
                "acct-bob",
                10,
                Currency::Usd,
            )
            .unwrap_err();
        assert!(
            matches!(error, LedgerError::IdempotencyConflict),
            "{error:?}"
        );

        // Sequence 3 is a gap while the engine expects 2.
        let error = engine
            .apply_for_replay(
                3,
                "key-replay-2",
                "acct-alice",
                "acct-bob",
                10,
                Currency::Usd,
            )
            .unwrap_err();
        assert!(matches!(error, LedgerError::InvalidAmount), "{error:?}");

        // The exact next sequence applies.
        let second = engine
            .apply_for_replay(
                2,
                "key-replay-2",
                "acct-alice",
                "acct-bob",
                10,
                Currency::Usd,
            )
            .unwrap();
        assert_eq!(second.sequence, 2);
        assert_ne!(first.transfer_id, second.transfer_id);

        assert_eq!(engine.account("acct-alice").unwrap().balance_minor, 980);
        assert_eq!(engine.account("acct-bob").unwrap().balance_minor, 520);
        assert_eq!(engine.account("acct-alice").unwrap().version, 2);
        assert!(engine.invariant_ok().unwrap());
    }
}
