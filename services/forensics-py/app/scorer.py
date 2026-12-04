"""Seeded anomaly scorer for the forensics service (Step 5, Task 3).

Two scoring paths, one honest name
----------------------------------
`active_detector()` reports the path `score()` actually calls:

- ``isolation_forest_plus_rules`` — scikit-learn imported successfully and
  `IsolationForest(random_state=42, n_estimators=200)` is fitted over the
  integer feature matrix described below.
- ``deterministic_fallback_plus_rules`` — scikit-learn is unavailable, the
  documented FALLBACKS.md case ("Python scikit-learn wheel build fails on
  Python 3.13+ ... use pure numpy + scipy / deterministic z-score + MAD +
  robust PCA/IQR anomaly detector (zero C-extension build failure) ... Log
  exact detector used.").

The probe runs once at import, the exact reason (exception type and message)
is logged once at INFO, and the answer is cached in `_ACTIVE_DETECTOR`.
Nothing is silently degraded: the reported name always matches the code that
runs, and `detector_reason()` exposes the same string that was logged.

Feature vector (fixed, integer, per transfer)
---------------------------------------------
Every transfer becomes exactly six integer features, in this column order:

0. ``amount_minor`` — the ledger amount in minor units (read only; see
   "Money integrity" below).
1. outbound count — how many transfers in the batch share this
   ``debit_account_id`` (velocity).
2. inbound count — how many transfers in the batch share this
   ``credit_account_id``.
3. hour-of-day UTC — ``(epoch_seconds // 3600) % 24`` (naive timestamps are
   UTC, as in `app.detector`).
4. round-amount flag — ``1`` iff ``amount_minor % 100_000 == 0``, the same
   exact-multiple definition `app.detector.round_amount_spikes` uses.
5. ping-pong flag — ``1`` iff this transfer's unordered account pair
   ``{debit, credit}`` also appears in the opposite direction somewhere in
   the batch.

Rows are ordered by ``transfer_id`` before anything numeric happens, which is
what makes both paths invariant to the caller's input order.

ML path
-------
`IsolationForest(random_state=42, n_estimators=200)` is fitted on the matrix
as-is (tree splits are per-feature, so integer magnitudes are fine — no
scaling, no extra randomness). `score_samples` is "the higher, the more
normal", so it is negated to get an anomaly magnitude and then min-max
normalized to [0, 1].

Fallback path (z-score + MAD, robust PCA, IQR masking)
------------------------------------------------------
1. **IQR outlier masking** — each column is clipped to its Tukey fences
   ``[Q1 - 1.5*IQR, Q3 + 1.5*IQR]``. The masked matrix is the *fit* matrix
   only: it decides the robust statistics and the principal directions so a
   handful of extreme rows cannot drag them. A column whose IQR is 0 (constant,
   or constant over the middle half of the batch) has nothing to mask and is
   left untouched — clipping it to its median would erase the signal.
2. **per-feature z-score + MAD** — ``(x - median) / scale`` with
   ``scale = MAD`` (median absolute deviation from the median), falling back
   to the IQR when the MAD is 0, and to 1.0 when both are 0. A fully constant
   column therefore becomes exact zeros and contributes no direction.
3. **robust PCA via `scipy.linalg.svd`** — the SVD of the masked, robustly
   scaled fit matrix keeps the leading components whose cumulative variance
   reaches ``PCA_ENERGY_TARGET`` (0.90), at least 1 and at most
   ``min(n_rows, n_features) - 1`` so one dimension is always dropped; a
   single-row or all-zero matrix keeps 0 components.
4. **reconstruction error** — every row (masked or not) is robustly scaled with
   the same statistics and projected onto that basis; the anomaly magnitude is
   the per-row Frobenius norm of the residual in the scaled space, then min-max
   normalized to [0, 1]. Masking therefore protects the model without hiding
   the outliers it is supposed to report.

Money integrity
---------------
`amount_minor` is read as an `int` from the schema and is never rounded,
summed, compared against a threshold, or written back. It enters the numeric
matrix as ``float(...)`` purely as a modelling feature (the same discipline
`app.detector` keeps by holding every threshold integer). Amounts at or above
``2**53`` are not exactly representable in float64; that loss is confined to
the statistical feature matrix and never reaches a ledger calculation, a
reported amount, or an `Alert`.

Degenerate-input convention (documented and tested)
---------------------------------------------------
When the min-max range of the anomaly signal is empty — a single transfer, a
batch in which every transfer is identical, or an all-zero residual — every
transfer receives the neutral score ``0.5``. The scorer refuses to invent a
spread it cannot measure, and it never returns NaN.

Test hook
---------
``_force_fallback`` (module level, documented) selects the fallback path
regardless of what the import probe found, so the tests exercise BOTH paths
on any machine. It also changes what `active_detector()` reports, because the
hook changes which implementation runs.
"""

from __future__ import annotations

import logging
from collections import Counter
from datetime import timezone

import numpy as np
from scipy import linalg

from app.schemas import TransferIn

LOGGER = logging.getLogger(__name__)

ISOLATION_FOREST_DETECTOR = "isolation_forest_plus_rules"
DETERMINISTIC_FALLBACK_DETECTOR = "deterministic_fallback_plus_rules"

# --- pinned estimator contract ---------------------------------------------
SEED = 42
N_ESTIMATORS = 200

# --- feature constants -----------------------------------------------------
SECONDS_PER_HOUR = 3_600
ROUND_MULTIPLE_MINOR = 1_000_00  # 100_000 minor == $1,000.00 (round_amount_spikes)
FEATURE_COLUMNS = (
    "amount_minor",
    "outbound_count",
    "inbound_count",
    "hour_utc",
    "round_amount_flag",
    "ping_pong_flag",
)

# --- fallback tuning (documented, deterministic) ----------------------------
PCA_ENERGY_TARGET = 0.90
UNIT_SCALE = 1.0
NEUTRAL_SCORE = 0.5
SCORE_DECIMALS = 12

# --- test-only injection hook (see the module docstring) -------------------
_force_fallback: bool = False


# ---------------------------------------------------------------------------
# import-time probe: which detector is actually available?
# ---------------------------------------------------------------------------


def _sklearn_probe() -> tuple[bool, str]:
    """`(scikit-learn usable, exact reason)` — the honest import outcome."""
    if _force_fallback:
        return False, (
            "deterministic fallback forced through the documented _force_fallback "
            "test hook; the scikit-learn import was not attempted"
        )
    try:
        from sklearn.ensemble import IsolationForest  # noqa: F401
    except Exception as exc:  # ImportError, or a broken wheel raising anything
        return False, f"scikit-learn unavailable: {type(exc).__name__}: {exc}"
    return True, (
        "scikit-learn imported successfully; using IsolationForest"
        f"(random_state={SEED}, n_estimators={N_ESTIMATORS})"
    )


_SKLEARN_AVAILABLE, _DETECTOR_REASON = _sklearn_probe()

_ACTIVE_DETECTOR = (
    ISOLATION_FOREST_DETECTOR if _SKLEARN_AVAILABLE else DETERMINISTIC_FALLBACK_DETECTOR
)

# Logged exactly once per interpreter, with the exact reason, per FALLBACKS.md.
LOGGER.info("scorer detector=%s reason=%s", _ACTIVE_DETECTOR, _DETECTOR_REASON)


def active_detector() -> str:
    """Honest name of the detector `score()` uses right now (cached, logged once)."""
    if _force_fallback:
        return DETERMINISTIC_FALLBACK_DETECTOR
    return _ACTIVE_DETECTOR


def detector_reason() -> str:
    """The exact reason the import-time probe chose the active detector."""
    if _force_fallback:
        return (
            "deterministic fallback forced through the documented _force_fallback "
            "test hook"
        )
    return _DETECTOR_REASON


# ---------------------------------------------------------------------------
# feature construction (integer, order-independent)
# ---------------------------------------------------------------------------


def _epoch_seconds(transfer: TransferIn) -> int:
    """Epoch seconds as an int; a naive timestamp is interpreted as UTC."""
    ts = transfer.timestamp
    if ts.tzinfo is None:
        ts = ts.replace(tzinfo=timezone.utc)
    return int(ts.timestamp())


def _ping_pong_pairs(transfers: list[TransferIn]) -> set[frozenset[str]]:
    """Unordered account pairs that appear in BOTH directions in the batch."""
    directed: Counter[tuple[str, str]] = Counter(
        (transfer.debit_account_id, transfer.credit_account_id) for transfer in transfers
    )
    pairs: set[frozenset[str]] = set()
    for debit, credit in directed:
        if debit == credit:
            continue
        if directed.get((credit, debit), 0) > 0:
            pairs.add(frozenset((debit, credit)))
    return pairs


def _canonical_key(transfer: TransferIn) -> tuple[str, str, str, int, int]:
    """Total order over transfers that never depends on the input order."""
    return (
        transfer.transfer_id,
        transfer.debit_account_id,
        transfer.credit_account_id,
        transfer.amount_minor,
        _epoch_seconds(transfer),
    )


def _feature_row(
    transfer: TransferIn,
    outbound: Counter[str],
    inbound: Counter[str],
    ping_pong: set[frozenset[str]],
) -> tuple[int, ...]:
    """The fixed six-feature integer vector for one transfer."""
    debit = transfer.debit_account_id
    credit = transfer.credit_account_id
    return (
        transfer.amount_minor,
        outbound[debit],
        inbound[credit],
        _epoch_seconds(transfer) // SECONDS_PER_HOUR % 24,
        1 if transfer.amount_minor % ROUND_MULTIPLE_MINOR == 0 else 0,
        1 if frozenset((debit, credit)) in ping_pong else 0,
    )


def _canonical_matrix(transfers: list[TransferIn]) -> tuple[np.ndarray, list[str]]:
    """`(matrix, transfer_ids)` in canonical `transfer_id` order.

    Duplicate `transfer_id`s collapse to one row: the last row in canonical
    order wins, which is deterministic because the canonical key includes
    every field of the transfer.
    """
    outbound: Counter[str] = Counter(t.debit_account_id for t in transfers)
    inbound: Counter[str] = Counter(t.credit_account_id for t in transfers)
    ping_pong = _ping_pong_pairs(transfers)

    rows: dict[str, tuple[int, ...]] = {}
    for transfer in sorted(transfers, key=_canonical_key):
        rows[transfer.transfer_id] = _feature_row(transfer, outbound, inbound, ping_pong)

    ids = sorted(rows)
    matrix = np.array([rows[transfer_id] for transfer_id in ids], dtype=np.float64)
    return matrix, ids


# ---------------------------------------------------------------------------
# ML path
# ---------------------------------------------------------------------------


def _isolation_forest_anomaly(matrix: np.ndarray) -> np.ndarray:
    """Anomaly magnitude per row: the higher, the more anomalous."""
    from sklearn.ensemble import IsolationForest

    model = IsolationForest(random_state=SEED, n_estimators=N_ESTIMATORS)
    model.fit(matrix)
    # `score_samples` is "the higher, the more normal" — negate it.
    return -np.asarray(model.score_samples(matrix), dtype=np.float64)


# ---------------------------------------------------------------------------
# fallback path: IQR masking -> z-score + MAD -> robust PCA (scipy SVD)
# ---------------------------------------------------------------------------


def _iqr_mask(matrix: np.ndarray) -> np.ndarray:
    """Clip every column to its Tukey fences (IQR outlier masking).

    Columns whose IQR is 0 have nothing to mask and pass through untouched.
    """
    q1 = np.percentile(matrix, 25, axis=0)
    q3 = np.percentile(matrix, 75, axis=0)
    iqr = q3 - q1
    degenerate = iqr <= 0.0
    lower = np.where(degenerate, -np.inf, q1 - 1.5 * iqr)
    upper = np.where(degenerate, np.inf, q3 + 1.5 * iqr)
    return np.clip(matrix, lower, upper)


def _robust_stats(matrix: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
    """`(centre, scale)` per feature: median centre, MAD scale, IQR fallback.

    ``scale = MAD`` when the MAD is positive, else the IQR, else 1.0 — so a
    constant column becomes exact zeros and carries no direction.
    """
    centre = np.median(matrix, axis=0)
    mad = np.median(np.abs(matrix - centre), axis=0)
    q1 = np.percentile(matrix, 25, axis=0)
    q3 = np.percentile(matrix, 75, axis=0)
    iqr = q3 - q1
    scale = np.where(mad > 0.0, mad, np.where(iqr > 0.0, iqr, UNIT_SCALE))
    return centre, scale


def _robust_scale(
    matrix: np.ndarray, stats: tuple[np.ndarray, np.ndarray] | None = None
) -> np.ndarray:
    """Per-feature z-score with MAD scaling; `stats` supplies centre/scale."""
    if stats is None:
        stats = _robust_stats(matrix)
    centre, scale = stats
    return (matrix - centre) / scale


def _component_count(singular_values: np.ndarray, n_rows: int, n_cols: int) -> int:
    """Leading components kept: enough for 90% of the variance, never all of it."""
    max_components = min(n_rows, n_cols)
    if max_components <= 1:
        return 0
    variances = singular_values**2
    total = float(variances.sum())
    if not np.isfinite(total) or total <= 0.0:
        return 0
    cumulative = np.cumsum(variances) / total
    needed = int(np.searchsorted(cumulative, PCA_ENERGY_TARGET, side="left")) + 1
    return max(1, min(needed, max_components - 1))


def _pca_basis(scaled: np.ndarray) -> np.ndarray:
    """Leading components of the robust PCA fit (via `scipy.linalg.svd`)."""
    _, singular_values, components = linalg.svd(scaled, full_matrices=False)
    kept = _component_count(singular_values, scaled.shape[0], scaled.shape[1])
    return components[:kept, :]


def _pca_reconstruction_error(scaled: np.ndarray, basis: np.ndarray) -> np.ndarray:
    """Per-row residual of the truncated (robust) PCA reconstruction.

    An empty basis (a single row, or an all-zero matrix) reconstructs the zero
    matrix, so every error is 0 — the documented degenerate case.
    """
    if scaled.shape[0] == 0 or basis.shape[0] == 0:
        return np.zeros(scaled.shape[0], dtype=np.float64)
    projected = (scaled @ basis.T) @ basis
    residual = scaled - projected
    return np.sqrt(np.sum(residual * residual, axis=1))


def _fallback_anomaly(matrix: np.ndarray) -> np.ndarray:
    """Fallback anomaly magnitude: reconstruction error of the scaled rows.

    IQR masking and the MAD statistics shape the *fit*; every row — masked or
    not — is then scored against that fit, so masking protects the basis
    without hiding the outliers it exists to report.
    """
    masked = _iqr_mask(matrix)
    stats = _robust_stats(masked)
    basis = _pca_basis(_robust_scale(masked, stats))
    scored = _robust_scale(matrix, stats)
    return _pca_reconstruction_error(scored, basis)


# ---------------------------------------------------------------------------
# normalization + public entry point
# ---------------------------------------------------------------------------


def _min_max_normalize(values: np.ndarray) -> list[float]:
    """Scale raw anomaly magnitudes into [0, 1].

    Degenerate input (an empty range: every transfer identical, a single
    transfer, or an all-zero residual) yields the documented neutral score
    `0.5` for every row — no fake spread is invented.
    """
    array = np.asarray(values, dtype=np.float64).ravel()
    if array.size == 0:
        return []
    if not np.all(np.isfinite(array)):
        raise ValueError("anomaly signal contains a non-finite value")
    low = float(array.min())
    high = float(array.max())
    if high <= low:
        return [NEUTRAL_SCORE] * array.size
    clipped = np.clip((array - low) / (high - low), 0.0, 1.0)
    return [float(round(float(value), SCORE_DECIMALS)) for value in clipped]


def score(transfers: list[TransferIn]) -> dict[str, float]:
    """Deterministic risk score per `transfer_id`, always inside [0, 1].

    Routes to the detector `active_detector()` reports, so the name in
    `/health` and the analysis metadata is always the implementation that ran.
    """
    if not transfers:
        return {}

    matrix, ids = _canonical_matrix(transfers)
    if active_detector() == ISOLATION_FOREST_DETECTOR:
        anomaly = _isolation_forest_anomaly(matrix)
    else:
        anomaly = _fallback_anomaly(matrix)
    return dict(zip(ids, _min_max_normalize(anomaly)))