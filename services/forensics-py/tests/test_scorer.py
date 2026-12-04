"""Task 3 acceptance tests: seeded anomaly scorer with an honest fallback.

The contract asserted here is the validator-pinned text in
`docs/superpowers/plans/2026-12-04-step5-forensics.md` (Task 3):

- `active_detector()` returns `"isolation_forest_plus_rules"` when
  scikit-learn imports successfully, otherwise
  `"deterministic_fallback_plus_rules"`. The choice is computed once at
  import, logged once with the exact reason/exception, and cached — it is
  never silently degraded.
- `score(transfers)` maps every `transfer_id` to a deterministic float in
  [0, 1]; identical input -> identical scores, and scores are invariant to
  input order.
- ML path: `IsolationForest(random_state=42, n_estimators=200)` over a fixed
  integer feature vector per transfer (amount_minor, per-account outbound
  count, per-account inbound count, UTC hour-of-day, round-amount flag,
  ping-pong-pair flag).
- Fallback path (FALLBACKS.md's exact wording): per-feature **z-score + MAD**
  with **robust PCA via `scipy.linalg.svd`** and **IQR outlier masking** — the
  reconstruction error of the robustly scaled, IQR-masked feature rows,
  min-max normalized to [0, 1].
- Degenerate-input convention: when the min-max range of the anomaly signal
  is empty (a single transfer, or a batch in which every transfer is
  identical) every transfer receives the documented neutral score 0.5.
- The fallback path is selectable in tests through the documented
  `_force_fallback` module hook, so BOTH paths are covered here, not just the
  one this machine happens to have.

Everything is hermetic: fixed datetimes, no clock reads, no network, and the
only RNG is a locally seeded shuffle used solely to prove order invariance.
"""

from __future__ import annotations

import datetime as dt
import importlib
import logging
import random
import statistics
from contextlib import contextmanager

import numpy as np
import pytest
from scipy import linalg

from app import scorer
from app.schemas import TransferIn

# ---------------------------------------------------------------------------
# environment probe: is the optional wheel actually importable?
# ---------------------------------------------------------------------------

ISOLATION_FOREST_DETECTOR = "isolation_forest_plus_rules"
DETERMINISTIC_FALLBACK_DETECTOR = "deterministic_fallback_plus_rules"
HONEST_DETECTOR_NAMES = {ISOLATION_FOREST_DETECTOR, DETERMINISTIC_FALLBACK_DETECTOR}
LOGGER_NAME = "app.scorer"
NEUTRAL_SCORE = 0.5

# Feature / rule constants mirrored from the plan and `app.detector`.
ROUND_MULTIPLE_MINOR = 1_000_00  # 100_000 minor == $1,000.00
STRUCTURING_BAND_LOW = 10_000_00 - 500_00  # 950_000 minor


def _sklearn_available() -> bool:
    """True only when the optional scikit-learn wheel really imports."""
    try:
        import sklearn.ensemble  # noqa: F401
    except Exception:  # pragma: no cover - exercised on machines without sklearn
        return False
    return True


SKLEARN_AVAILABLE = _sklearn_available()

requires_sklearn = pytest.mark.skipif(
    not SKLEARN_AVAILABLE,
    reason=(
        "scikit-learn is not installed in this environment (the FALLBACKS.md "
        "wheel-failure case), so the real IsolationForest path cannot be "
        "exercised here; the forced-fallback tests cover the active path"
    ),
)

ML_PARAM = pytest.param(ISOLATION_FOREST_DETECTOR, marks=requires_sklearn)
FALLBACK_PARAM = pytest.param(DETERMINISTIC_FALLBACK_DETECTOR)


# ---------------------------------------------------------------------------
# helpers
# ---------------------------------------------------------------------------

BASE_TS = dt.datetime(2026, 12, 4, 12, 0, 0, tzinfo=dt.timezone.utc)
BASELINE_COUNT = 40


def _at(seconds: int = 0, *, hour: int | None = None) -> dt.datetime:
    """A fixed timestamp: either a second offset or an explicit UTC hour."""
    if hour is None:
        return BASE_TS + dt.timedelta(seconds=seconds)
    return dt.datetime(2026, 12, 4, hour, 0, 0, tzinfo=dt.timezone.utc)


def _transfer(
    transfer_id: str,
    *,
    debit: str = "acc-a",
    credit: str = "acc-b",
    amount_minor: int = 1_000_000,
    timestamp: dt.datetime | None = None,
) -> TransferIn:
    return TransferIn(
        transfer_id=transfer_id,
        debit_account_id=debit,
        credit_account_id=credit,
        amount_minor=amount_minor,
        timestamp=BASE_TS if timestamp is None else timestamp,
    )


@contextmanager
def forced_path(path: str):
    """Force one scorer path through the documented `_force_fallback` hook.

    `DETERMINISTIC_FALLBACK_DETECTOR` flips the hook on; the ML param leaves
    the import-time probe in charge (which selects IsolationForest exactly
    when scikit-learn is installed — the case guarded by `requires_sklearn`).
    """
    previous = scorer._force_fallback
    scorer._force_fallback = path == DETERMINISTIC_FALLBACK_DETECTOR
    try:
        yield
    finally:
        scorer._force_fallback = previous


def clean_baseline(count: int = BASELINE_COUNT) -> list[TransferIn]:
    """A deterministic, rule-quiet baseline batch.

    Eight senders each send `count // 8` transfers spread across the day to
    distinct one-off counterparties: no account pair repeats in both
    directions (no ping-pong), no account exceeds five debits at distinct
    hours (no velocity burst), amounts are varied, never exact round multiples
    and never inside the structuring band.
    """
    transfers: list[TransferIn] = []
    for sender in range(8):
        for k in range(count // 8):
            index = len(transfers) + 1
            amount = 1_001 + (index * 6_173) % 700_000
            if amount % ROUND_MULTIPLE_MINOR == 0:
                amount += 1  # keep the baseline free of round amounts
            transfers.append(
                _transfer(
                    f"base-{index:04d}",
                    debit=f"acc-{sender}",
                    credit=f"cp-{sender}-{k}",
                    amount_minor=amount,
                    timestamp=_at(hour=(3 * k + sender) % 24),
                )
            )
    return transfers


def velocity_burst_batch(count: int = 15) -> list[TransferIn]:
    """`count` debits from one account inside a single 60-second window."""
    planted = [
        _transfer(
            f"burst-{i:03d}",
            debit="acc-velocity",
            credit=f"cp-burst-{i}",
            amount_minor=1_001 + i * 617,
            timestamp=_at(seconds=i),
        )
        for i in range(count)
    ]
    return clean_baseline() + planted


def structuring_ladder_batch(count: int = 6) -> list[TransferIn]:
    """`count` debits just below the reporting threshold in one UTC day."""
    planted = [
        _transfer(
            f"smurf-{i:03d}",
            debit="acc-smurf",
            credit="cp-smurf",
            amount_minor=STRUCTURING_BAND_LOW + i * 7_333,
            timestamp=_at(hour=3 + i),
        )
        for i in range(count)
    ]
    return clean_baseline() + planted


def round_cluster_batch(count: int = 8) -> list[TransferIn]:
    """`count` exact round-amount debits from one account in one UTC day."""
    planted = [
        _transfer(
            f"round-{i:03d}",
            debit="acc-roundcluster",
            credit="cp-round",
            amount_minor=ROUND_MULTIPLE_MINOR * (i + 1),
            timestamp=_at(hour=1 + i),
        )
        for i in range(count)
    ]
    return clean_baseline() + planted


def ping_pong_batch(cycles: int = 3) -> list[TransferIn]:
    """`cycles` completed A->B / B->A loops between one account pair."""
    planted: list[TransferIn] = []
    for i in range(cycles):
        planted.append(
            _transfer(
                f"ping-{i:03d}",
                debit="acc-ping",
                credit="acc-pong",
                amount_minor=1_001 + i * 613,
                timestamp=_at(hour=2 + 3 * i),
            )
        )
        planted.append(
            _transfer(
                f"pong-{i:03d}",
                debit="acc-pong",
                credit="acc-ping",
                amount_minor=2_003 + i * 613,
                timestamp=_at(hour=3 + 3 * i),
            )
        )
    return clean_baseline() + planted


PLANTED_SHAPES = {
    "ping_pong_cycle": ping_pong_batch,
    "round_cluster": round_cluster_batch,
    "structuring_ladder": structuring_ladder_batch,
    "velocity_burst": velocity_burst_batch,
}


# ---------------------------------------------------------------------------
# the honest detector name
# ---------------------------------------------------------------------------


def test_active_detector_reports_the_implementation_actually_used(caplog):
    """The reported name, the logged reason and the code path all agree."""
    with caplog.at_level(logging.INFO, logger=LOGGER_NAME):
        module = importlib.reload(scorer)

    records = [record for record in caplog.records if record.name == LOGGER_NAME]
    assert len(records) == 1, "the detector choice must be logged exactly once at import"
    message = records[0].getMessage()

    assert module.active_detector() in HONEST_DETECTOR_NAMES
    assert module.active_detector() in message
    assert module.detector_reason() in message, "the exact reason must be logged"

    if SKLEARN_AVAILABLE:
        assert module.active_detector() == ISOLATION_FOREST_DETECTOR
        assert "scikit-learn" in message
    else:
        # This machine has no scikit-learn wheel (FALLBACKS.md case), so the
        # honest answer is the fallback name and the reason names the wheel.
        assert module.active_detector() == DETERMINISTIC_FALLBACK_DETECTOR
        assert "sklearn" in message
        assert "No module named 'sklearn'" in message or "scikit-learn" in message

    # The reported name matches the implementation `score()` calls.
    with forced_path(DETERMINISTIC_FALLBACK_DETECTOR):
        assert module.active_detector() == DETERMINISTIC_FALLBACK_DETECTOR


def test_forced_fallback_hook_reports_the_fallback_detector():
    scorer._force_fallback = True
    try:
        assert scorer.active_detector() == DETERMINISTIC_FALLBACK_DETECTOR
        assert "force" in scorer.detector_reason().lower()
    finally:
        scorer._force_fallback = False


def test_forced_fallback_never_touches_the_isolation_forest(monkeypatch):
    """Forcing the fallback must really run the fallback, not the ML path."""

    def _boom(matrix: np.ndarray) -> np.ndarray:
        raise AssertionError("the forced-fallback path must not call IsolationForest")

    monkeypatch.setattr(scorer, "_isolation_forest_anomaly", _boom)
    with forced_path(DETERMINISTIC_FALLBACK_DETECTOR):
        scores = scorer.score(velocity_burst_batch())
    assert len(scores) == len(velocity_burst_batch())


@requires_sklearn
def test_default_path_uses_the_isolation_forest_when_sklearn_is_installed(monkeypatch):
    calls: list[tuple] = []
    original = scorer._isolation_forest_anomaly

    def _spy(matrix: np.ndarray) -> np.ndarray:
        calls.append(matrix.shape)
        return original(matrix)

    monkeypatch.setattr(scorer, "_isolation_forest_anomaly", _spy)
    scores = scorer.score(velocity_burst_batch())
    assert calls, "with scikit-learn installed the default path must be IsolationForest"
    assert len(scores) == len(velocity_burst_batch())


def test_active_detector_choice_is_cached_and_not_recomputed():
    """Repeated calls return the same cached object (one probe, one answer)."""
    assert scorer.active_detector() == scorer.active_detector()
    assert scorer.detector_reason() == scorer.detector_reason()
    assert scorer._ACTIVE_DETECTOR in HONEST_DETECTOR_NAMES


# ---------------------------------------------------------------------------
# determinism, order invariance, purity
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    "batch",
    sorted(PLANTED_SHAPES.values(), key=lambda builder: builder.__name__),
    ids=sorted(PLANTED_SHAPES),
)
def test_score_is_deterministic_for_repeated_calls(batch):
    transfers = batch()
    first = scorer.score(transfers)
    second = scorer.score(transfers)
    assert first == second
    assert set(first) == {t.transfer_id for t in transfers}


def test_score_is_invariant_to_input_order():
    transfers = velocity_burst_batch()
    planted_ids = {t.transfer_id for t in transfers[BASELINE_COUNT:]}
    reference = scorer.score(transfers)
    shuffled = list(transfers)
    random.Random(7).shuffle(shuffled)
    assert set(scorer.score(shuffled)) == set(reference)
    assert scorer.score(shuffled) == reference
    assert planted_ids


def test_score_does_not_mutate_the_input_transfers():
    transfers = clean_baseline()
    snapshot = [t.model_copy(deep=True) for t in transfers]
    scorer.score(transfers)
    assert [t.model_dump() for t in transfers] == [t.model_dump() for t in snapshot]


def test_empty_batch_scores_to_an_empty_mapping():
    assert scorer.score([]) == {}


# ---------------------------------------------------------------------------
# range, degenerate inputs, money integrity
# ---------------------------------------------------------------------------


def test_scores_are_within_the_unit_interval_and_finite():
    for build in PLANTED_SHAPES.values():
        scores = scorer.score(build())
        assert scores, "every planted batch must be scored"
        for transfer_id, value in scores.items():
            assert isinstance(value, float), transfer_id
            assert value == value and abs(value) != float("inf"), transfer_id
            assert 0.0 <= value <= 1.0, transfer_id


def test_single_transfer_scores_the_documented_neutral_value():
    scores = scorer.score([_transfer("only-one", amount_minor=123_457)])
    assert scores == {"only-one": NEUTRAL_SCORE}


def test_identical_transfers_score_the_documented_neutral_value():
    batch = [
        _transfer(f"same-{i:03d}", amount_minor=250_000, timestamp=_at(hour=9))
        for i in range(12)
    ]
    scores = scorer.score(batch)
    assert scores == {f"same-{i:03d}": NEUTRAL_SCORE for i in range(12)}


def test_feature_matrix_is_the_documented_integer_vector():
    matrix, ids = scorer._canonical_matrix(
        [
            _transfer(
                "t1", debit="acc-a", credit="acc-b", amount_minor=100_000, timestamp=_at(hour=13)
            ),
            _transfer(
                "t2", debit="acc-a", credit="acc-b", amount_minor=200_000, timestamp=_at(hour=14)
            ),
            _transfer(
                "t3", debit="acc-b", credit="acc-a", amount_minor=300_000, timestamp=_at(hour=7)
            ),
            _transfer(
                "t4", debit="acc-a", credit="acc-c", amount_minor=123_457, timestamp=_at(hour=5)
            ),
        ]
    )
    assert ids == ["t1", "t2", "t3", "t4"]
    assert scorer.FEATURE_COLUMNS == (
        "amount_minor",
        "outbound_count",
        "inbound_count",
        "hour_utc",
        "round_amount_flag",
        "ping_pong_flag",
    )
    assert matrix.shape == (4, len(scorer.FEATURE_COLUMNS))
    expected = np.array(
        [
            [100_000, 3, 2, 13, 1, 1],  # amount, outbound, inbound, hour, round, ping-pong
            [200_000, 3, 2, 14, 1, 1],
            [300_000, 1, 1, 7, 1, 1],
            [123_457, 3, 1, 5, 0, 0],
        ],
        dtype=np.float64,
    )
    assert np.array_equal(matrix, expected)


def test_money_stays_integer_and_is_not_floatified():
    transfers = clean_baseline()
    matrix, ids = scorer._canonical_matrix(transfers)
    amounts_by_id = {transfer.transfer_id: transfer.amount_minor for transfer in transfers}
    amounts = [amounts_by_id[transfer_id] for transfer_id in ids]
    assert all(isinstance(amount, int) for amount in amounts)
    # exact for the float64-representable range (documented in the module)
    assert [int(value) for value in matrix[:, 0]] == amounts
    scorer.score(transfers)


def test_i64_scale_amounts_score_without_crashing():
    """The i64 money ceiling stays a modelling feature, not a crash."""
    batch = [
        _transfer(
            f"huge-{i:03d}",
            debit=f"acc-{i % 3}",
            credit=f"cp-{i % 5}",
            amount_minor=2**63 - 1 - i,
            timestamp=_at(hour=i % 24),
        )
        for i in range(6)
    ]
    scores = scorer.score(batch)
    assert len(scores) == len(batch)
    assert all(0.0 <= value <= 1.0 for value in scores.values())


# ---------------------------------------------------------------------------
# the documented fallback algorithm, exercised explicitly
# ---------------------------------------------------------------------------


def test_robust_scale_centres_on_the_median_and_scales_by_mad():
    matrix = np.array([[1.0], [2.0], [3.0], [4.0], [100.0]])
    scaled = scorer._robust_scale(matrix)
    # centre = median = 3, scale = MAD = median(|x - 3|) = median(2, 1, 0, 1, 97) = 1
    assert scaled.ravel() == pytest.approx([-2.0, -1.0, 0.0, 1.0, 97.0])


def test_robust_scale_falls_back_to_the_iqr_when_mad_is_zero():
    # 6 of 8 rows equal 5: MAD == 0, IQR == 0.25 -> the IQR is the scale.
    matrix = np.array([[5.0], [5.0], [5.0], [5.0], [5.0], [5.0], [6.0], [9.0]])
    scaled = scorer._robust_scale(matrix)
    assert scaled.ravel() == pytest.approx([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 4.0, 16.0])


def test_iqr_masking_clips_to_the_tukey_fences_and_keeps_constant_columns():
    column = np.array([[10.0], [11.0], [12.0], [13.0], [14.0], [1000.0]])
    masked = scorer._iqr_mask(column)
    q1 = np.percentile(column, 25, axis=0)
    q3 = np.percentile(column, 75, axis=0)
    iqr = q3 - q1
    assert masked[-1, 0] == pytest.approx(float(q3[0] + 1.5 * iqr[0]))
    assert masked[0, 0] == pytest.approx(10.0)

    constant = np.full((4, 2), 7.0)
    assert np.array_equal(scorer._iqr_mask(constant), constant)


def test_pca_reconstruction_error_uses_scipy_linalg_svd(monkeypatch):
    calls: list[tuple] = []
    original = linalg.svd

    def _spy(matrix, full_matrices=False):
        calls.append((np.asarray(matrix).shape, full_matrices))
        return original(matrix, full_matrices=full_matrices)

    monkeypatch.setattr(linalg, "svd", _spy)
    uniform = np.zeros((5, 6))
    uniform_errors = scorer._pca_reconstruction_error(uniform, scorer._pca_basis(uniform))
    assert calls, "the fallback must run robust PCA through scipy.linalg.svd"
    # all-zero fit matrix -> no component, so the residual is exactly zero
    assert uniform_errors == pytest.approx(np.zeros(5))

    # one row off the principal subspace -> strictly larger residual
    spread = np.tile(np.array([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]), (6, 1))
    spread[0] *= 25.0
    errors = scorer._pca_reconstruction_error(spread, scorer._pca_basis(spread))
    assert errors[0] > errors[1:].max()
    assert np.all(errors >= 0.0)


def test_min_max_normalization_maps_to_the_unit_interval():
    values = np.array([2.0, 4.0, 6.0, 8.0])
    normalized = scorer._min_max_normalize(values)
    assert normalized == [0.0, pytest.approx(1 / 3), pytest.approx(2 / 3), 1.0]


def test_min_max_normalization_reports_the_neutral_score_when_degenerate():
    assert scorer._min_max_normalize(np.array([3.0, 3.0, 3.0])) == [NEUTRAL_SCORE] * 3
    assert scorer._min_max_normalize(np.zeros(4)) == [NEUTRAL_SCORE] * 4
    assert scorer._min_max_normalize(np.array([])) == []


def test_fallback_scores_an_extreme_amount_outlier_above_the_clean_mass():
    """Explicit fallback run: the lone extreme transfer must outrank the mass."""
    batch = [
        _transfer(
            f"quiet-{i:03d}", amount_minor=1_000 + i * 91, timestamp=_at(hour=i % 24)
        )
        for i in range(24)
    ]
    batch.append(
        _transfer("outlier", debit="acc-loud", amount_minor=9_000_000_000, timestamp=_at(hour=2))
    )
    with forced_path(DETERMINISTIC_FALLBACK_DETECTOR):
        scores = scorer.score(batch)
    baseline_median = statistics.median(value for key, value in scores.items() if key != "outlier")
    assert scores["outlier"] > baseline_median
    assert scores["outlier"] == 1.0


def test_fallback_path_is_deterministic_across_calls():
    with forced_path(DETERMINISTIC_FALLBACK_DETECTOR):
        batch = clean_baseline()
        assert scorer.score(batch) == scorer.score(batch)


# ---------------------------------------------------------------------------
# sanity property under BOTH paths
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("path", [ML_PARAM, FALLBACK_PARAM])
@pytest.mark.parametrize("shape", sorted(PLANTED_SHAPES))
def test_planted_anomaly_shape_scores_at_or_above_the_clean_baseline_median(path, shape):
    """Weak-signal property: each planted shape outranks the quiet mass.

    The planted transfers' median score must be at least the median score of
    an otherwise identical clean-only batch, and at least one planted transfer
    must be strictly above that baseline median (so an all-neutral 0.5 result
    cannot satisfy the property by accident).
    """
    baseline = clean_baseline()
    baseline_ids = {t.transfer_id for t in baseline}
    with forced_path(path):
        baseline_scores = scorer.score(baseline)
        planted = PLANTED_SHAPES[shape]()
        planted_scores = scorer.score(planted)
    planted_ids = sorted({t.transfer_id for t in planted} - baseline_ids)
    planted_values = [planted_scores[transfer_id] for transfer_id in planted_ids]

    baseline_median = statistics.median(baseline_scores.values())
    assert statistics.median(planted_values) >= baseline_median
    assert max(planted_values) > baseline_median


@requires_sklearn
def test_ml_path_scores_match_a_direct_isolation_forest_computation():
    """The ML path is exactly the documented seeded estimator, negated + scaled."""
    from sklearn.ensemble import IsolationForest

    matrix, ids = scorer._canonical_matrix(velocity_burst_batch())
    model = IsolationForest(random_state=42, n_estimators=200)
    model.fit(matrix)
    expected = dict(zip(ids, scorer._min_max_normalize(-model.score_samples(matrix))))
    assert scorer.score(velocity_burst_batch()) == expected


@requires_sklearn
def test_ml_path_uses_the_documented_seed_and_estimator_count():
    """`random_state=42, n_estimators=200` is the pinned contract."""
    from sklearn.ensemble import IsolationForest

    captured: dict[str, object] = {}
    original_init = IsolationForest.__init__

    def _spy_init(self, *args, **kwargs):
        captured.update(kwargs)
        return original_init(self, *args, **kwargs)

    IsolationForest.__init__ = _spy_init
    try:
        scorer.score(clean_baseline())
    finally:
        IsolationForest.__init__ = original_init
    assert captured.get("random_state") == 42
    assert captured.get("n_estimators") == 200